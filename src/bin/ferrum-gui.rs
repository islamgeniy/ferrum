use ferrum::{
    order::{self, Column, Order},
    BackgroundBrowser, Browser, Entry,
};
use gpui::{
    div, prelude::*, px, rgb, size, uniform_list, App, Application, Bounds, ClickEvent, Context,
    FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, ScrollStrategy,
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

#[path = "../bar.rs"]
mod bar;
#[path = "../columns.rs"]
mod columns;
use columns::{Beside, Clock, Columns};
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
#[path = "../icons.rs"]
mod icons;
use icons::{icon, Icon};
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
#[path = "../theme.rs"]
mod theme;
use theme::look;
#[path = "../toolbar.rs"]
mod toolbar;
use toolbar::button;
#[path = "../trash_dialog.rs"]
mod trash_dialog;
#[path = "../work.rs"]
mod work;
#[path = "../workspace.rs"]
mod workspace;
use history::{Direction, History};

/// How long a folder may load before the window mentions it.
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(150);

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
    /// The folder is being read again after a change, without anybody asking.
    quiet: bool,
    /// A change ended while another folder was loading. Read this one again.
    again: bool,
    /// Set once a folder takes long enough to load that it is worth saying so.
    slow: bool,
    _slow_timer: Option<gpui::Task<()>>,
    /// A question about this tab is open.
    busy: bool,
    work: work::Shared,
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
    fn new(
        initial: PathBuf,
        work: work::Shared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&work, |_, _, cx| cx.notify()).detach();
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
            quiet: false,
            again: false,
            slow: false,
            _slow_timer: None,
            busy: false,
            work,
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
        let top = self.top_row(cx);
        let Some(result) = self.browser.poll() else {
            if self.browser.poll_details() {
                cx.notify();
            }
            return;
        };
        self.browser.poll_details();
        if std::mem::take(&mut self.quiet) && !self.loading {
            return self.settle(position, top, result, cx);
        }
        self.loading = false;
        self.slow = false;
        self._slow_timer = None;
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
                let folder = current.path().to_owned();
                let left = position.as_ref().map(history::Position::folder);
                if let Some(left) = left.filter(|left| *left != folder) {
                    let left = left.to_owned();
                    self.work.update(cx, |work, cx| work.clear_marks(&left, cx));
                }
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
                self.show_hidden_result(reveal, cx);
            }
        }
        if std::mem::take(&mut self.again) && !self.loading {
            self.refresh_quietly(cx);
        }
        cx.notify();
    }

    /// The row at the top of the list, and its item.
    fn top_row(&self, cx: &App) -> Option<(usize, u64)> {
        let offset = self.scroll.0.borrow().base_handle.offset().y;
        let row = (-offset / px(look(cx).row())).floor().max(0.) as usize;
        let entry = self.browser.current()?.entries().get(row)?;
        Some((row, entry.inode))
    }

    /// Read this folder again because a change ended. Nobody asked for it, so
    /// nothing they do may be interrupted.
    fn refresh_quietly(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.again = true;
        } else if self.browser.request("r").is_ok() {
            self.quiet = true;
            cx.notify();
        }
    }

    /// Put a quiet reading in place. The selected item, the rows on screen and an
    /// open search or preview stay as they are.
    fn settle(
        &mut self,
        position: Option<history::Position>,
        top: Option<(usize, u64)>,
        result: io::Result<()>,
        cx: &mut Context<Self>,
    ) {
        // A folder that cannot be read is stale now, and the bar says so.
        if let (Ok(()), Some(current)) = (result, self.browser.current()) {
            let entries = current.entries();
            let row = history::landing_row(position.as_ref(), None, current);
            let same = position.is_some_and(|p| p.is_on(entries.get(row)));
            self.selected = row;
            if !same {
                self.item_menu = None;
            }
            // Items above the first visible row may have come or gone.
            if let Some((old, inode)) = top {
                if let Some(new) = entries.iter().position(|e| e.inode == inode) {
                    let list = self.scroll.0.borrow().base_handle.clone();
                    let moved = px(look(cx).row()) * (new as f32 - old as f32);
                    let offset = list.offset();
                    list.set_offset(gpui::point(offset.x, offset.y - moved));
                }
            }
            if self.git.is_some() {
                self.refresh_git(cx);
            }
        }
        cx.notify();
    }

    /// A result whose name starts with a dot needs hidden files to be shown.
    fn show_hidden_result(&mut self, reveal: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some((path, folder)) = reveal.zip(self.browser.current()) else {
            return;
        };
        let name = path.file_name().unwrap_or_default();
        let missing = !folder.hidden()
            && name.as_encoded_bytes().starts_with(b".")
            && path.parent() == Some(folder.path())
            && std::fs::symlink_metadata(&path).is_ok();
        if missing {
            self.act(Action::Hidden, cx);
            self.reveal = Some(path);
        }
    }

    /// Select an item in the folder on screen.
    fn show(&mut self, item: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.uncover(window, cx);
        let found = self.browser.current().and_then(|folder| {
            let entries = folder.entries().iter();
            let mut names = entries.map(|e| Some(e.name.as_os_str()));
            names.position(|name| name == item.file_name())
        });
        if let Some(row) = found {
            self.selected = row;
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
            cx.notify();
        } else {
            self.act(Action::Refresh, cx);
            self.reveal = Some(item.to_owned());
        }
    }

    /// Open the folder of an item and select it there.
    fn visit(&mut self, item: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = item.parent().map(Path::to_owned) else {
            return;
        };
        self.uncover(window, cx);
        self.history.cancel_pending();
        let hidden = self.browser.current().is_some_and(Browser::hidden);
        let opened = if self.browser.current().is_some() {
            self.browser.revisit(folder, hidden)
        } else {
            open(folder.clone(), self.wake.clone()).map(|browser| {
                self.browser = browser;
                self.initial = folder;
            })
        };
        match opened {
            Ok(()) => {
                self.reveal = Some(item.to_owned());
                self.error = None;
                self.notice = None;
                self.start_loading(cx);
            }
            Err(error) => self.error = Some(recovery::describe("Could not open folder", &error)),
        }
        cx.notify();
    }

    /// The selection moved, so old messages and marks have done their work.
    fn moved(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        if let Some(folder) = self.browser.current() {
            let folder = folder.path().to_owned();
            self.work
                .update(cx, |work, cx| work.clear_marks(&folder, cx));
        }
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

    /// Most folders open at once. Only a slow one changes the toolbar and bar.
    fn start_loading(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        if self.slow || self._slow_timer.is_some() {
            return;
        }
        self._slow_timer = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = view.update(cx, |this, cx| {
                this.slow = this.loading;
                cx.notify();
            });
        }));
    }

    /// Sort this folder, now and whenever it is opened again.
    fn sort(&mut self, column: Column, cx: &mut Context<Self>) {
        if let Some(folder) = self.browser.current() {
            order::set(folder.path(), folder.order().choose(column));
            self.act(Action::Refresh, cx);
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
                self.start_loading(cx);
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
                self.moved(cx);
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
        beside: &Beside,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const GAP: Pixels = px(7.);
        const AFTER_NAME: Pixels = px(12.);
        let look = look(cx);
        // Everything beside the name: margins, padding, borders and columns.
        let taken = px(6. * 2. + 8. * 2. + look.icon()) + GAP + AFTER_NAME + px(1.);
        let name = toolbar::fit(
            &display(&entry.name),
            self.list_width(window) - taken - look.wide(beside.columns.width()),
            look.names(),
            FontWeight::NORMAL,
            window,
        );
        let selected = self.selected == index;
        let (active, idle) = (selected && focused, selected && !focused);
        let shape = icons::for_entry(commands::Kind::of(entry), &entry.name);
        let color = if active {
            look.sel_text
        } else if shape == Icon::Folder {
            look.folder
        } else {
            look.text2
        };
        let git = self
            .git
            .as_ref()
            .and_then(|git| git.label(&entry.name, &look));
        let color2 = if active { look.sel_text2 } else { look.text2 };
        div()
            .id(("entry", index))
            .map(|d| self.draggable(d, entry, cx))
            .w_full()
            .h(px(look.row()))
            .px(px(7.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(match selected {
                true if focused => look.sel,
                true => look.off_border,
                false => look.list,
            }))
            .text_color(rgb(look.text))
            .when(active, |d| {
                d.bg(rgb(look.sel)).text_color(rgb(look.sel_text))
            })
            .when(idle, |d| d.bg(rgb(look.off)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if this.busy {
                    return;
                }
                if this.selected != index {
                    this.moved(cx);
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
                        if this.selected != index {
                            this.moved(cx);
                        }
                        this.selected = index;
                        this.open_item_menu(event.position, item_menu::ITEM, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(GAP)
                    .pr(AFTER_NAME)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(icon(shape, look.icon(), color))
                    .child(name),
            )
            .children(beside.cells(entry, git, color2, active, look))
    }

    /// The width of this pane's list.
    fn list_width(&self, window: &Window) -> Pixels {
        window.viewport_size().width / if self.split { 2. } else { 1. }
    }

    /// Search, a preview or ⌘K covers the list.
    fn covered(&self) -> Option<Id> {
        if self.palette.is_some() {
            Some(Id::Commands)
        } else if self.preview.is_some() {
            Some(Id::Preview)
        } else {
            self.search.as_ref().map(|_| Id::Search)
        }
    }

    fn uncover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.search = None;
        self.close_preview(window, cx);
    }

    /// Run a command from the toolbar or the bar, which stay on screen while a
    /// view covers the list. The button of that view closes it.
    fn click(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let covered = self.covered();
        self.uncover(window, cx);
        if covered != Some(id) {
            self.run(id, window, cx);
        }
    }

    /// Everything the bar may say about this tab.
    fn facts(&self, window: &Window, cx: &App) -> bar::Facts {
        let folder = self.browser.current();
        let mut flags = Vec::new();
        if folder.is_some_and(Browser::hidden) {
            flags.push("Hidden files shown".to_owned());
        }
        flags.extend(self.git.as_ref().map(git_status::Snapshot::summary));
        let narrow = self.list_width(window) < look(cx).wide(440.);
        bar::Facts {
            closing: false,
            error: self.error.clone(),
            failure: self.work.read(cx).failure().cloned(),
            cover: match (&self.palette, &self.preview, &self.search) {
                (Some(palette), ..) => Some(palette.words(&self.state(cx))),
                (_, Some(preview), _) => Some(preview.info()),
                (.., Some(search)) => Some(search.status(self.loading)),
                _ => None,
            },
            loading: self.slow || (self.loading && folder.is_none()),
            listed: folder.is_some(),
            stale: self.browser.stale(),
            notice: self.notice.clone(),
            count: folder.map_or(0, |b| b.entries().len()),
            flags,
            item: folder
                .filter(|_| narrow)
                .and_then(|b| b.entries().get(self.selected))
                .map(|e| {
                    let size = e.size.map(columns::bytes);
                    let date = e.modified.map(|time| Clock::now().say(time, false));
                    let facts: Vec<_> = size.into_iter().chain(date).collect();
                    (display(&e.name), facts.join("  ·  "))
                }),
        }
    }

    /// Rows changed height. Keep the same rows on screen, here and in history.
    fn rescale(&mut self, ratio: f32, cx: &mut Context<Self>) {
        self.history.rescale(ratio);
        let list = self.scroll.0.borrow().base_handle.clone();
        let offset = list.offset();
        list.set_offset(gpui::point(offset.x, offset.y * ratio));
        self.item_menu = None;
        // The next file action must not aim at a row that is out of view.
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Center);
        cx.notify();
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(palette) = &self.palette {
            return palette.render(self, cx).into_any_element();
        }
        if let Some(preview) = &self.preview {
            return preview.render(self, window, cx).into_any_element();
        }
        if let Some(search) = &self.search {
            return self.search_view(search, window, cx).into_any_element();
        }
        let count = self.browser.current().map_or(0, |b| b.entries().len());
        #[cfg(feature = "benchmark")]
        if count > 0 && benchmark::frame(window, &self.scroll, count) {
            self.act(Action::Refresh, cx);
        }
        let look = look(cx);
        let state = self.state(cx);
        let browser = self.browser.current();
        let hidden = browser.is_some_and(Browser::hidden);
        let room = self.list_width(window) / look.wide(1.);
        let sorted = browser.map_or(Column::Name, |b| b.order().column);
        let columns = Columns::fit(room, self.git.is_some(), sorted);
        let marks = browser.map(|b| self.work.read(cx).marks(b.path()));
        let beside = Beside {
            columns,
            clock: Clock::now(),
            marks: marks.unwrap_or_default(),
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
            .bg(rgb(look.list))
            .text_color(rgb(look.text))
            .text_size(look.names())
            .when(count == 0 && !self.loading, |d| {
                d.child(if browser.is_none() {
                    toolbar::empty("Folder unavailable", "", look).child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                button("reload", "Reload", look)
                                    .on_click(Self::press(Id::Reload, cx)),
                            )
                            .child(
                                button("recover", "Find parent", look)
                                    .on_click(Self::press(Id::Recover, cx)),
                            ),
                    )
                } else if hidden {
                    self.folder_menu(toolbar::empty("Empty folder", "", look), cx)
                } else {
                    let note = "Press ⌘. to show hidden files.";
                    self.folder_menu(toolbar::empty("No visible items", note, look), cx)
                })
            })
            .when(count > 0, |d| {
                d.child(self.headers(columns, &state, cx)).child(
                    self.folder_menu(palette::rows(), cx).child(
                        uniform_list(
                            "files",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                                #[cfg(feature = "benchmark")]
                                if !range.is_empty() {
                                    benchmark::row();
                                }
                                let focused = this.focus.is_focused(window);
                                let entries = this.browser.current().unwrap().entries();
                                range
                                    .map(|i| this.row(i, &entries[i], focused, &beside, window, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(self.scroll.clone())
                        .size_full(),
                    ),
                )
            })
            .into_any_element()
    }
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
    // New downloads are what people look for there. The path is not opened, so
    // macOS does not ask for access yet.
    if let Some(home) = std::env::home_dir().and_then(|home| home.canonicalize().ok()) {
        order::set(&home.join("Downloads"), Order::new(Column::Modified));
    }
    Application::new()
        .with_assets(icons::Icons)
        .run(move |cx: &mut App| {
            cx.on_window_closed(|cx| cx.quit()).detach();
            menu::install(cx);
            let bounds = Bounds::centered(None, size(px(860.), px(570.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(480.), px(320.))),
                    ..Default::default()
                },
                move |window, cx| {
                    theme::set_appearance(window.appearance(), cx);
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
