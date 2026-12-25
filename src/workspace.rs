use super::{
    bar::{hints, Tone},
    toolbar::{tip, tool, Face},
    *,
};
use gpui::{Entity, ModifiersChangedEvent, Task};
use std::time::Duration;

/// Holding ⌘ this long shows shortcuts. A normal shortcut is quicker.
const HOLD: Duration = Duration::from_millis(350);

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
    fn close(&mut self, index: usize) -> bool {
        if self.tabs.len() == 1 {
            return false;
        }
        self.tabs.remove(index);
        if index < self.active || self.active == self.tabs.len() {
            self.active -= 1;
        }
        true
    }
}

pub(super) struct Workspace {
    panes: Vec<Pane<Entity<Explorer>>>,
    active: usize,
    split: bool,
    title: String,
    /// Shortcuts are on screen because ⌘ is held.
    hints: bool,
    /// They have been seen, so the bar no longer mentions them.
    knows_hints: bool,
    hold: Option<Task<()>>,
}

impl Workspace {
    pub(super) fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.upgrade().is_none_or(|v| !v.read(cx).busy(cx))
        });
        cx.observe_window_appearance(window, |_, window, cx| {
            theme::set_appearance(window.appearance(), cx)
        })
        .detach();
        cx.observe_window_activation(window, |this, _, cx| this.hide_hints(cx))
            .detach();
        let first = Self::tab(path, window, cx);
        Self {
            panes: vec![Pane::new(first)],
            active: 0,
            split: false,
            title: String::new(),
            hints: false,
            knows_hints: false,
            hold: None,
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

    fn close(&mut self, side: usize, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes[side].tabs[index].read(cx).busy {
            return;
        }
        if self.panes[side].close(index) {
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
        if let Some(reason) = id.blocked(&tab.read(cx).state(cx)) {
            return tab.update(cx, |view, cx| view.refuse(id, reason, cx));
        }
        match id {
            Id::NewTab => self.new_tab(side, window, cx),
            Id::CloseTab => self.close(side, self.panes[side].active, window, cx),
            Id::Split => self.toggle(window, cx),
            Id::SwitchPane => self.focus(1 - side, window, cx),
            Id::NextTab | Id::PreviousTab => {
                self.panes[side].cycle(id == Id::PreviousTab);
                self.focus(side, window, cx);
            }
            Id::Larger => self.resize(look(cx).step + 1, cx),
            Id::Smaller => self.resize(look(cx).step.saturating_sub(1), cx),
            Id::NormalSize => self.resize(0, cx),
            _ => {}
        }
    }

    fn resize(&mut self, step: usize, cx: &mut Context<Self>) {
        let ratio = theme::set_step(step, cx);
        for tab in self.panes.iter().flat_map(|p| &p.tabs) {
            tab.update(cx, |view, cx| view.rescale(ratio, cx));
        }
    }

    /// Run a command from the toolbar or the bar on the focused tab.
    fn click(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        if id.command().scope == Scope::Window {
            self.run(id, window, cx);
        } else {
            let tab = self.panes[self.active].current().clone();
            tab.update(cx, |view, cx| view.click(id, window, cx));
        }
    }

    fn modifiers(&mut self, event: &ModifiersChangedEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keys = event.modifiers;
        if !keys.platform || keys.control || keys.alt || keys.shift {
            return self.hide_hints(cx);
        }
        self.hold = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD).await;
            let _ = this.update(cx, |this, cx| {
                this.hints = true;
                this.knows_hints = true;
                cx.notify();
            });
        }));
    }

    fn hide_hints(&mut self, cx: &mut Context<Self>) {
        self.hold = None;
        if std::mem::take(&mut self.hints) {
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_hints(cx);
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

    /// One toolbar for the window. It acts on the focused pane.
    fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let width = window.viewport_size().width;
        let tab = self.panes[self.active].current().clone();
        let state = tab.read(cx).steady_state(cx);
        let button = |id: Id, face: Face, on: bool, cx: &mut Context<Self>| {
            tool(id, face, on, &state, look)
                .on_click(cx.listener(move |this, _, window, cx| this.click(id, window, cx)))
        };
        let middle = if self.split {
            div()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .mx(px(6.))
                        .w(px(1.))
                        .h(px(16.))
                        .bg(rgb(look.separator)),
                )
                .child(button(Id::CopyTo, Face::Text("Copy…"), false, cx))
                .child(button(Id::MoveTo, Face::Text("Move…"), false, cx))
                .into_any_element()
        } else {
            let max = if width < px(560.) { 3 } else { 5 };
            // What the buttons and the space between them leave.
            let room = width - px(if width < px(600.) { 190. } else { 230. });
            tab.update(cx, |view, cx| view.path_view(max, room, true, window, cx))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(36.))
            .px(px(6.))
            .bg(rgb(look.chrome))
            .border_b_1()
            .border_color(rgb(look.separator))
            .child(button(Id::Back, Face::Icon(Icon::Back), false, cx))
            .child(button(Id::Forward, Face::Icon(Icon::Forward), false, cx))
            .child(middle)
            .child(button(Id::Search, Face::Icon(Icon::Search), false, cx))
            .child(button(Id::Split, Face::Icon(Icon::Split), self.split, cx))
            .child(button(
                Id::Commands,
                Face::Text(if width < px(600.) { "⌘K" } else { "Commands" }),
                false,
                cx,
            ))
    }

    fn tabs(&self, side: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let pane = &self.panes[side];
        let max_tabs = if self.split { 3 } else { 5 };
        let start = pane
            .active
            .saturating_sub(max_tabs / 2)
            .min(pane.tabs.len().saturating_sub(max_tabs));
        let small = |id: &'static str, shape: Icon| {
            div()
                .id(id)
                .flex_none()
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .hover(|s| s.bg(rgb(look.list)))
                .child(icon(shape, 14., look.text2))
        };
        let step = |back: bool, cx: &mut Context<Self>| {
            let view = cx.weak_entity();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| {
                    this.panes[side].cycle(back);
                    this.focus(side, window, cx)
                });
            }
        };
        let crowded = pane.tabs.len() > max_tabs;
        let mut strip = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(28.))
            .px(px(6.))
            .bg(rgb(look.chrome))
            .border_b_1()
            .border_color(rgb(look.separator))
            .when(crowded, |d| {
                d.child(small("previous", Icon::Back).on_click(step(true, cx)))
            });
        for (i, tab) in pane.tabs.iter().enumerate().skip(start).take(max_tabs) {
            let view = tab.read(cx);
            let title = commands::folder_name(view.path());
            let on = i == pane.active;
            let busy = view.busy;
            strip = strip.child(
                div()
                    .id(("tab", tab.entity_id()))
                    .flex_initial()
                    .w(px(180.))
                    .min_w_0()
                    .h(px(24.))
                    .pl_2()
                    .gap_1()
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if on { look.border } else { look.chrome }))
                    .text_size(px(12.))
                    .text_color(rgb(if on { look.text } else { look.text2 }))
                    .when(on, |d| {
                        d.bg(rgb(look.list)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // The close button may have removed this tab.
                        if i < this.panes[side].tabs.len() {
                            this.panes[side].active = i;
                            this.focus(side, window, cx)
                        }
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .when(busy, |d| d.child(icon(Icon::Running, 12., look.accent)))
                    .when(pane.tabs.len() > 1, |d| {
                        d.child(small("close", Icon::Close).on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                if i < this.panes[side].tabs.len() {
                                    this.close(side, i, window, cx)
                                }
                            },
                        )))
                    }),
            );
        }
        strip
            .when(crowded, |d| {
                d.child(small("next", Icon::Forward).on_click(step(false, cx)))
            })
            .child(
                small("add", Icon::Plus).on_click(
                    cx.listener(move |this, _, window, cx| this.new_tab(side, window, cx)),
                ),
            )
    }

    /// With two panes, each shows its own path. The focused one is marked.
    fn header(&self, side: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let focused = self.active == side;
        let width = window.viewport_size().width / 2.;
        let max = match width {
            w if w < px(270.) => 1,
            w if w < px(430.) => 2,
            _ => 4,
        };
        let tab = self.panes[side].current().clone();
        let (stale, loading) = {
            let view = tab.read(cx);
            (view.browser.stale(), view.slow)
        };
        let room = width - px(if stale || loading { 110. } else { 24. });
        let path = tab.update(cx, |view, cx| {
            view.path_view(max, room, focused, window, cx)
        });
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .pl_1()
            .pr(px(10.))
            .bg(rgb(if focused { look.list } else { look.chrome }))
            .border_b_1()
            .border_color(rgb(look.separator))
            .when(focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(2.))
                        .bg(rgb(look.accent)),
                )
            })
            .child(path)
            .when(stale && !loading, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(look.warn))
                        .child(icon(Icon::Warning, 12., look.warn))
                        .child("Unavailable"),
                )
            })
            .when(loading && !focused, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(look.text2))
                        .child("Loading"),
                )
            })
    }

    fn pane(
        &self,
        side: usize,
        tabs: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
            .when(tabs, |d| d.child(self.tabs(side, cx)))
            .when(self.split, |d| d.child(self.header(side, window, cx)))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_hidden()
                    .child(self.panes[side].current().clone()),
            )
    }

    /// The one bar: the focused pane on the left, activity on the right.
    fn bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let width = f32::from(window.viewport_size().width);
        let view = self.panes[self.active].current().read(cx);
        let state = view.state(cx);
        let (busy, covered) = (view.busy, view.covered().is_some());
        let show_hints = self.hints && !covered;
        let message = view.facts(window, cx).message();
        let (behind, edge, shape) = match message.tone {
            _ if show_hints => (look.chrome, look.border, None),
            Tone::Plain => (look.chrome, look.border, None),
            Tone::Good => (look.chrome, look.border, Some((Icon::Done, look.ok))),
            Tone::Busy => (look.chrome, look.border, Some((Icon::Running, look.accent))),
            Tone::Warning => (look.warn_tint, look.warn, Some((Icon::Warning, look.warn))),
            Tone::Error => (
                look.danger_tint,
                look.danger,
                Some((Icon::Error, look.danger)),
            ),
        };
        let loud = matches!(message.tone, Tone::Warning | Tone::Error);
        let quiet = message.tone == Tone::Plain && !covered;
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .min_h(px(28.))
            .pl(px(14.))
            .pr(px(6.))
            .bg(rgb(behind))
            .border_t_1()
            .border_color(rgb(edge))
            .text_size(px(12.))
            .text_color(rgb(if loud { look.text } else { look.text2 }));
        if show_hints {
            let mut row = div()
                .flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap(px(14.));
            for (id, label) in hints(self.split, width) {
                row = row.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(3.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(look.text))
                                .child(id.command().shortcut()),
                        )
                        .child(label),
                );
            }
            return bar.child(row);
        }
        let mut bar = bar
            .when_some(shape, |d, (shape, color)| d.child(icon(shape, 14., color)))
            .when(!message.strong.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(look.text))
                        .child(toolbar::fit(
                            &message.strong,
                            px(width - 180.),
                            px(12.),
                            FontWeight::SEMIBOLD,
                            window,
                        )),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    // An error may need more than one line to say what to do.
                    .when(message.tone == Tone::Error, |d| d.py(px(5.)))
                    .when(message.tone != Tone::Error, |d| d.truncate())
                    .child(message.text),
            );
        for &(id, label) in message.actions {
            bar = bar.child(
                button(label, label, look)
                    .on_click(cx.listener(move |this, _, window, cx| this.click(id, window, cx)))
                    .tooltip(tip(id, &state)),
            );
        }
        bar.when(message.dismiss, |d| {
            d.child(
                div()
                    .id("dismiss")
                    .flex_none()
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::Close, 14., look.text))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let tab = this.panes[this.active].current().clone();
                        tab.update(cx, |view, cx| {
                            view.error = None;
                            cx.notify();
                        })
                    })),
            )
        })
        .when(busy && !loud, |d| {
            d.child(icon(Icon::Running, 14., look.accent))
                .child(div().flex_none().pr_2().child("Working…"))
        })
        .when(quiet && !busy && !self.knows_hints && width >= 540., |d| {
            d.child(div().flex_none().pr_2().child("Hold ⌘ for shortcuts"))
        })
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let view = self.panes[self.active].current().read(cx);
        let title = commands::folder_name(view.path());
        let state = view.state(cx);
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let sides: Vec<_> = (0..self.panes.len())
            .filter(|&side| self.split || self.active == side)
            .collect();
        let tabs = sides.iter().any(|&side| self.panes[side].tabs.len() > 1);
        let mut body = div().flex().flex_1().min_h_0().overflow_hidden();
        for side in sides {
            if side == 1 && self.split {
                body = body.child(div().flex_none().w(px(1.)).h_full().bg(rgb(look.border)));
            }
            body = body.child(self.pane(side, tabs, window, cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(look.list))
            .text_color(rgb(look.text))
            .text_size(px(13.))
            .capture_key_down(cx.listener(Self::key))
            .on_modifiers_changed(cx.listener(Self::modifiers))
            .map(|d| commands::handle(d, &[Scope::Window], &state, cx, Self::run))
            .on_action(cx.listener(|_, _: &menu::Minimize, window, _| {
                if window.is_window_active() {
                    window.minimize_window()
                }
            }))
            .on_action(cx.listener(|_, _: &menu::Zoom, window, _| {
                if window.is_window_active() {
                    window.zoom_window()
                }
            }))
            .child(self.toolbar(window, cx))
            .child(body)
            .child(self.bar(window, cx))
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
        assert!(right.close(right.active));
        assert_eq!(right.current(), &("two", 7, 480, vec!["downloads"]));
        assert!(!right.close(0));
        left.cycle(false);
        assert_eq!(left.current().0, "three");
    }

    #[test]
    fn closing_another_tab_keeps_the_active_one() {
        let mut pane = Pane::new("a");
        for tab in ["b", "c", "d"] {
            pane.add(tab);
        }
        pane.active = 2;
        assert!(pane.close(0));
        assert_eq!(pane.current(), &"c");
        assert!(pane.close(2));
        assert_eq!(pane.current(), &"c");
        assert!(pane.close(1));
        assert_eq!((pane.current(), pane.active), (&"b", 0));
    }
}
