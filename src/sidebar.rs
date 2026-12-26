//! The sidebar: pinned folders, volumes, and folders that were used last. It
//! draws names that it already knows and never reads a folder.
use super::{
    arrange::{self, Arrangement},
    state::Saved,
    volumes::Volume,
    workspace::Workspace,
    *,
};
use gpui::{anchored, deferred, AnyElement, Point, ScrollHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Pinned,
    Volumes,
    Recent,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Pinned => "Pinned",
            Self::Volumes => "Volumes",
            Self::Recent => "Recent",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Spot {
    section: Section,
    path: PathBuf,
    name: String,
    /// ⌘ and this number open it.
    number: Option<usize>,
    offline: bool,
}

fn spots(saved: &Saved, volumes: &[Volume], offline: impl Fn(&Path) -> bool) -> Vec<Spot> {
    let folder = |section, path: &PathBuf, number| Spot {
        section,
        path: path.clone(),
        name: commands::folder_name(path),
        number,
        offline: offline(path),
    };
    let pinned = saved.pinned().iter().enumerate();
    let pinned = pinned.map(|(i, path)| folder(Section::Pinned, path, (i < 9).then_some(i + 1)));
    let volumes = volumes.iter().map(|volume| Spot {
        section: Section::Volumes,
        path: volume.path.clone(),
        name: volume.name.clone(),
        number: None,
        offline: false,
    });
    let recent = saved.recent.iter();
    let recent = recent.map(|path| folder(Section::Recent, path, None));
    pinned.chain(volumes).chain(recent).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Open,
    Beside,
    Pin,
    Remove,
}

struct SpotMenu {
    at: Point<Pixels>,
    spot: Spot,
}

pub(super) struct Sidebar {
    focus: FocusHandle,
    /// It has the keys. It may be hidden at other times.
    pub(super) focused: bool,
    selected: usize,
    scroll: ScrollHandle,
    menu: Option<SpotMenu>,
    /// Its width while somebody drags the edge.
    dragged: Option<f32>,
}

impl Sidebar {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            focused: false,
            selected: 0,
            scroll: ScrollHandle::new(),
            menu: None,
            dragged: None,
        }
    }
}

impl Sidebar {
    pub(super) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }
}

impl Workspace {
    fn spots(&self, cx: &App) -> Vec<Spot> {
        spots(state::get(cx), volumes::get(cx), |path| {
            volumes::offline(path, cx)
        })
    }

    pub(super) fn arrangement(&self, window: &Window, cx: &App) -> Arrangement {
        Arrangement::new(
            window.viewport_size().width,
            look(cx),
            self.split,
            state::get(cx).sidebar.then(|| {
                let width = self.sidebar.dragged.or(state::get(cx).sidebar_width);
                let width = width.unwrap_or(arrange::SIDEBAR);
                width.clamp(arrange::SIDEBAR_LEAST, arrange::SIDEBAR_MOST)
            }),
        )
    }

    /// The edge between the sidebar and the lists. It can be dragged, and a
    /// double-click puts it back.
    pub(super) fn sidebar_edge(
        &self,
        arrangement: Arrangement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        let dragged = self.sidebar.dragged.is_some();
        div()
            .id("sidebar-edge")
            .absolute()
            .top_0()
            .left(px(arrangement.sidebar - 4.))
            .w(px(8.))
            .h_full()
            .occlude()
            .cursor_col_resize()
            .group("sidebar-edge")
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(3.))
                    .w(px(2.))
                    .h_full()
                    .when(dragged, |d| d.bg(rgb(look.accent)))
                    .group_hover("sidebar-edge", |s| s.bg(rgb(look.accent))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if event.click_count > 1 {
                        this.sidebar.dragged = None;
                        state::change(cx, |saved| saved.sidebar_width = None);
                    } else {
                        this.sidebar.dragged = Some(arrangement.sidebar / (look.wide(1.) / px(1.)));
                    }
                    cx.notify();
                }),
            )
    }

    pub(super) fn dragging_edge(&self) -> bool {
        self.sidebar.dragged.is_some()
    }

    pub(super) fn drag_edge(
        &mut self,
        event: &gpui::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The button was let go outside of the window.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.drop_edge(window, cx);
        }
        let width = event.position.x / look(cx).wide(1.);
        self.sidebar.dragged = Some(width.clamp(arrange::SIDEBAR_LEAST, arrange::SIDEBAR_MOST));
        cx.notify();
    }

    pub(super) fn drop_edge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Remember what was on screen, which may be less than what was asked for.
        let shown = self.arrangement(window, cx).sidebar / (look(cx).wide(1.) / px(1.));
        if self.sidebar.dragged.take().is_some() {
            state::change(cx, |saved| saved.sidebar_width = Some(shown));
        }
        cx.notify();
    }

    /// Give the keys to the sidebar. It opens over the list if it has no place.
    pub(super) fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.panes[self.active].current().clone();
        let here = tab.read(cx).path().to_owned();
        let spots = self.spots(cx);
        let current = spots.iter().position(|spot| spot.path == here);
        self.sidebar.selected = current.unwrap_or(0);
        self.sidebar.focused = true;
        self.sidebar.menu = None;
        self.sidebar.focus.focus(window);
        self.show_spot(&spots);
        tab.update(cx, |tab, cx| {
            tab.aside = true;
            tab.clear_letters(cx);
            tab.notice = None;
            cx.notify();
        });
        cx.notify();
    }

    /// Give the keys back to the list.
    pub(super) fn leave_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(self.active, window, cx);
    }

    pub(super) fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.arrangement(window, cx).docked {
            state::change(cx, |saved| saved.sidebar = false);
            return self.leave_sidebar(window, cx);
        }
        if self.sidebar.focused {
            return self.leave_sidebar(window, cx);
        }
        state::change(cx, |saved| saved.sidebar = true);
        if !self.arrangement(window, cx).docked {
            self.focus_sidebar(window, cx);
        }
        cx.notify();
    }

    /// Scroll to the selected place. Headings are children of the list too.
    fn show_spot(&self, spots: &[Spot]) {
        let at = self.sidebar.selected;
        let mut headings = 0;
        for i in 0..=at.min(spots.len().saturating_sub(1)) {
            let first = i == 0 || spots[i - 1].section != spots[i].section;
            headings += usize::from(first && !spots.is_empty());
        }
        let child = if at == 0 { 0 } else { at + headings };
        self.sidebar.scroll.scroll_to_item(child);
    }

    fn open_spot(
        &mut self,
        spot: &Spot,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_sidebar(window, cx);
        if beside && !spot.offline {
            return self.open_beside(go::Visit::Open(spot.path.clone()), window, cx);
        }
        let tab = self.panes[self.active].current().clone();
        tab.update(cx, |tab, cx| {
            if spot.offline {
                tab.close_overlay(cx);
                tab.error = Some(format!(
                    "{} is not connected. Connect it, then try again.",
                    spot.name
                ));
                return cx.notify();
            }
            tab.visit(go::Visit::Open(spot.path.clone()), false, cx);
        });
    }

    /// ⌘1 to ⌘9 open pinned folders.
    pub(super) fn open_pin(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let spots = self.spots(cx);
        if let Some(spot) = spots.iter().find(|spot| spot.number == Some(number)) {
            return self.open_spot(spot, false, window, cx);
        }
        let tab = self.panes[self.active].current().clone();
        tab.update(cx, |tab, cx| {
            tab.notice = Some(Notice::note(format!(
                "Nothing is pinned as ⌘{number}. Select a folder and press ⌃⌘T to pin it."
            )));
            cx.notify();
        });
    }

    /// Run a command for the folder while the sidebar has the keys.
    fn run_in_folder(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.panes[self.active].current().clone();
        if let Some(reason) = id.blocked(&tab.read(cx).state(cx)) {
            return tab.update(cx, |tab, cx| tab.refuse(id, reason, cx));
        }
        self.leave_sidebar(window, cx);
        tab.update(cx, |tab, cx| tab.run(id, window, cx));
    }

    fn sidebar_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let used = self.sidebar_command(event, window, cx);
        if used {
            window.prevent_default();
        }
        if used || menu::owns(&event.keystroke) {
            cx.stop_propagation();
        }
    }

    fn sidebar_command(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let held = menu::held(event);
        if self.sidebar.menu.is_some() {
            if key.key == "escape" {
                self.sidebar.menu = None;
                cx.notify();
            }
            return true;
        }
        let bare = !key.modifiers.platform && !key.modifiers.control;
        let beside = key.modifiers.alt;
        // Space and other bare keys mean the list, not this.
        let command = commands::for_key(key).filter(|_| !bare || beside);
        if let Some(command) = command.filter(|command| command.id != Id::OpenBeside) {
            if !held || command.id.repeats() {
                self.run_in_folder(command.id, window, cx);
            }
            return true;
        }
        if !bare {
            return false;
        }
        let spots = self.spots(cx);
        let last = spots.len().saturating_sub(1);
        let at = self.sidebar.selected.min(last);
        let next = match key.key.as_str() {
            "enter" => {
                if let Some(spot) = spots.get(at).filter(|_| !held) {
                    self.open_spot(spot, beside, window, cx);
                }
                return true;
            }
            "escape" | "right" | "tab" => {
                self.leave_sidebar(window, cx);
                return true;
            }
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(last),
            "home" | "pageup" => 0,
            "end" | "pagedown" => last,
            _ => {
                let Some(letter) = key.key_char.as_deref() else {
                    return false;
                };
                let letter = ferrum::matching::loose(letter);
                let mut after = (1..=spots.len()).map(|i| (at + i) % spots.len());
                let starts = |i: &usize| {
                    ferrum::matching::loose(&spots[*i].name).starts_with(letter.as_str())
                };
                after.find(starts).unwrap_or(at)
            }
        };
        self.sidebar.selected = next;
        self.show_spot(&spots);
        let tab = self.panes[self.active].current().clone();
        tab.update(cx, |tab, cx| {
            tab.notice = None;
            tab.error = None;
            cx.notify();
        });
        cx.notify();
        true
    }

    fn choose_spot(
        &mut self,
        choice: Choice,
        spot: &Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.menu = None;
        match choice {
            Choice::Open => self.open_spot(spot, false, window, cx),
            Choice::Beside => self.open_spot(spot, true, window, cx),
            Choice::Pin => state::change(cx, |saved| {
                saved.toggle_pin(&spot.path);
            }),
            Choice::Remove => state::change(cx, |saved| {
                saved.recent.retain(|path| *path != spot.path);
            }),
        }
        cx.notify();
    }

    /// The sidebar in its place, or over the list while it has the keys.
    pub(super) fn sidebar_view(
        &self,
        arrangement: Arrangement,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !arrangement.docked && !self.sidebar.focused {
            return None;
        }
        let look = look(cx);
        let tab = self.panes[self.active].current().read(cx);
        let here = tab.path().to_owned();
        let state = tab.state(cx);
        let spots = self.spots(cx);
        let focused = self.sidebar.focused;
        let home = std::env::home_dir();
        let mut list = div()
            .id("places")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar.scroll)
            .pb(px(6.));
        let mut section = None;
        for (i, spot) in spots.iter().enumerate() {
            if section != Some(spot.section) {
                let extra = if section.is_none() { 4. } else { 0. };
                section = Some(spot.section);
                list = list.child(
                    div()
                        .h(px(look.row() + extra))
                        .flex()
                        .items_end()
                        .px(px(14.))
                        .pb(px(4.))
                        .text_size(look.headers())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(look.text2))
                        .child(spot.section.title()),
                );
            }
            let on = focused && i == self.sidebar.selected;
            let current = spot.path == here && !spot.offline;
            let shape = match (spot.section, spot.offline) {
                (Section::Volumes, true) => Icon::DiskOff,
                (Section::Volumes, _) => Icon::Disk,
                (_, true) => Icon::FolderOff,
                _ => icons::for_folder(&spot.path, home.as_deref()),
            };
            let quiet = if on { look.sel_text2 } else { look.text2 };
            let end = match spot.number.filter(|_| self.hints) {
                Some(number) => format!("⌘{number}"),
                None if spot.offline => "Offline".into(),
                None => String::new(),
            };
            let (clicked, pointed) = (spot.clone(), spot.clone());
            list = list.child(
                div()
                    .id(("spot", i))
                    .relative()
                    .flex_none()
                    .h(px(look.row()))
                    .mx(px(6.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded(px(5.))
                    .text_size(look.columns())
                    .whitespace_nowrap()
                    .when(spot.offline && !on, |d| d.text_color(rgb(look.text2)))
                    .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(on, |d| d.bg(rgb(look.sel)).text_color(rgb(look.sel_text)))
                    .when(!on, |d| d.hover(|s| s.bg(rgb(look.off))))
                    .when(current && !on, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(5.))
                                .bottom(px(5.))
                                .w(px(3.))
                                .rounded(px(2.))
                                .bg(rgb(look.accent)),
                        )
                    })
                    .child(icons::in_row(shape, on, look))
                    .child(div().flex_1().min_w_0().truncate().child(spot.name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_size(look.headers())
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(quiet))
                            .child(end),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.open_spot(&clicked, event.modifiers().alt, window, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.sidebar.menu = Some(SpotMenu {
                                at: event.position,
                                spot: pointed.clone(),
                            });
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        let view = div()
            .id("sidebar")
            .flex_none()
            .h_full()
            .w(px(arrangement.sidebar))
            .bg(rgb(look.chrome))
            .border_r_1()
            .border_color(rgb(look.border))
            .text_color(rgb(look.text))
            .when(focused, |d| {
                d.track_focus(&self.sidebar.focus)
                    .on_key_down(cx.listener(Self::sidebar_key))
                    .map(|d| commands::handle(d, &[Scope::Folder], &state, cx, Self::run_in_folder))
            })
            .child(list)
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
            .children(
                self.sidebar
                    .menu
                    .as_ref()
                    .map(|menu| self.spot_menu(menu, cx)),
            );
        Some(if arrangement.docked {
            view.relative().into_any_element()
        } else {
            view.absolute()
                .top_0()
                .left_0()
                .occlude()
                .shadow_lg()
                .into_any_element()
        })
    }

    fn spot_menu(&self, menu: &SpotMenu, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let spot = &menu.spot;
        let pinned = state::get(cx).pinned().contains(&spot.path);
        let choices = [
            (Choice::Open, "Open", !spot.offline),
            (Choice::Beside, "Open in Other Pane", !spot.offline),
            (
                Choice::Pin,
                if pinned { "Unpin" } else { "Pin to Sidebar" },
                spot.section != Section::Volumes,
            ),
            (
                Choice::Remove,
                "Remove from Recent",
                spot.section == Section::Recent,
            ),
        ];
        let mut list = div()
            .id("spot-menu")
            .occlude()
            .w(px(200.))
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(look.border))
            .bg(rgb(look.overlay))
            .shadow_lg()
            .text_size(px(13.))
            .text_color(rgb(look.text))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.sidebar.menu = None;
                cx.notify();
                // This click only closes the menu. A right-click opens the next.
                if event.button != MouseButton::Right {
                    cx.stop_propagation();
                }
            }));
        for (choice, title, shown) in choices {
            if !shown {
                continue;
            }
            let spot = spot.clone();
            list = list.child(
                div()
                    .id(title)
                    .h(px(26.))
                    .mx_1()
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .hover(|s| s.bg(rgb(look.sel)).text_color(rgb(look.sel_text)))
                    .child(title)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_spot(choice, &spot, window, cx)
                    })),
            );
        }
        deferred(
            anchored()
                .position(menu.at)
                .snap_to_window_with_margin(px(8.))
                .child(list),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_come_in_three_groups() {
        let mut saved = Saved::default();
        saved.recent = vec!["/Work/a".into(), "/Volumes/Gone/b".into()];
        for i in 1..=10 {
            saved.toggle_pin(Path::new(&format!("/Pins/{i}")));
        }
        let volumes = [Volume {
            name: "Macintosh HD".into(),
            path: "/".into(),
        }];
        let spots = spots(&saved, &volumes, |path| path.starts_with("/Volumes/Gone"));
        let names: Vec<_> = spots.iter().map(|spot| spot.name.as_str()).collect();
        assert_eq!(names[9..], ["10", "Macintosh HD", "a", "b"]);
        // Only nine have a key.
        assert_eq!((spots[8].number, spots[9].number), (Some(9), None));
        assert_eq!(spots.iter().filter(|spot| spot.offline).count(), 1);
        assert!(spots[12].offline);
    }
}
