use ferrum::{BackgroundBrowser, Browser, Entry};
use gpui::{
    div, prelude::*, px, rgb, size, uniform_list, App, Application, Bounds, ClickEvent, Context,
    FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, ScrollStrategy,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
};

#[cfg(feature = "benchmark")]
#[path = "../benchmark.rs"]
mod benchmark;

#[path = "../commands.rs"]
mod commands;
use commands::{Id, Scope};
#[path = "../drag_drop.rs"]
mod drag_drop;
#[path = "../file_actions.rs"]
mod file_actions;
use file_actions::Edit;
#[path = "../git_status.rs"]
mod git_status;
#[path = "../history.rs"]
mod history;
#[path = "../item_menu.rs"]
mod item_menu;
#[path = "../menu.rs"]
mod menu;
#[path = "../open_app.rs"]
mod open_app;
#[path = "../palette.rs"]
mod palette;
#[path = "../preview.rs"]
mod preview;
#[path = "../quick_look.rs"]
mod quick_look;
#[path = "../recovery.rs"]
mod recovery;
#[path = "../search.rs"]
mod search;
#[path = "../search_view.rs"]
mod search_view;
#[path = "../trash_dialog.rs"]
mod trash_dialog;
#[path = "../workspace.rs"]
mod workspace;
use history::{Direction, History};

const PAPER: u32 = 0xffffff;
const PANEL: u32 = 0xf5f6fa;
const INK: u32 = 0x202334;
const MUTED: u32 = 0x53596c;
const INDIGO: u32 = 0x4147bf;
const DANGER: u32 = 0xa92f34;

/// Row height in points.
const ROW: f32 = 34.;

struct Explorer {
    quick_look_active: bool,
    git: Option<git_status::Snapshot>,
    palette: Option<palette::Palette>,
    item_menu: Option<item_menu::ItemMenu>,
    preview: Option<preview::Preview>,
    search: Option<search_view::Search>,
    history: History,
    split: bool,
    /// Tabs in this pane.
    tabs: usize,
    browser: BackgroundBrowser,
    initial: PathBuf,
    wake: async_channel::Sender<()>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    selected: usize,
    loading: bool,
    busy: bool,
    reveal: Option<PathBuf>,
    notice: Option<String>,
    error: Option<String>,
}

fn open(path: PathBuf, wake: async_channel::Sender<()>) -> io::Result<BackgroundBrowser> {
    BackgroundBrowser::open_with_notify(path, move || {
        let _ = wake.try_send(());
    })
}

// On ascent, select the first child on the old path. On refresh preserve the
// exact native name, even when multiple filenames look alike on screen.
fn selection_name<'a>(old: &'a Path, new: &Path, selected: Option<&'a OsStr>) -> Option<&'a OsStr> {
    if old == new {
        return selected;
    }
    old.strip_prefix(new).ok()?.iter().next()
}

fn display(name: &OsStr) -> String {
    let mut text = String::new();
    for c in name.to_string_lossy().chars() {
        if c.is_control() {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}

enum Action {
    Travel(Direction),
    Parent,
    Jump(PathBuf),
    Enter,
    Contents,
    Hidden,
    Refresh,
    Recover,
}

impl Explorer {
    fn new(initial: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.clear_preview(None, cx))
            .detach();
        let focus = cx.focus_handle();
        focus.focus(window);
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.close_item_menu(cx);
            }
        })
        .detach();
        let (wake, events) = async_channel::bounded(1);
        let browser = open(initial.clone(), wake.clone()).expect("Cannot start the scan worker");
        cx.spawn(async move |view, cx| {
            while events.recv().await.is_ok() {
                if view.update(cx, |view, cx| view.complete(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            quick_look_active: false,
            git: None,
            palette: None,
            item_menu: None,
            preview: None,
            search: None,
            history: History::default(),
            split: false,
            tabs: 1,
            browser,
            initial,
            wake,
            focus,
            scroll: UniformListScrollHandle::new(),
            selected: 0,
            loading: true,
            busy: false,
            reveal: None,
            notice: None,
            error: None,
        }
    }

    fn path(&self) -> &Path {
        self.browser
            .current()
            .map_or(self.initial.as_path(), Browser::path)
    }

    fn complete(&mut self, cx: &mut Context<Self>) {
        let previous_id = self.browser.current().map(|b| b.directory_id);
        let position = History::capture(self.browser.current(), self.selected, &self.scroll);
        let Some(result) = self.browser.poll() else {
            return;
        };
        self.loading = false;
        // The menu was opened for a row that may have moved.
        self.item_menu = None;
        let reveal = self.reveal.take();
        match result {
            Err(error) => {
                self.history.cancel_pending();
                self.error = Some(recovery::describe("Could not read folder", &error));
            }
            Ok(()) => {
                #[cfg(feature = "benchmark")]
                benchmark::loaded();
                let current = self.browser.current().unwrap();
                let refresh_git = self.git.is_some() && previous_id == Some(current.directory_id);
                self.git = None;
                self.search = None;
                let row = history::landing_row(position.as_ref(), reveal.as_deref(), current);
                if let Some(index) = self.history.success(position, current, &self.scroll) {
                    self.selected = index;
                } else {
                    self.selected = row;
                    if !current.entries().is_empty() {
                        self.scroll
                            .scroll_to_item(self.selected, ScrollStrategy::Center);
                    }
                }
                self.error = None;
                if refresh_git {
                    self.refresh_git(cx);
                }
            }
        }
        cx.notify();
    }

    fn package_selected(&self) -> bool {
        self.browser
            .current()
            .and_then(|b| b.entries().get(self.selected))
            .is_some_and(|e| e.package)
    }

    fn mutations_disabled(&self) -> bool {
        self.busy || self.loading || self.browser.stale()
    }

    fn navigate(&mut self, action: Action) -> io::Result<()> {
        let Some(current) = self.browser.current() else {
            if self.loading {
                return Ok(());
            }
            let path = match action {
                Action::Recover => {
                    self.browser.recover_parent();
                    return Ok(());
                }
                Action::Refresh => self.initial.clone(),
                Action::Parent => self
                    .initial
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."))
                    .to_owned(),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "Reload or go up to another folder",
                    ))
                }
            };
            self.browser = open(path.clone(), self.wake.clone())?;
            self.initial = path;
            return Ok(());
        };
        match action {
            Action::Recover => {
                self.browser.recover_parent();
                Ok(())
            }
            Action::Travel(direction) => self.history.request(direction, &mut self.browser),
            Action::Jump(path) => self.browser.ancestor(path),
            Action::Hidden => self.browser.request("h"),
            Action::Refresh => self.browser.request("r"),
            Action::Parent => self.browser.request(".."),
            Action::Enter | Action::Contents => {
                let package = self.package_selected();
                if package != matches!(action, Action::Contents) {
                    return Err(io::Error::other(if package {
                        "Package selected. Use ⇧⌘O to show its contents."
                    } else {
                        "Select a package first."
                    }));
                }
                if !current
                    .entries()
                    .get(self.selected)
                    .is_some_and(|e| e.kind.is_dir())
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Select a folder to open it",
                    ));
                }
                self.browser.request(&(self.selected + 1).to_string())
            }
        }
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.notice = None;
        let travel = matches!(action, Action::Travel(_));
        match self.navigate(action) {
            Ok(()) => {
                if !travel {
                    self.history.cancel_pending();
                }
                self.loading = true;
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.key(event, window, cx);
        if menu::owns(&event.keystroke) {
            cx.stop_propagation();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.item_menu.is_some() {
            self.item_menu_key(event, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.busy {
            return;
        }
        let key = &event.keystroke;
        let held = menu::held(event);
        let command = commands::for_key(key);
        let covered = self.preview.is_some() || self.search.is_some() || self.palette.is_some();
        if key.modifiers.platform
            && (key.modifiers.control || key.modifiers.alt)
            && (covered || command.is_none())
        {
            return; // Leave system shortcuts such as ⌃⌘F to the menu bar.
        }
        if self.preview.is_some() {
            if !held && matches!(key.key.as_str(), "escape" | "space" | "enter") {
                self.close_preview(window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.search.is_some() {
            self.search_key(key, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.palette.is_some() {
            if command.is_some_and(|c| c.id == Id::Commands) {
                self.toggle_palette(cx);
            } else {
                self.palette_key(event, window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if let Some(command) = command {
            // A held key must not enter a folder and then open what is inside.
            if !held || command.id.repeats() {
                self.run(command.id, window, cx);
            }
            window.prevent_default();
            return;
        }
        if key.modifiers.platform {
            return;
        }
        match key.key.as_str() {
            "enter" if key.modifiers.control => self.item_menu_from_keyboard(cx),
            "enter" | "right" if held => {}
            "enter" if self.can_preview() => self.run(Id::Preview, window, cx),
            "enter" | "right" => self.act(Action::Enter, cx),
            "backspace" | "left" => self.run(Id::Up, window, cx),
            "up" | "down" => {
                let Some(last) = self
                    .browser
                    .current()
                    .and_then(|b| b.entries().len().checked_sub(1))
                else {
                    return;
                };
                let down = key.key == "down";
                self.selected = if down {
                    (self.selected + 1).min(last)
                } else {
                    self.selected.saturating_sub(1)
                };
                self.scroll.scroll_to_item(
                    self.selected,
                    if down {
                        ScrollStrategy::Bottom
                    } else {
                        ScrollStrategy::Top
                    },
                );
                self.error = None;
                self.notice = None;
                cx.notify();
            }
            _ => {}
        }
    }

    /// Run a command when a button is clicked.
    fn press(id: Id, cx: &mut Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
        let view = cx.weak_entity();
        move |_, window, cx| {
            let _ = view.update(cx, |this, cx| this.run(id, window, cx));
        }
    }

    fn row(
        &self,
        index: usize,
        entry: &Entry,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected == index;
        let folder = entry.kind.is_dir();
        let kind = match commands::Kind::of(entry) {
            commands::Kind::Package => "Package",
            commands::Kind::Folder => "Folder",
            commands::Kind::Link => "Link",
            commands::Kind::File => "File",
            commands::Kind::Other => "Other",
        };
        let icon = if selected && focused {
            PAPER
        } else if folder {
            INDIGO
        } else {
            MUTED
        };
        div()
            .id(("entry", index))
            .map(|d| self.draggable(d, entry, cx))
            .w_full()
            .h(px(ROW))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_md()
            .when(selected && focused, |row| {
                row.bg(rgb(INDIGO)).text_color(rgb(PAPER))
            })
            .when(selected && !focused, |row| row.bg(rgb(0xe6e8f1)))
            .when(!selected, |row| row.hover(|s| s.bg(rgb(PANEL))))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if this.busy {
                    return;
                }
                this.selected = index;
                this.notice = None;
                if event.click_count() == 2 {
                    this.run(Id::Open, window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if !this.busy {
                        this.selected = index;
                        this.open_item_menu(event.position, item_menu::ITEM, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .w(px(18.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .when(folder, |d| {
                        d.child(div().bg(rgb(icon)).w(px(8.)).h(px(3.)).rounded_sm())
                    })
                    .child(
                        div()
                            .rounded_sm()
                            .when(folder, |d| d.bg(rgb(icon)).h(px(11.)))
                            .when(!folder, |d| {
                                d.w(px(13.)).h(px(16.)).border_1().border_color(rgb(icon))
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(display(&entry.name)),
            )
            .when_some(
                self.git.as_ref().and_then(|git| git.label(&entry.name)),
                |d, (label, color)| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if selected && focused { PAPER } else { color }))
                            .child(label),
                    )
                },
            )
            .child(
                div()
                    .w(px(if self.split && !entry.package {
                        48.
                    } else {
                        80.
                    }))
                    .text_size(px(13.))
                    .when(!selected, |d| d.text_color(rgb(MUTED)))
                    .child(kind),
            )
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(palette) = &self.palette {
            return palette.render(self, cx).into_any_element();
        }
        if let Some(preview) = &self.preview {
            return preview.render(self, cx).into_any_element();
        }
        if let Some(search) = &self.search {
            return self.search_view(search, window, cx).into_any_element();
        }
        let count = self.browser.current().map_or(0, |b| b.entries().len());
        #[cfg(feature = "benchmark")]
        if count > 0 && benchmark::frame(window, &self.scroll, count) {
            self.act(Action::Refresh, cx);
        }
        let compact = self.split || window.viewport_size().width < px(630.);
        let state = self.state();
        let browser = self.browser.current();
        let path = self.path();
        let hidden = browser.is_some_and(Browser::hidden);
        let mut crumbs = div()
            .flex_1()
            .min_w(px(0.))
            .overflow_hidden()
            .flex()
            .items_center();
        let ancestors: Vec<_> = path.ancestors().take(if compact { 2 } else { 5 }).collect();
        for (level, ancestor) in ancestors.into_iter().enumerate().rev() {
            let name = display(ancestor.file_name().unwrap_or(ancestor.as_os_str()));
            let target = ancestor.to_owned();
            crumbs = crumbs
                .child(
                    div()
                        .id(("crumb", level))
                        .child(name)
                        .truncate()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .when(level == 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .when(level > 0 && browser.is_some(), |d| {
                            d.cursor_pointer()
                                .text_color(rgb(MUTED))
                                .hover(|s| s.bg(rgb(PAPER)).text_color(rgb(INDIGO)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.act(Action::Jump(target.clone()), cx)
                                }))
                        }),
                )
                .when(level > 0, |d| d.child("›"));
        }

        let toolbar = div()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .h(px(50.))
            .flex_none()
            .bg(rgb(PANEL))
            .child(
                button("back", "←")
                    .when(!self.history.can(Direction::Back), |d| d.opacity(0.35))
                    .when(self.history.can(Direction::Back), |d| {
                        d.on_click(Self::press(Id::Back, cx))
                    }),
            )
            .child(
                button("forward", "→")
                    .when(!self.history.can(Direction::Forward), |d| d.opacity(0.35))
                    .when(self.history.can(Direction::Forward), |d| {
                        d.on_click(Self::press(Id::Forward, cx))
                    }),
            )
            .child(button("up", "↑").on_click(Self::press(Id::Up, cx)))
            .child(crumbs)
            .when(browser.is_some(), |d| {
                d.child(
                    button("search", if compact { "Find" } else { "Search  ⌘F" })
                        .on_click(Self::press(Id::Search, cx)),
                )
                .child(
                    button("hidden", if compact { "⌘." } else { "Hidden  ⌘." })
                        .when(hidden, |d| d.bg(rgb(INDIGO)).text_color(rgb(PAPER)))
                        .on_click(Self::press(Id::Hidden, cx)),
                )
            })
            .child(
                button("reload", if compact { "↻" } else { "Reload  ⌘R" })
                    .on_click(Self::press(Id::Reload, cx)),
            );
        let status = if self.busy {
            "Working…".into()
        } else if self.loading {
            "Reading folder…".into()
        } else if let Some(notice) = &self.notice {
            notice.clone()
        } else if browser.is_none() {
            "Use ↑ to go up or reload to retry".into()
        } else if count == 1 {
            "1 item".into()
        } else {
            format!("{count} items")
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .id(("explorer", cx.entity_id()))
            .map(|d| self.pane_drop(d, cx))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .map(|d| {
                let scopes = [Scope::Item, Scope::Folder];
                commands::handle(d, &scopes, &state, cx, Self::run)
            })
            .when_some(self.item_menu.as_ref(), |d, menu| {
                d.child(self.item_menu_view(menu, &state, cx))
            })
            .bg(rgb(PAPER))
            .text_color(rgb(INK))
            .text_size(px(15.))
            .child(toolbar)
            .when(browser.is_some(), |d| {
                d.child(self.edit_bar(compact, &state, cx))
            })
            .when_some(self.git.as_ref(), |d, git| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .h(px(30.))
                        .px_3()
                        .gap_2()
                        .bg(rgb(PANEL))
                        .text_size(px(13.))
                        .text_color(rgb(MUTED))
                        .child(div().flex_1().min_w_0().truncate().child(git.summary()))
                        .child(button("hide-git", "Hide").on_click(Self::press(Id::Git, cx))),
                )
            })
            .when(self.browser.stale() && !self.loading, |d| {
                d.child(
                    div()
                        .px_4()
                        .py_1()
                        .flex()
                        .gap_2()
                        .items_center()
                        .bg(rgb(PANEL))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.))
                                .child(if browser.is_some() {
                                    "Listing out of date. Reload to enable edits."
                                } else {
                                    "Reload or go to an available folder."
                                }),
                        )
                        .child(
                            button("recover-parent", "Find parent")
                                .text_color(rgb(INDIGO))
                                .on_click(Self::press(Id::Recover, cx)),
                        ),
                )
            })
            .when_some(self.error.clone(), |d, error| {
                d.child(div().px_4().py_2().text_color(rgb(DANGER)).child(error))
            })
            .when(count == 0, |d| {
                d.child(
                    self.folder_menu(div(), cx)
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(MUTED))
                        .child(if self.loading {
                            "Reading folder…"
                        } else if browser.is_none() {
                            "Folder unavailable"
                        } else if hidden {
                            "Empty folder"
                        } else {
                            "No visible items"
                        }),
                )
            })
            .when(count > 0, |d| {
                d.child(
                    self.folder_menu(div(), cx)
                        .px_2()
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_hidden()
                        .child(
                            uniform_list(
                                "files",
                                count,
                                cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                                    #[cfg(feature = "benchmark")]
                                    if !range.is_empty() {
                                        benchmark::row();
                                    }
                                    let focused = this.focus.is_focused(window);
                                    let entries = this.browser.current().unwrap().entries();
                                    range
                                        .map(|i| this.row(i, &entries[i], focused, cx))
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(self.scroll.clone())
                            .size_full(),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_between()
                    .items_center()
                    .bg(rgb(PANEL))
                    .text_color(rgb(MUTED))
                    .h(px(34.))
                    .px_4()
                    .text_size(px(13.))
                    .child(div().min_w_0().truncate().child(status))
                    .when(browser.is_some(), |d| {
                        d.child(
                            button("git", if compact { "Git" } else { "Git  ⌘G" })
                                .when(self.git.is_some(), |b| {
                                    b.bg(rgb(INDIGO)).text_color(rgb(PAPER))
                                })
                                .on_click(Self::press(Id::Git, cx)),
                        )
                    })
                    .when(self.package_selected(), |d| {
                        d.child(
                            button(
                                "contents",
                                if compact {
                                    "Contents"
                                } else {
                                    "Show contents  ⇧⌘O"
                                },
                            )
                            .on_click(Self::press(Id::Contents, cx)),
                        )
                    })
                    .when(self.can_open(), |d| {
                        d.child(
                            button("open", if compact { "Open" } else { "Open  ⌘O" })
                                .on_click(Self::press(Id::Open, cx)),
                        )
                    })
                    .when(self.can_preview(), |d| {
                        d.child(
                            button("preview", "Preview  Space")
                                .on_click(Self::press(Id::Preview, cx)),
                        )
                    })
                    .when(browser.is_some(), |d| {
                        d.when(!compact && !self.can_open(), |d| {
                            d.child("↩ Open     ⌘↑ Parent")
                        })
                        .child(
                            button("show-commands", if compact { "⌘K" } else { "Commands  ⌘K" })
                                .on_click(Self::press(Id::Commands, cx)),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn button(id: &'static str, text: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .cursor_pointer()
        .rounded_md()
        .px_2()
        .py_1()
        .text_size(px(13.))
        .flex_none()
        .hover(|s| s.bg(rgb(PAPER)).text_color(rgb(INDIGO)))
        .active(|s| s.bg(rgb(INDIGO)).text_color(rgb(PAPER)))
        .child(text)
}

/// Finder starts apps in `/`. Prefer the home folder unless a path was given.
fn start_folder(
    argument: Option<PathBuf>,
    current: Option<PathBuf>,
    home: Option<PathBuf>,
) -> PathBuf {
    argument.unwrap_or_else(|| match current {
        Some(folder) if folder != Path::new("/") => folder,
        _ => home.unwrap_or_else(|| PathBuf::from("/")),
    })
}

fn main() {
    #[cfg(feature = "benchmark")]
    benchmark::start();
    let initial = start_folder(
        std::env::args_os().nth(1).map(PathBuf::from),
        std::env::current_dir().ok(),
        std::env::home_dir(),
    );
    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| cx.quit()).detach();
        menu::install(cx);
        let bounds = Bounds::centered(None, size(px(860.), px(570.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Ferrum");
                cx.new(|cx| workspace::Workspace::new(initial, window, cx))
            },
        )
        .expect("Cannot open Ferrum window");
        #[cfg(feature = "benchmark")]
        benchmark::watch(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starts_at_home_only_when_launched_without_a_folder() {
        let path = |p: &str| Some(PathBuf::from(p));
        let start = |argument, current| start_folder(argument, current, path("/Users/me"));
        assert_eq!(start(None, path("/")), Path::new("/Users/me"));
        assert_eq!(start(None, None), Path::new("/Users/me"));
        assert_eq!(start(None, path("/tmp")), Path::new("/tmp"));
        assert_eq!(start(path("/"), path("/")), Path::new("/"));
        assert_eq!(start(path("."), path("/")), Path::new("."));
        assert_eq!(start_folder(None, path("/"), None), Path::new("/"));
    }
    #[test]
    fn restores_native_child_on_ascent_and_preserves_selection_on_refresh() {
        let old = Path::new("/root/ папка /inner");
        assert_eq!(
            selection_name(old, Path::new("/root"), None),
            Some(OsStr::new(" папка "))
        );
        assert_eq!(
            selection_name(old, old, Some(OsStr::new("x"))),
            Some(OsStr::new("x"))
        );
        assert_eq!(
            selection_name(old, &old.join("child"), Some(OsStr::new("x"))),
            None
        );
    }
}
