use super::*;
use gpui::Entity;

// Retain each complete view, including its own scanner, focus and scroll handle.
struct Pane<T> {
    tabs: Vec<T>,
    active: usize,
}

impl<T> Pane<T> {
    fn new(tab: T) -> Self {
        Self {
            tabs: vec![tab],
            active: 0,
        }
    }
    fn current(&self) -> &T {
        &self.tabs[self.active]
    }
    fn add(&mut self, tab: T) {
        self.active += 1;
        self.tabs.insert(self.active, tab);
    }
    fn cycle(&mut self, back: bool) {
        let count = self.tabs.len();
        self.active = (self.active + if back { count - 1 } else { 1 }) % count;
    }
    fn close(&mut self) -> bool {
        if self.tabs.len() == 1 {
            return false;
        }
        self.tabs.remove(self.active);
        self.active = self.active.min(self.tabs.len() - 1);
        true
    }
}

pub(super) struct Workspace {
    panes: Vec<Pane<Entity<Explorer>>>,
    active: usize,
    split: bool,
}

impl Workspace {
    pub(super) fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.upgrade().is_none_or(|v| !v.read(cx).busy(cx))
        });
        let first = Self::tab(path, window, cx);
        Self {
            panes: vec![Pane::new(first)],
            active: 0,
            split: false,
        }
    }

    fn tab(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Entity<Explorer> {
        let tab = cx.new(|cx| Explorer::new(path, window, cx));
        cx.observe(&tab, |_, _, cx| cx.notify()).detach();
        tab
    }

    fn busy(&self, cx: &App) -> bool {
        self.panes
            .iter()
            .flat_map(|p| &p.tabs)
            .any(|t| t.read(cx).busy)
    }

    pub(super) fn quit(&self, window: &mut Window, cx: &App) {
        if !self.busy(cx) {
            window.remove_window();
        }
    }

    fn focus(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = side;
        for pane in &self.panes {
            let (tab, tabs) = (pane.current(), pane.tabs.len());
            let view = tab.read(cx);
            if (view.split, view.tabs) != (self.split, tabs) {
                tab.update(cx, |view, cx| {
                    view.split = self.split;
                    view.tabs = tabs;
                    cx.notify()
                });
            }
        }
        self.panes[side].current().read(cx).focus.focus(window);
        cx.notify();
    }

    fn duplicate(
        &self,
        side: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Explorer> {
        let view = self.panes[side].current().read(cx);
        Self::tab(view.path().to_owned(), window, cx)
    }

    fn new_tab(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.duplicate(side, window, cx);
        self.panes[side].add(tab);
        self.focus(side, window, cx);
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.len() == 1 {
            let second = self.duplicate(self.active, window, cx);
            self.panes.push(Pane::new(second));
        }
        self.split = !self.split;
        let side = if self.split {
            1 - self.active
        } else {
            self.active
        };
        self.focus(side, window, cx);
    }

    fn close(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes[side].current().read(cx).busy {
            return;
        }
        if self.panes[side].close() {
            self.focus(side, window, cx);
        } else if self.panes.len() == 2 {
            self.panes.remove(side);
            self.split = false;
            self.focus(0, window, cx);
        } else {
            window.remove_window();
        }
    }

    /// Run a tab or pane command. Folder commands belong to the focused tab.
    fn run(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.active;
        let tab = self.panes[side].current().clone();
        if let Some(reason) = id.blocked(&tab.read(cx).state()) {
            return tab.update(cx, |view, cx| view.refuse(id, reason, cx));
        }
        match id {
            Id::NewTab => self.new_tab(side, window, cx),
            Id::CloseTab => self.close(side, window, cx),
            Id::Split => self.toggle(window, cx),
            Id::SwitchPane => self.focus(1 - side, window, cx),
            Id::NextTab | Id::PreviousTab => {
                self.panes[side].cycle(id == Id::PreviousTab);
                self.focus(side, window, cx);
            }
            _ => {}
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.platform && !key.modifiers.control && key.key == "q" {
            self.quit(window, cx);
        } else {
            let tab = self.panes[self.active].current().read(cx);
            let Some(command) = commands::for_key(key)
                .filter(|c| c.scope == Scope::Window && tab.item_menu.is_none())
                .filter(|c| c.id != Id::SwitchPane || self.split)
            else {
                return;
            };
            if command.id.repeats() || !menu::held(event) {
                self.run(command.id, window, cx);
            }
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    fn pane(&self, side: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = &self.panes[side];
        let active = self.active == side;
        let compact = self.split || window.viewport_size().width < px(720.);
        let max_tabs = if compact { 3 } else { 5 };
        let start = pane
            .active
            .saturating_sub(max_tabs / 2)
            .min(pane.tabs.len().saturating_sub(max_tabs));
        let mut strip = div()
            .flex()
            .items_center()
            .h(px(38.))
            .flex_none()
            .px_1()
            .gap_1()
            .bg(rgb(0xe6e8f1))
            .border_b_2()
            .border_color(rgb(if active { INDIGO } else { 0xd3d7e3 }));
        if pane.tabs.len() > max_tabs {
            strip = strip.child(button("previous", "‹").on_click(cx.listener(
                move |this, _, w, cx| {
                    this.panes[side].cycle(true);
                    this.focus(side, w, cx)
                },
            )));
        }
        for (i, tab) in pane.tabs.iter().enumerate().skip(start).take(max_tabs) {
            let view = tab.read(cx);
            let path = view.path();
            let title = display(path.file_name().unwrap_or(path.as_os_str()));
            let selected = i == pane.active;
            strip = strip.child(
                div()
                    .id(("tab", tab.entity_id()))
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(rgb(PAPER)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!selected, |d| {
                        d.text_color(rgb(MUTED)).hover(|s| s.bg(rgb(PANEL)))
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.panes[side].active = i;
                        this.focus(side, w, cx)
                    }))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(title))
                    .when(view.busy, |d| d.child("…")),
            );
        }
        if pane.tabs.len() > max_tabs {
            strip = strip.child(button("next", "›").on_click(cx.listener(
                move |this, _, w, cx| {
                    this.panes[side].cycle(false);
                    this.focus(side, w, cx)
                },
            )));
        }
        strip = strip
            .child(
                button("add", "+")
                    .on_click(cx.listener(move |this, _, w, cx| this.new_tab(side, w, cx))),
            )
            .when(pane.tabs.len() > 1 || self.split, |d| {
                d.child(
                    button("close", "×")
                        .on_click(cx.listener(move |this, _, w, cx| this.close(side, w, cx))),
                )
            })
            .child(
                button("split", if self.split { "Single" } else { "Split" }).on_click(cx.listener(
                    move |this, _, w, cx| {
                        this.active = side;
                        this.toggle(w, cx)
                    },
                )),
            );
        div()
            .id(("pane", side))
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .capture_any_mouse_down(cx.listener(move |this, _, w, cx| {
                if this.active != side {
                    this.focus(side, w, cx);
                }
            }))
            .child(strip)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_hidden()
                    .child(pane.current().clone()),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .flex()
            .bg(rgb(0xc6ccdb))
            .text_color(rgb(INK))
            .text_size(px(13.))
            .capture_key_down(cx.listener(Self::key))
            .map(|d| {
                let state = self.panes[self.active].current().read(cx).state();
                commands::handle(d, &[Scope::Window], &state, cx, Self::run)
            })
            .on_action(cx.listener(|_, _: &menu::Minimize, window, _| {
                if window.is_window_active() {
                    window.minimize_window()
                }
            }))
            .on_action(cx.listener(|_, _: &menu::Zoom, window, _| {
                if window.is_window_active() {
                    window.zoom_window()
                }
            }));
        for side in 0..self.panes.len() {
            if self.split || self.active == side {
                if side == 1 && self.split {
                    root = root.child(div().w(px(1.)).h_full());
                }
                root = root.child(self.pane(side, window, cx));
            }
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_and_closing_keep_each_tabs_state() {
        let mut left = Pane::new(("one", 3, 120, vec!["home"]));
        let mut right = Pane::new(("two", 7, 480, vec!["downloads"]));
        left.add(("three", 0, 0, vec![]));
        right.add(("four", 8, 610, vec!["root"]));
        left.cycle(true);
        assert_eq!(left.current(), &("one", 3, 120, vec!["home"]));
        assert_eq!(right.current(), &("four", 8, 610, vec!["root"]));
        assert!(right.close());
        assert_eq!(right.current(), &("two", 7, 480, vec!["downloads"]));
        assert!(!right.close());
        left.cycle(false);
        assert_eq!(left.current().0, "three");
    }
}
