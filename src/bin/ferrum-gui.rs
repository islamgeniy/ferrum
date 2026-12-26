use ferrum::{
    order::{self, Column, Order},
    BackgroundBrowser, Browser, Entry,
};
use gpui::{
    div, prelude::*, px, rgb, size, uniform_list, App, Application, Bounds, ClickEvent, Context,
    EntityId, EventEmitter, FocusHandle, FontWeight, Global, KeyDownEvent, KeyUpEvent, MouseButton,
    MouseDownEvent, Pixels, ScrollStrategy, UniformListScrollHandle, Window, WindowBounds,
    WindowOptions,
};
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
};

#[cfg(feature = "benchmark")]
#[path = "../benchmark.rs"]
mod benchmark;

#[path = "../arrange.rs"]
mod arrange;
#[path = "../bar.rs"]
mod bar;
use bar::Notice;
#[path = "../clipboard.rs"]
mod clipboard;
#[path = "../columns.rs"]
mod columns;
use columns::{Beside, Clock, Columns};
#[path = "../commands.rs"]
mod commands;
use commands::{Id, Scope};
#[path = "../disk.rs"]
mod disk;
#[path = "../documents.rs"]
mod documents;
#[path = "../drag_drop.rs"]
mod drag_drop;
#[path = "../everywhere.rs"]
mod everywhere;
#[path = "../field.rs"]
mod field;
#[path = "../file_actions.rs"]
mod file_actions;
use file_actions::Edit;
#[path = "../follow.rs"]
mod follow;
#[path = "../git_status.rs"]
mod git_status;
#[path = "../go.rs"]
mod go;
#[path = "../history.rs"]
mod history;
#[path = "../icons.rs"]
mod icons;
use icons::{icon, Icon};
#[path = "../item_menu.rs"]
mod item_menu;
#[path = "../menu.rs"]
mod menu;
#[path = "../naming.rs"]
mod naming;
#[path = "../narrow.rs"]
mod narrow;
#[path = "../native.rs"]
mod native;
#[path = "../open_app.rs"]
mod open_app;
#[path = "../overlay.rs"]
mod overlay;
#[path = "../palette.rs"]
mod palette;
#[path = "../places.rs"]
mod places;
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
#[path = "../settings.rs"]
mod settings;
#[path = "../several.rs"]
mod several;
#[path = "../sheets.rs"]
mod sheets;
#[path = "../sidebar.rs"]
mod sidebar;
#[path = "../state.rs"]
mod state;
#[path = "../theme.rs"]
mod theme;
use theme::look;
#[path = "../toolbar.rs"]
mod toolbar;
use toolbar::button;
#[path = "../transfer.rs"]
mod transfer;
#[path = "../trash_dialog.rs"]
mod trash_dialog;
#[path = "../volumes.rs"]
mod volumes;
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
    /// Where the menu that turns columns on and off is open.
    column_menu: Option<gpui::Point<Pixels>>,
    preview: Option<preview::Glance>,
    /// The edge of the preview, while somebody drags it.
    preview_drag: Option<preview::Drag>,
    /// How large the preview was when it was drawn last.
    preview_size: std::rc::Rc<std::cell::Cell<gpui::Size<Pixels>>>,
    settings: bool,
    /// It was below the list when that was drawn last.
    below: bool,
    search: Option<search_view::Search>,
    go: Option<go::Go>,
    confirm: Option<transfer::Confirm>,
    /// The folder in the other pane, if both are on screen.
    beside: Option<PathBuf>,
    /// The other pane shows what is selected here.
    following: bool,
    /// The window is too narrow for two lists.
    cramped: bool,
    /// Why nothing can be copied there now.
    beside_waits: Option<&'static str>,
    /// A folder that somebody asked for by name.
    going: Option<PathBuf>,
    history: History,
    split: bool,
    /// The sidebar has the keys.
    aside: bool,
    /// How wide the pane is.
    width: Pixels,
    /// Tabs in this pane.
    tabs: usize,
    browser: BackgroundBrowser,
    initial: PathBuf,
    wake: async_channel::Sender<()>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// An entry of the listing, where the cursor is. Read it with
    /// `selected_entry`, which knows about the filter, and all selected items with
    /// `selection`.
    selected: usize,
    several: several::Several,
    narrow: narrow::Narrow,
    /// A new name that is being typed.
    naming: Option<naming::Naming>,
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
    notice: Option<Notice>,
    error: Option<String>,
}

/// The row that was clicked last, in any tab. Both clicks of a double-click have
/// to land on it, and not the first one on an overlay that covered it.
struct Clicked(Option<(EntityId, u64)>);

impl Global for Clicked {}

/// What a tab asks of the window around it.
enum Ask {
    /// Give this tab the keys.
    Focus,
    /// Go somewhere in the other pane. The focus stays here.
    Beside(go::Visit),
}

impl EventEmitter<Ask> for Explorer {}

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
        cx.on_release(|this, cx| {
            this.close_preview(cx);
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(window);
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.close_item_menu(cx);
            }
        })
        .detach();
        cx.on_blur(&focus, window, |this, window, cx| {
            // Another app in front changes nothing here.
            if window.is_window_active() {
                this.stop_naming(cx);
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
            column_menu: None,
            preview: None,
            preview_drag: None,
            preview_size: Default::default(),
            settings: false,
            below: false,
            search: None,
            go: None,
            confirm: None,
            beside: None,
            beside_waits: None,
            following: false,
            cramped: false,
            going: None,
            history: History::default(),
            split: false,
            aside: false,
            width: px(0.),
            tabs: 1,
            browser,
            initial,
            wake,
            focus,
            scroll: UniformListScrollHandle::new(),
            selected: 0,
            several: several::Several::default(),
            narrow: narrow::Narrow::default(),
            naming: None,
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
        let position = History::capture(self.browser.current(), self.selected, &self.scroll)
            .map(|position| position.filtered(self.has_filter()));
        let row = self.row_of(self.selected);
        let top = self.top_row(cx);
        let known = self.several.known(self.selected, self.browser.current());
        let Some(result) = self.browser.poll() else {
            if self.browser.poll_details() {
                cx.notify();
            }
            return;
        };
        self.browser.poll_details();
        if std::mem::take(&mut self.quiet) && !self.loading {
            return self.settle(position, known, row, top, result, cx);
        }
        self.loading = false;
        self.slow = false;
        self._slow_timer = None;
        // The menu was opened for a row that may have moved.
        self.item_menu = None;
        self.stop_naming(cx);
        let reveal = self.reveal.take();
        let going = self.going.take();
        match result {
            Err(error) => {
                if let Some(folder) = going.filter(|_| error.kind() == io::ErrorKind::NotFound) {
                    state::forget(&folder, cx);
                }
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
                    let name = position.as_ref().and_then(|p| p.selected()?.to_str());
                    state::set_selected(&left, name, cx);
                }
                let current = self.browser.current().unwrap();
                let refresh_git = self.git.is_some() && previous_id == Some(current.directory_id);
                self.git = None;
                self.search = None;
                let same = position.as_ref().is_some_and(|p| p.folder() == folder);
                let landing = history::landing_row(position.as_ref(), reveal.as_deref(), current);
                let from_inside = position
                    .as_ref()
                    .is_some_and(|p| p.selection_on(&folder).is_some());
                let restored = self.history.success(position, current, &self.scroll);
                self.selected = restored.unwrap_or(landing);
                if !same {
                    state::visit(&folder, cx);
                    // Return to the item that was selected here last time.
                    if restored.is_none() && reveal.is_none() && !from_inside {
                        let known = state::selected(&folder, cx).map(OsStr::new);
                        let mut entries = self.browser.current().unwrap().entries().iter();
                        let at = known.and_then(|known| entries.position(|e| e.name == known));
                        self.selected = at.unwrap_or(landing);
                    }
                }
                // Someone who asked for one item wants to see only that.
                let known = (same && reveal.is_none()).then_some(known);
                self.select_known(known.unwrap_or_default(), self.selected);
                self.listing_changed(same, cx);
                if same {
                    self.keep_row(row);
                }
                if restored.is_none() {
                    self.scroll_to_selected(ScrollStrategy::Center);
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
        let entry = self.entry_in(row);
        Some((row, self.browser.current()?.entries().get(entry)?.inode))
    }

    /// If the filter hides what should be selected now, stay at the same row.
    fn keep_row(&mut self, row: Option<usize>) {
        if let (None, Some(last)) = (self.row_of(self.selected), self.row_count().checked_sub(1)) {
            self.selected = self.entry_in(row.unwrap_or(0).min(last));
        }
    }

    /// Read this folder again because a change ended. Nobody asked for it, so
    /// nothing they do may be interrupted.
    fn refresh_quietly(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.again = true;
        } else if self.browser.current().is_none() {
            // It could not be opened before. Its volume may be back.
            self.act(Action::Refresh, cx);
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
        known: several::Known,
        row: Option<usize>,
        top: Option<(usize, u64)>,
        result: io::Result<()>,
        cx: &mut Context<Self>,
    ) {
        // A folder that cannot be read is stale now, and the bar says so.
        if let (Ok(()), Some(current)) = (result, self.browser.current()) {
            let landing = history::landing_row(position.as_ref(), None, current);
            let count = known.count();
            self.select_known(known, landing);
            let menu = self.item_menu.take();
            self.listing_changed(true, cx);
            self.keep_row(row);
            self.keep_naming(cx);
            // The menu is about these items, so it goes with the first of them.
            let same = self.several.count() == count;
            if same && position.is_some_and(|p| p.is_on(self.selected_entry())) {
                self.item_menu = menu;
            }
            // Items above the first visible row may have come or gone.
            if let Some((old, inode)) = top {
                let entries = self.browser.current().map_or(&[][..], Browser::entries);
                let new = entries.iter().position(|e| e.inode == inode);
                if let Some(new) = new.and_then(|entry| self.row_of(entry)) {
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
    fn show(&mut self, item: &Path, cx: &mut Context<Self>) {
        self.close_overlay(cx);
        self.stop_naming(cx);
        let found = self.browser.current().and_then(|folder| {
            let entries = folder.entries().iter();
            let mut names = entries.map(|e| Some(e.name.as_os_str()));
            names.position(|name| name == item.file_name())
        });
        if let Some(entry) = found {
            self.several.clear();
            self.selected = entry;
            self.clear_letters(cx);
            if self.row_of(entry).is_none() {
                self.close_filter(cx);
            }
            self.scroll_to_selected(ScrollStrategy::Center);
            cx.notify();
        } else {
            self.act(Action::Refresh, cx);
            self.reveal = Some(item.to_owned());
        }
    }

    /// Open a folder, or the folder of an item, in this tab. `named` is for places
    /// that people asked for, and not for a result that Ferrum shows them.
    fn visit(&mut self, visit: go::Visit, named: bool, cx: &mut Context<Self>) {
        let (folder, item) = match visit {
            go::Visit::Open(folder) => (folder, None),
            go::Visit::Show(item) => match item.parent().map(Path::to_owned) {
                Some(folder) => (folder, Some(item)),
                None => return,
            },
        };
        self.close_overlay(cx);
        self.history.cancel_pending();
        let opened = if self.browser.current().is_some() {
            self.browser.go(folder.clone())
        } else {
            open(folder.clone(), self.wake.clone()).map(|browser| {
                self.browser = browser;
                self.initial = folder.clone();
            })
        };
        match opened {
            Ok(()) => {
                if named {
                    state::used(&folder, cx);
                    self.going = Some(folder);
                }
                self.reveal = item;
                self.error = None;
                self.notice = None;
                self.quiet = false;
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
        self.selected_entry().is_some_and(|e| e.package)
    }

    fn mutations_disabled(&self) -> bool {
        self.busy || self.loading || self.browser.stale()
    }

    fn navigate(&mut self, action: Action) -> io::Result<()> {
        if self.browser.current().is_none() {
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
        }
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
                if !self.selected_entry().is_some_and(|e| e.kind.is_dir()) {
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
            let (path, order) = (folder.path().to_owned(), folder.order().choose(column));
            state::set_order(&path, order, cx);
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
        let used = self.key(event, window, cx);
        if used {
            window.prevent_default();
        }
        if used || menu::owns(&event.keystroke) {
            cx.stop_propagation();
        }
    }

    /// Handle a key for the list. False leaves it to the input system, which
    /// writes into the filter, or to the menu bar.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.item_menu.is_some() {
            self.item_menu_key(event, window, cx);
            return true;
        }
        if self.busy {
            // Nothing may reach the filter while a question is open.
            return !event.keystroke.modifiers.platform;
        }
        if self.naming.is_some() {
            return self.naming_key(event, cx);
        }
        let key = &event.keystroke;
        let held = menu::held(event);
        let command = commands::for_key(key);
        if key.modifiers.platform
            && (key.modifiers.control || key.modifiers.alt)
            && command.is_none()
        {
            return false; // Leave system shortcuts such as ⌃⌘F to the menu bar.
        }
        if self.composing(cx) {
            return false;
        }
        let plain = !key.modifiers.modified();
        if plain && key.key == "space" {
            if let Some(used) = self.type_space(cx) {
                return used;
            }
        }
        if let Some(command) = command {
            // A held key must not enter a folder and then open what is inside.
            if !held || command.id.repeats() {
                self.clear_letters(cx);
                self.run(command.id, window, cx);
            }
            return true;
        }
        if key.modifiers.platform {
            match key.key.as_str() {
                "a" if !key.modifiers.shift => self.select_all(cx),
                "c" if !key.modifiers.shift && !held => self.copy_files(cx),
                "v" if !key.modifiers.shift && !held => self.paste(cx),
                "c" | "v" => {}
                "x" if !key.modifiers.shift => {
                    let text = "Files are not cut. ⇧⌘M moves them.";
                    self.notice = Some(Notice::note(text));
                    cx.notify();
                }
                _ => return false,
            }
            return true;
        }
        let shift = key.modifiers.shift;
        match key.key.as_str() {
            "enter" if key.modifiers.control => self.item_menu_from_keyboard(cx),
            "enter" | "right" if held => {}
            "enter" if self.file_selected() => self.run(Id::Preview, window, cx),
            // It says why it does not open several.
            "enter" | "right" if self.has_several() => self.run(Id::Open, window, cx),
            "enter" | "right" => {
                self.clear_letters(cx);
                self.act(Action::Enter, cx);
            }
            "backspace" => {
                // Holding it must not clear a word and then leave the folder.
                if !self.erase(key, cx) && !held {
                    self.run(Id::Up, window, cx);
                }
            }
            "left" => self.run(Id::Up, window, cx),
            "up" => self.move_by(-1, shift, cx),
            "down" => self.move_by(1, shift, cx),
            "pageup" => self.move_by(-self.page(cx), shift, cx),
            "pagedown" => self.move_by(self.page(cx), shift, cx),
            "home" => self.move_by(isize::MIN, shift, cx),
            "end" => self.move_by(isize::MAX, shift, cx),
            "escape" => self.dismiss(cx),
            "delete" => {
                self.filter_key(key, cx);
            }
            _ => {
                let typed = !key.modifiers.control && !key.modifiers.function;
                let text = key.key_char.as_ref().filter(|_| typed);
                return text.is_some_and(|text| self.type_letter(text, cx));
            }
        }
        true
    }

    /// Escape takes back one thing at a time: letters, the filter, a selection of
    /// several items, the preview, a message.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.clear_letters(cx) || self.close_filter(cx) {
            return;
        }
        if self.several.clear() || self.close_preview(cx) {
            return cx.notify();
        }
        if self.error.take().is_some() | self.notice.take().is_some() {
            return cx.notify();
        }
        self.work.update(cx, |work, cx| work.dismiss(cx));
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
        let look = look(cx);
        let selected = self.is_selected(index);
        let (active, idle) = (selected && focused, selected && !focused);
        // Selected rows that touch look like one block. A line inside one of them
        // shows where the keys move from.
        let several = self.has_several();
        let row = self.row_of(index).filter(|_| several && selected);
        let touches = |row: usize| self.several.has(self.entry_in(row));
        let above = row.and_then(|row| row.checked_sub(1)).is_some_and(touches);
        let below = row.is_some_and(|row| touches(row + 1));
        let cursor = self.selected == index;
        let marked = several && cursor && focused;
        let width = self.list_width(cx);
        let name = self.name_field(entry, active, look, cx).unwrap_or_else(|| {
            columns::name_cell(entry, width, beside.columns, active, look, window)
        });
        let git = self
            .git
            .as_ref()
            .and_then(|git| git.label(&entry.name, &look));
        let inode = entry.inode;
        let folder = commands::Kind::of(entry) == commands::Kind::Folder;
        let color2 = if active { look.sel_text2 } else { look.text2 };
        div()
            .id(("entry", index))
            .map(|d| self.draggable(d, index, entry, cx))
            .w_full()
            .h(px(look.row()))
            .px(px(7.))
            .flex()
            .items_center()
            .when(!above, |d| d.rounded_t(px(5.)))
            .when(!below, |d| d.rounded_b(px(5.)))
            .border_1()
            .border_color(rgb(match (selected, focused) {
                (true, true) => look.sel,
                (true, false) if cursor => look.off_border,
                (true, false) => look.off,
                (false, _) => look.list,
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
                let keys = event.modifiers();
                this.click_row(index, keys, cx);
                this.notice = None;
                // A click that selects several is no part of a double-click.
                let plain = !keys.shift && !keys.platform;
                let row = plain.then(|| (cx.entity_id(), inode));
                let again = cx
                    .try_global()
                    .is_some_and(|last: &Clicked| plain && last.0 == row);
                cx.set_global(Clicked(row));
                if event.click_count() == 2 && again {
                    let beside = keys.alt && folder;
                    this.run(if beside { Id::OpenBeside } else { Id::Open }, window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if !this.busy {
                        this.point_at(index, cx);
                        this.open_item_menu(event.position, item_menu::ITEM, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .when(marked, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(look.sel_text2)),
                )
            })
            .child(name)
            .children(beside.cells(entry, git, color2, active, look))
    }

    /// What a preview beside the list leaves of the width of the pane.
    fn list_width(&self, cx: &App) -> Pixels {
        let preview = self.preview.as_ref();
        let beside = preview
            .and_then(|_| arrange::preview(self.width, look(cx), state::get(cx).preview_width));
        self.width - beside.unwrap_or_default()
    }

    /// The command of the overlay that is open.
    fn covered(&self) -> Option<Id> {
        if self.palette.is_some() {
            Some(Id::Commands)
        } else if let Some(confirm) = &self.confirm {
            Some(confirm.transfer.command())
        } else if let Some(transfer) = self.choosing() {
            Some(transfer.command())
        } else if self.go.is_some() {
            Some(Id::GoTo)
        } else {
            self.search.as_ref().map(|_| Id::Search)
        }
    }

    /// Run a command from the toolbar or the bar, which stay on screen while a
    /// view covers the list. The button of that view closes it.
    fn click(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let covered = self.covered();
        self.close_overlay(cx);
        if covered != Some(id) {
            self.run(id, window, cx);
        }
    }

    /// Everything the bar may say about this tab.
    fn facts(&self, cx: &App) -> bar::Facts {
        let folder = self.browser.current();
        let mut flags = Vec::new();
        if folder.is_some_and(Browser::hidden) {
            flags.push("Hidden files shown".to_owned());
        }
        flags.extend(self.git.as_ref().map(git_status::Snapshot::summary));
        let narrow = self.list_width(cx) < look(cx).wide(440.);
        bar::Facts {
            closing: false,
            error: self.error.clone(),
            failure: self.work.read(cx).failure().cloned(),
            sidebar: self.aside.then(|| {
                let back = self.selected_entry().map(|entry| display(&entry.name));
                let back = back.unwrap_or_else(|| "the list".into());
                let beside = if self.split {
                    "Open in the other pane"
                } else {
                    "Open in a second pane"
                };
                format!("↩ Open  ·  ⌥↩ {beside}  ·  Esc Back to {back}")
            }),
            cover: match &self.search {
                Some(search) => search.status(),
                None => self
                    .naming
                    .as_ref()
                    .map(|_| "↩ Rename  ·  Esc Keep the old name".into()),
            },
            loading: self.slow || (self.loading && folder.is_none()),
            listed: folder.is_some(),
            stale: self.browser.stale(),
            notice: self.notice.clone(),
            count: folder.map_or(0, |b| b.entries().len()),
            shown: self.filter_text(cx).map(|_| self.row_count()),
            flags,
            several: self
                .has_several()
                .then(|| several::summary(self.selection())),
            item: self
                .selected_entry()
                .filter(|_| narrow && !self.has_filter() && !self.has_several())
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
        self.scroll_to_selected(ScrollStrategy::Center);
        cx.notify();
    }
}

impl Render for Explorer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_preview(cx);
        let below = self.preview.is_some() && self.list_width(cx) == self.width;
        if below && !std::mem::replace(&mut self.below, below) {
            // The list has just become shorter.
            self.scroll_to_selected(ScrollStrategy::Center);
        }
        self.below = below;
        let count = self.row_count();
        let filter = self.filter_text(cx);
        let titled = count > 0 || self.has_filter();
        let narrow = self.narrow_title(cx);
        #[cfg(feature = "benchmark")]
        if count > 0 && benchmark::frame(_window, &self.scroll, count) {
            self.act(Action::Refresh, cx);
        }
        let look = look(cx);
        let state = self.state(cx);
        let browser = self.browser.current();
        let hidden = browser.is_some_and(Browser::hidden);
        let room = self.list_width(cx) / look.wide(1.);
        let sorted = browser.map_or(Column::Name, |b| b.order().column);
        let columns = Columns::fit(room, self.git.is_some(), sorted, state::get(cx).columns);
        let marks = browser.map(|b| self.work.read(cx).marks(b.path()));
        let beside = Beside {
            columns,
            clock: Clock::now(),
            marks: marks.unwrap_or_default(),
        };
        let list = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .when(titled, |d| {
                d.child(self.headers(columns, narrow, &state, cx))
            })
            .when(count == 0 && !self.loading, |d| {
                d.child(if let Some(text) = filter {
                    let title = format!("No name contains “{text}”");
                    let note = "Press Esc to clear the filter.";
                    self.folder_menu(toolbar::empty(title, note, look), cx)
                } else if browser.is_none() {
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
                d.child(
                    self.folder_menu(palette::rows(), cx).child(
                        uniform_list(
                            "files",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                                #[cfg(feature = "benchmark")]
                                if !range.is_empty() {
                                    benchmark::row();
                                }
                                let focused = this.focus.is_focused(window) && !this.has_overlay();
                                let entries = this.browser.current().unwrap().entries();
                                range
                                    .filter_map(|row| {
                                        let entry = this.entry_in(row);
                                        let item = entries.get(entry)?;
                                        Some(this.row(entry, item, focused, &beside, window, cx))
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(self.scroll.clone())
                        .flex_1()
                        .min_h_0(),
                    ),
                )
            });
        let beside = arrange::preview(self.width, look, state::get(cx).preview_width);
        let preview = self.preview.as_ref();
        let edge = preview
            .is_some()
            .then(|| self.preview_edge(beside.is_some(), cx));
        let preview = preview.map(|preview| self.preview_view(preview, beside, cx));
        div()
            .relative()
            .size_full()
            .flex()
            .when(self.preview_drag.is_some(), |d| {
                d.on_mouse_move(cx.listener(Self::drag_preview))
                    .capture_any_mouse_up(cx.listener(|this, _, _, cx| {
                        this.preview_drag = None;
                        cx.notify();
                    }))
            })
            .when(beside.is_none(), |d| d.flex_col())
            .id(("explorer", cx.entity_id()))
            .map(|d| self.pane_drop(d, cx))
            // An overlay has the keys while it is open.
            .when(!self.has_overlay(), |d| {
                d.track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key_down))
            })
            .map(|d| {
                let scopes = [Scope::Item, Scope::Folder];
                commands::handle(d, &scopes, &state, cx, Self::run)
            })
            .map(|d| self.list_edits(d, cx))
            .when_some(self.item_menu.as_ref(), |d, menu| {
                d.child(self.item_menu_view(menu, &state, cx))
            })
            .bg(rgb(look.list))
            .text_color(rgb(look.text))
            .text_size(look.names())
            .child(list)
            .children(preview)
            .children(edge)
    }
}

/// The folder that somebody chose on the command line, or None to go on where
/// they left off. Finder starts apps in `/`.
fn start_folder(argument: Option<PathBuf>, current: Option<PathBuf>) -> Option<PathBuf> {
    argument.or(current.filter(|folder| folder != Path::new("/")))
}

fn main() {
    #[cfg(feature = "benchmark")]
    benchmark::start();
    let chosen = start_folder(
        std::env::args_os()
            .nth(1)
            .map(|path| std::path::absolute(&path).unwrap_or(path.into())),
        std::env::current_dir().ok(),
    );
    let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
    Application::new()
        .with_assets(icons::Icons)
        .run(move |cx: &mut App| {
            cx.on_window_closed(|cx| cx.quit()).detach();
            menu::install(cx);
            let file = home.as_deref().map(state::file);
            // A benchmark opens folders that are gone a moment later.
            let file = file.filter(|_| !cfg!(feature = "benchmark"));
            let problem = state::start(file, home.as_deref(), cx);
            volumes::watch(cx);
            theme::set_step(state::get(cx).text, cx);
            let (width, height) = {
                let saved = state::get(cx);
                saved.opens.or(saved.window).unwrap_or((860., 570.))
            };
            let screen = cx.primary_display().map(|display| display.bounds().size);
            let fit = |saved: f32, least: f32, most: Option<Pixels>| {
                let most = most.map_or(f32::MAX, f32::from);
                px(saved.min(most).max(least))
            };
            let window = size(
                fit(width, 480., screen.map(|screen| screen.width)),
                fit(height, 320., screen.map(|screen| screen.height)),
            );
            let layout = match chosen {
                Some(folder) => state::Layout::one(folder),
                None => state::get(cx).layout.clone(),
            };
            let layout = layout.or_home(home.as_deref());
            let bounds = Bounds::centered(None, window, cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(480.), px(320.))),
                    ..Default::default()
                },
                move |window, cx| {
                    theme::set_appearance(window.appearance(), cx);
                    cx.new(|cx| workspace::Workspace::new(layout, problem, window, cx))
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
    fn goes_on_where_people_left_off_unless_a_folder_was_chosen() {
        let path = |p: &str| Some(PathBuf::from(p));
        assert_eq!(start_folder(None, path("/")), None);
        assert_eq!(start_folder(None, None), None);
        assert_eq!(start_folder(None, path("/tmp")), path("/tmp"));
        assert_eq!(start_folder(path("/"), path("/")), path("/"));
        assert_eq!(start_folder(path("."), path("/")), path("."));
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
