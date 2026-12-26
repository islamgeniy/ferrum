use super::{
    arrange::Arrangement,
    bar::{hints, Tone},
    follow::Follow,
    toolbar::{tip, tool, Face},
    *,
};
use gpui::{Div, Entity, ModifiersChangedEvent, Task};
use std::time::Duration;

/// Holding ⌘ this long shows shortcuts. A normal shortcut is quicker.
const HOLD: Duration = Duration::from_millis(350);

// Retain each complete view, including its own scanner, focus and scroll handle.
pub(super) struct Pane<T> {
    tabs: Vec<T>,
    active: usize,
}

impl<T> Pane<T> {
    pub(super) fn new(tab: T) -> Self {
        Self {
            tabs: vec![tab],
            active: 0,
        }
    }
    pub(super) fn current(&self) -> &T {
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
    pub(super) panes: Vec<Pane<Entity<Explorer>>>,
    pub(super) active: usize,
    pub(super) split: bool,
    pub(super) sidebar: sidebar::Sidebar,
    /// The second pane shows what is selected in the first.
    pub(super) follow: Option<Follow>,
    /// The volumes when tabs were told about them last.
    volumes: Vec<volumes::Volume>,
    title: String,
    /// Shortcuts are on screen because ⌘ is held.
    pub(super) hints: bool,
    /// They have been seen, so the bar no longer mentions them.
    knows_hints: bool,
    hold: Option<Task<()>>,
    work: work::Shared,
    /// Someone closed the window while a change was running.
    closing: bool,
    /// The panes and the size of the window as they were saved last.
    layout: state::Layout,
    size: (f32, f32),
}

impl Workspace {
    /// Open the tabs of `layout`, which has at least one. `problem` is something to
    /// tell people first.
    pub(super) fn new(
        layout: state::Layout,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |v, cx| v.may_close(cx)).unwrap_or(true)
        });
        cx.observe_window_appearance(window, |_, window, cx| {
            theme::set_appearance(window.appearance(), cx)
        })
        .detach();
        cx.observe_window_activation(window, |this, _, cx| this.hide_hints(cx))
            .detach();
        let work = cx.new(|_| work::Work::default());
        cx.observe(&work, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&work, window, Self::finished).detach();
        // Changes that others make to the saved folders show up in the sidebar.
        cx.observe_global::<state::Memory>(|_, cx| cx.notify())
            .detach();
        cx.observe_global::<volumes::Volumes>(Self::volumes_changed)
            .detach();
        let mut panes = Vec::new();
        for pane in &layout.panes {
            let tabs = pane.folders.iter();
            let tabs = tabs.map(|folder| Self::tab(folder.clone(), &work, window, cx));
            panes.push(Pane {
                tabs: tabs.collect(),
                active: pane.active,
            });
        }
        let mut this = Self {
            panes,
            active: layout.active,
            split: layout.split,
            sidebar: sidebar::Sidebar::new(cx),
            follow: None,
            volumes: volumes::get(cx).to_vec(),
            title: String::new(),
            hints: false,
            knows_hints: state::get(cx).hints,
            hold: None,
            work,
            closing: false,
            layout,
            size: (0., 0.),
        };
        this.focus(this.active, window, cx);
        let tab = this.panes[this.active].current();
        tab.update(cx, |tab, _| tab.error = problem);
        this
    }

    /// A volume came or went. Tabs on it have to notice.
    fn volumes_changed(&mut self, cx: &mut Context<Self>) {
        let new = volumes::get(cx).to_vec();
        let old = std::mem::replace(&mut self.volumes, new.clone());
        let changed = old.iter().filter(|volume| !new.contains(volume));
        let changed = changed.chain(new.iter().filter(|volume| !old.contains(volume)));
        let changed: Vec<_> = changed.map(|volume| volume.path.clone()).collect();
        for tab in self.all_tabs().cloned().collect::<Vec<_>>() {
            let path = tab.read(cx).path().to_owned();
            let affected = changed.iter().any(|volume| {
                // Every path is on the startup volume, and that one stays.
                volume.parent().is_some() && path.starts_with(volume)
            });
            if affected {
                tab.update(cx, |tab, cx| tab.refresh_quietly(cx));
            }
        }
        cx.notify();
    }

    /// Save which folders are open, so that the next launch goes on from here.
    fn remember(&mut self, window: &Window, cx: &mut Context<Self>) {
        let panes = self.panes.iter().map(|pane| state::Tabs {
            folders: pane
                .tabs
                .iter()
                .map(|tab| tab.read(cx).path().to_owned())
                .collect(),
            active: pane.active,
        });
        let layout = state::Layout {
            panes: panes.collect(),
            active: self.active,
            // Follow is over when Ferrum quits.
            split: self.split && self.follow.is_none(),
        };
        let view = window.viewport_size();
        let size = (f32::from(view.width), f32::from(view.height));
        if (&layout, size) == (&self.layout, self.size) {
            return;
        }
        self.layout = layout.clone();
        self.size = size;
        // This runs while the window is drawn. Tell others afterwards.
        cx.defer(move |cx| {
            state::change(cx, |saved| {
                saved.window = Some(size);
                // JSON holds text. A path that is not text would spoil the file.
                let folders = layout.panes.iter().flat_map(|pane| &pane.folders);
                if folders.into_iter().all(|folder| folder.to_str().is_some()) {
                    saved.layout = layout;
                }
            })
        });
    }

    fn tab(
        path: PathBuf,
        work: &work::Shared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Explorer> {
        let tab = cx.new(|cx| Explorer::new(path, work.clone(), window, cx));
        cx.observe(&tab, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&tab, window, Self::asked).detach();
        tab
    }

    fn asked(
        &mut self,
        tab: &Entity<Explorer>,
        ask: &Ask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let side = self.panes.iter().position(|pane| pane.current() == tab);
        match (ask, side) {
            (Ask::Focus, Some(side)) => self.focus(side, window, cx),
            // Only the focused tab can ask for this.
            (Ask::Beside(visit), Some(side)) if side == self.active => {
                self.open_beside(visit.clone(), window, cx)
            }
            _ => {}
        }
    }

    fn all_tabs(&self) -> impl Iterator<Item = &Entity<Explorer>> {
        self.panes.iter().flat_map(|pane| &pane.tabs)
    }

    /// Whether the window can close now. If a change is running, it closes once
    /// that is done.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.all_tabs().any(|tab| tab.read(cx).busy) {
            return false;
        }
        self.closing = !self.work.read(cx).idle();
        cx.notify();
        !self.closing
    }

    pub(super) fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_close(cx) {
            window.remove_window();
        }
    }

    /// A change ended. Read the folders it touched again, wherever they are open.
    fn finished(
        &mut self,
        work: &work::Shared,
        event: &work::Finished,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs: Vec<_> = self.all_tabs().cloned().collect();
        for tab in tabs {
            let affected = tab.read(cx).browser.current().is_some_and(|folder| {
                let path = folder.path();
                event.folders.contains(path) || event.gone.iter().any(|gone| path.starts_with(gone))
            });
            if affected {
                tab.update(cx, |view, cx| view.refresh_quietly(cx));
            }
        }
        if self.closing && work.read(cx).idle() {
            // Stay open to report a failure.
            self.closing = false;
            if work.read(cx).failure().is_none() {
                window.remove_window();
            }
        }
    }

    /// Go to the last result. The focus stays where it is.
    fn show_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.work.update(cx, |work, cx| work.show_last(cx)) else {
            return;
        };
        let here = self.active;
        let shown = |side: &usize| {
            let folder = self.panes[*side].current().read(cx).browser.current();
            folder.map(Browser::path) == item.parent()
        };
        // A pane that follows does not show its own folder.
        let sides = if self.split && self.follow.is_none() {
            vec![here, 1 - here]
        } else {
            vec![here]
        };
        let stacked = self.arrangement(window, cx).stacked;
        if let Some(side) = sides.into_iter().find(shown) {
            let tab = self.panes[side].current().clone();
            tab.update(cx, |view, cx| view.show(&item, cx));
            // With one list on screen, the result is only in view over there.
            if side != here && stacked {
                self.focus(side, window, cx);
            }
            return;
        }
        let narrow = window.viewport_size().width < look(cx).wide(600.);
        if narrow {
            let tab = self.panes[here].current().clone();
            let visit = go::Visit::Show(item);
            return tab.update(cx, |view, cx| view.visit(visit, false, cx));
        }
        self.open_beside(go::Visit::Show(item), window, cx);
    }

    /// A click keeps the window open. Menus and overlays hide a click from the
    /// views behind them, so this listens to the window itself.
    fn any_click(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let listen = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase.capture() {
                    let _ = view.update(cx, |this, cx| {
                        if std::mem::take(&mut this.closing) {
                            cx.notify();
                        }
                    });
                }
            });
        };
        gpui::canvas(|_, _, _| (), listen).absolute().size_0()
    }

    pub(super) fn focus(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = side;
        self.sidebar.focused = false;
        self.tell_tabs(cx);
        self.panes[side].current().read(cx).focus.focus(window);
        cx.notify();
    }

    /// Tabs draw themselves and have to know about the window around them.
    pub(super) fn tell_tabs(&self, cx: &mut Context<Self>) {
        for pane in &self.panes {
            let (tab, tabs) = (pane.current(), pane.tabs.len());
            let view = tab.read(cx);
            if (view.split, view.tabs, view.aside) != (self.split, tabs, false) {
                tab.update(cx, |view, cx| {
                    view.split = self.split;
                    view.aside = false;
                    view.tabs = tabs;
                    cx.notify()
                });
            }
        }
    }

    pub(super) fn duplicate(
        &self,
        side: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Explorer> {
        let view = self.panes[side].current().read(cx);
        Self::tab(view.path().to_owned(), &self.work, window, cx)
    }

    fn new_tab(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.duplicate(side, window, cx);
        self.panes[side].add(tab);
        self.focus(side, window, cx);
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_follow(false, cx);
        if self.panes.len() == 1 {
            let second = self.duplicate(self.active, window, cx);
            self.panes.push(Pane::new(second));
        }
        self.split = !self.split;
        // The second pane opens beside this one. The focus stays.
        self.focus(self.active, window, cx);
    }

    /// Go somewhere in the other pane, which opens if it is closed. This only
    /// navigates. The focus stays where it is.
    pub(super) fn open_beside(
        &mut self,
        visit: go::Visit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_follow(false, cx);
        let here = self.active;
        if self.panes.len() == 1 {
            let (folder, item) = match visit {
                go::Visit::Open(folder) => (folder, None),
                go::Visit::Show(item) => (item.parent().unwrap_or(&item).to_owned(), Some(item)),
            };
            let tab = Self::tab(folder, &self.work, window, cx);
            tab.update(cx, |tab, _| tab.reveal = item);
            self.panes.push(Pane::new(tab));
        } else {
            let tab = self.panes[1 - here].current().clone();
            tab.update(cx, |tab, cx| tab.visit(visit, false, cx));
        }
        self.split = true;
        self.focus(here, window, cx);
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
            self.quit(window, cx);
        }
    }

    /// Run a tab or pane command. Folder commands belong to the focused tab.
    fn run(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.active;
        let tab = self.panes[side].current().clone();
        if let Some(reason) = id.blocked(&tab.read(cx).state(cx)) {
            return tab.update(cx, |view, cx| view.refuse(id, reason, cx));
        }
        // An overlay belongs to the tab it was opened in.
        if !matches!(id, Id::Larger | Id::Smaller | Id::NormalSize) {
            tab.update(cx, |view, cx| view.close_overlay(cx));
        }
        match id {
            Id::NewTab => {
                self.end_follow(true, cx);
                self.new_tab(side, window, cx)
            }
            Id::CloseTab => {
                self.end_follow(true, cx);
                self.close(side, self.panes[side].active, window, cx)
            }
            Id::Split => self.toggle(window, cx),
            Id::Follow => self.toggle_follow(window, cx),
            Id::SwitchPane if self.follow.is_some() => self.enter_followed(None, window, cx),
            Id::SwitchPane => self.focus(1 - side, window, cx),
            Id::Sidebar => self.toggle_sidebar(window, cx),
            Id::GoSidebar if self.sidebar.focused => self.leave_sidebar(window, cx),
            Id::GoSidebar => self.focus_sidebar(window, cx),
            Id::NextTab | Id::PreviousTab => {
                self.panes[side].cycle(id == Id::PreviousTab);
                self.focus(side, window, cx);
            }
            Id::ShowResult => self.show_result(window, cx),
            Id::Forget => self.forget(window, cx),
            Id::Larger => self.resize(look(cx).step + 1, cx),
            Id::Smaller => self.resize(look(cx).step.saturating_sub(1), cx),
            Id::NormalSize => self.resize(0, cx),
            _ => {}
        }
    }

    /// Ask, then forget the folders that were opened. Pinned folders stay.
    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            "Clear remembered folders?",
            Some("Go to Folder and Recent start empty. Pinned folders and your files stay."),
            &["Cancel", "Clear"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
                state::clear(home.as_deref(), cx);
                let tab = this.panes[this.active].current().clone();
                tab.update(cx, |tab, cx| {
                    tab.notice = Some("Remembered folders cleared".into());
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn resize(&mut self, step: usize, cx: &mut Context<Self>) {
        let ratio = theme::set_step(step, cx);
        let step = look(cx).step;
        state::change(cx, |saved| saved.text = step);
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
                state::change(cx, |saved| saved.hints = true);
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
        self.closing = false;
        let key = &event.keystroke;
        if key.modifiers.platform && !key.modifiers.control && key.key == "q" {
            self.quit(window, cx);
        } else {
            let tab = self.panes[self.active].current().read(cx);
            let Some(command) = commands::for_key(key)
                .filter(|c| c.scope == Scope::Window && tab.item_menu.is_none())
                .filter(|c| match c.id {
                    // In the sidebar, Tab goes back to the list.
                    Id::SwitchPane => self.split && !tab.typing() && !self.sidebar.focused,
                    Id::GoSidebar => !tab.typing(),
                    _ => true,
                })
            else {
                let number = key
                    .key
                    .parse()
                    .ok()
                    .filter(|number| (1..=9).contains(number));
                let bare = gpui::Modifiers::command() == key.modifiers;
                let free = tab.item_menu.is_none() && !tab.typing() && !tab.busy;
                if let Some(number) = number.filter(|_| bare && free) {
                    if !menu::held(event) {
                        self.open_pin(number, window, cx);
                    }
                    cx.stop_propagation();
                    window.prevent_default();
                }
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
        // With another folder over there, an arrow points at it.
        let target = tab.read(cx).beside.is_some() && state.beside_ready();
        let arrow = if self.active == 0 {
            Icon::ToRight
        } else {
            Icon::ToLeft
        };
        let toward = |word, alone| match target {
            true => Face::Toward(word, arrow),
            false => Face::Text(alone),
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
                .child(button(Id::CopyTo, toward("Copy", "Copy…"), false, cx))
                .child(button(Id::MoveTo, toward("Move", "Move…"), false, cx))
                .when(width >= look.wide(600.), |d| {
                    d.child(
                        div()
                            .mx(px(6.))
                            .w(px(1.))
                            .h(px(16.))
                            .bg(rgb(look.separator)),
                    )
                    .child(button(
                        Id::Follow,
                        Face::Text("Follow"),
                        self.follow.is_some(),
                        cx,
                    ))
                })
                .into_any_element()
        } else {
            let max = if width < px(560.) { 3 } else { 5 };
            // What the buttons and the space between them leave.
            let room = width - px(if width < px(600.) { 220. } else { 260. });
            tab.update(cx, |view, cx| {
                view.path_view(max, room, true, true, window, cx)
            })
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
            .child(button(Id::Sidebar, Face::Icon(Icon::Sidebar), false, cx))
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
    fn header(
        &self,
        side: usize,
        arrangement: Arrangement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        let focused = self.active == side;
        let width = px(if arrangement.stacked {
            arrangement.pane / 2.
        } else {
            arrangement.pane
        });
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
        // Copy and Move aim at the pane that does not have the focus.
        let target = !focused && !stale && !loading && {
            let active = self.panes[self.active].current().read(cx);
            active.beside.is_some() && active.beside_waits.is_none()
        };
        let room = width
            - px(if stale || target || (loading && !focused) {
                110.
            } else {
                24.
            });
        let path = tab.update(cx, |view, cx| {
            view.path_view(max, room, focused, false, window, cx)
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
            // The sidebar has a line of its own while it has the keys.
            .when(focused && !self.sidebar.focused, |d| {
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
            .when(target, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(look.text2))
                        .child("Copy target"),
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

    /// In a narrow window both headers stay, so that the target of a copy keeps
    /// its name on screen.
    fn headers(
        &self,
        arrangement: Arrangement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let border = look(cx).border;
        let mut line = div().flex().flex_none();
        for side in 0..2 {
            line = line.child(
                div()
                    .id(("header", side))
                    .flex_1()
                    .min_w_0()
                    .when(side == 1, |d| d.border_l_1().border_color(rgb(border)))
                    .capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
                        if this.active != side || this.sidebar.focused {
                            this.focus(side, window, cx);
                        }
                    }))
                    .child(self.header(side, arrangement, window, cx)),
            );
        }
        line
    }

    fn pane(
        &self,
        side: usize,
        tabs: bool,
        arrangement: Arrangement,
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
                if this.active != side || this.sidebar.focused {
                    this.focus(side, w, cx);
                }
            }))
            .when(tabs, |d| d.child(self.tabs(side, cx)))
            .when(self.split && !arrangement.stacked, |d| {
                d.child(self.header(side, arrangement, window, cx))
            })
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
        let covered = view.covered().is_some();
        let show_hints = self.hints && !covered;
        let facts = bar::Facts {
            closing: self.closing,
            ..view.facts(cx)
        };
        let mut message = facts.message();
        let work = self.work.read(cx);
        let active = work.progress().is_some() || work.last().is_some_and(|(_, fresh)| fresh);
        // What is running, or the last result, needs about half of the bar.
        let room = px(if active { width * 0.45 } else { width - 180. });
        if active && message.tone == Tone::Plain && !message.strong.is_empty() {
            let bold = FontWeight::SEMIBOLD;
            let used = toolbar::width(&message.strong, px(12.), bold, window)
                + toolbar::width(&message.text, px(12.), FontWeight::NORMAL, window);
            if used + px(40.) > room {
                message.text.clear();
            }
        }
        let (behind, edge, shape) = match message.tone {
            _ if show_hints => (look.chrome, look.border, None),
            Tone::Plain => (look.chrome, look.border, None),
            Tone::Note => (look.chrome, look.border, Some((Icon::Error, look.text2))),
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
                            room,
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
                        let own = tab.update(cx, |view, cx| {
                            cx.notify();
                            view.error.take().is_some()
                        });
                        if !own {
                            this.work.update(cx, |work, cx| work.dismiss(cx));
                        }
                    })),
            )
        })
        .when(!loud && !self.closing, |d| {
            self.activity(d, quiet, window, cx)
        })
    }

    /// The right end of the bar: what is running, or else the last result.
    fn activity(&self, bar: Div, quiet: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let wide = window.viewport_size().width >= px(540.);
        let room = px(if wide { 220. } else { 120. });
        let name = |name: &str| {
            let weight = FontWeight::SEMIBOLD;
            div()
                .flex_none()
                .font_weight(weight)
                .text_color(rgb(look.text))
                .child(toolbar::fit(name, room, px(12.), weight, window))
        };
        let work = self.work.read(cx);
        let line = div().flex().flex_none().items_center().gap(px(5.)).pr_2();
        if let Some((doing, item, place, time, others)) = work.progress() {
            return bar.child(
                line.child(icon(Icon::Running, 14., look.accent))
                    .child(doing)
                    .child(name(&item))
                    .when_some(place.filter(|_| wide), |d, place| {
                        d.child(format!("to {place}"))
                    })
                    .child(time)
                    .when(others > 0, |d| d.child(format!("and {others} more"))),
            );
        }
        if let Some((last, true)) = work.last() {
            let line = line
                .child(icon(Icon::Done, 14., look.ok))
                .child(last.done)
                .child(name(&last.name))
                .when(wide && last.done != "Created", |d| {
                    d.child(format!("to {}", last.place))
                });
            let state = self.panes[self.active].current().read(cx).state(cx);
            return bar.child(line).child(
                button("show", "Show", look)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.click(Id::ShowResult, window, cx)),
                    )
                    .tooltip(tip(Id::ShowResult, &state)),
            );
        }
        bar.when(quiet && !self.knows_hints && wide, |d| {
            d.child(div().flex_none().pr_2().child("Hold ⌘ for shortcuts"))
        })
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.remember(window, cx);
        native::begin();
        let look = look(cx);
        let view = self.panes[self.active].current().read(cx);
        let title = commands::folder_name(view.path());
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        if self.follow.is_some() && self.arrangement(window, cx).stacked {
            self.end_follow(true, cx);
            let tab = self.panes[self.active].current().clone();
            tab.update(cx, |tab, _| {
                tab.notice = Some(Notice::note("Follow is off. It needs a wider window."));
            });
        }
        self.follow_selection(cx);
        let arrangement = self.arrangement(window, cx);
        let both = self.split && !arrangement.stacked;
        let sides: Vec<_> = (0..self.panes.len())
            .filter(|&side| both || self.active == side)
            .collect();
        // Both lists start at the same height, and the other pane has no tabs now.
        let tabs = self.follow.is_none();
        let tabs = tabs && sides.iter().any(|&side| self.panes[side].tabs.len() > 1);
        // Overlays start below the column titles.
        let above = if tabs { 28. } else { 0. } + if both { 28. } else { 0. };
        let top = px(above + look.row() + 6.);
        let tab = self.panes[self.active].current().clone();
        let cramped = window.viewport_size().width < look.wide(600.);
        for &side in &sides {
            let tab = self.panes[side].current().clone();
            let other = self.panes.get(1 - side).filter(|_| self.split);
            let other = other.map(|pane| pane.current().read(cx));
            let beside = other.map(|other| other.path().to_owned());
            let following = self.follow.is_some();
            let waits = other.and_then(|other| match other {
                _ if following => Some(follow::WAITS),
                other if other.loading => Some("Other pane is still loading"),
                other if other.browser.stale() || other.browser.current().is_none() => {
                    Some("The folder in the other pane is unavailable")
                }
                _ => None,
            });
            tab.update(cx, |tab, _| {
                tab.width = px(arrangement.pane);
                tab.beside = beside.filter(|beside| beside != tab.path());
                tab.beside_waits = waits;
                tab.following = following;
                tab.cramped = cramped;
            });
        }
        let state = self.panes[self.active].current().read(cx).state(cx);
        // The headers of both panes are above the lists in a narrow window.
        let start = px(if arrangement.stacked { 36. + 28. } else { 36. });
        let overlay = tab.update(cx, |view, cx| view.overlay(top, start, window, cx));
        let sidebar = self.sidebar_view(arrangement, cx);
        let (docked, over) = match sidebar {
            Some(view) if arrangement.docked => (Some(view), None),
            view => (None, view),
        };
        let edge = arrangement
            .docked
            .then(|| self.sidebar_edge(arrangement, cx));
        // The views of macOS are above everything that is drawn here.
        let covered = overlay.is_some()
            || self.sidebar.menu_open()
            || self.all_tabs().any(|tab| tab.read(cx).menu_open())
            || cx.has_active_drag();
        let mut body = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .children(docked);
        for side in sides {
            if side == 1 && both {
                body = body.child(div().flex_none().w(px(1.)).h_full().bg(rgb(look.border)));
            }
            body = match self.follow.as_ref().filter(|_| side != self.active) {
                Some(follow) => body.child(self.follow_view(follow, arrangement, window, cx)),
                None => body.child(self.pane(side, tabs, arrangement, window, cx)),
            };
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
            .children(
                arrangement
                    .stacked
                    .then(|| self.headers(arrangement, window, cx)),
            )
            .when(self.dragging_edge(), |d| {
                d.cursor_col_resize()
                    .on_mouse_move(cx.listener(Self::drag_edge))
                    .capture_any_mouse_up(
                        cx.listener(|this, _, window, cx| this.drop_edge(window, cx)),
                    )
            })
            .child(body.children(edge).children(over).children(overlay))
            .child(self.bar(window, cx))
            .child(self.any_click(cx))
            .child(
                gpui::canvas(|_, _, _| (), move |_, (), _, _| native::end(covered))
                    .absolute()
                    .size_0(),
            )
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
