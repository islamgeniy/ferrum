//! One table of commands. The menu bar, ⌘K, keys, right-click menus and buttons
//! all read it, so they share titles, shortcuts and checks.
use super::*;
use gpui::{Action as GpuiAction, ClipboardItem, KeyBinding, Keystroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    /// Acts on the selected item.
    Item,
    /// Acts on the folder in this tab.
    Folder,
    /// Acts on tabs and panes. The workspace runs it, from any view.
    Window,
}

pub(super) struct Command {
    pub(super) id: Id,
    pub(super) scope: Scope,
    pub(super) title: &'static str,
    /// The first key is shown. The others are alternatives.
    pub(super) keys: &'static [&'static str],
    /// More words that find this command in ⌘K.
    also: &'static str,
}

macro_rules! commands {
    ($($id:ident $scope:ident $title:literal [$($key:literal),*] $also:literal)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(super) enum Id { $($id),* }

        pub(super) const ALL: &[Command] = &[$(Command {
            id: Id::$id,
            scope: Scope::$scope,
            title: $title,
            keys: &[$($key),*],
            also: $also,
        }),*];

        /// GPUI dims a menu item when nothing handles its action type, so each
        /// command has a type of its own.
        mod actions {
            gpui::actions!(command, [$($id),*]);
        }

        impl Id {
            pub(super) fn action(self) -> Box<dyn GpuiAction> {
                match self { $(Self::$id => Box::new(actions::$id)),* }
            }

            pub(super) fn icon(self) -> Icon {
                match self { $(Self::$id => Icon::$id),* }
            }

            pub(super) fn binding(self, key: &str, context: &str) -> KeyBinding {
                match self { $(Self::$id => KeyBinding::new(key, actions::$id, Some(context))),* }
            }
        }
    };
}

commands! {
    Open        Item   "Open"                     ["cmd-o"]                "default app"
    OpenBeside  Item   "Open in Other Pane"       ["alt-enter"]            "second beside split"
    CopyTo      Item   "Copy to…"                 ["cmd-d"]                "duplicate"
    MoveTo      Item   "Move to…"                 ["cmd-shift-m"]          ""
    Rename      Item   "Rename"                   ["cmd-enter"]            "name"
    Preview     Item   "Preview"                  ["space"]                "view"
    QuickLook   Item   "Quick Look"               ["cmd-y"]                ""
    Contents    Item   "Show Package Contents"    ["cmd-shift-o"]          "app bundle"
    CopyPath    Item   "Copy Path"                ["cmd-alt-c"]            "clipboard location"
    Trash       Item   "Move to Trash…"           ["cmd-backspace"]        "delete remove"
    Filter      Folder "Filter This Folder"       ["cmd-alt-f"]            "hide names narrow"
    Search      Folder "Search This Folder"       ["cmd-f"]                "find subfolders"
    SearchMac   Folder "Search This Mac"          ["cmd-shift-f"]          "find everywhere spotlight kind pdf"
    NewFile     Folder "New File…"                ["cmd-n"]                "create"
    NewFolder   Folder "New Folder…"              ["cmd-shift-n"]          "create directory"
    Pin         Folder "Pin to Sidebar"           ["cmd-ctrl-t"]           "unpin favorite"
    Reload      Folder "Reload Folder"            ["cmd-r"]                "refresh"
    Terminal    Folder "Open Terminal Here"       []                       "shell"
    GoTo        Folder "Go to Folder…"            ["cmd-l", "cmd-shift-g"] "jump path open"
    Back        Folder "Back"                     ["cmd-[", "cmd-left"]    "history previous"
    Forward     Folder "Forward"                  ["cmd-]", "cmd-right"]   "history next"
    Up          Folder "Enclosing Folder"         ["cmd-up"]               "parent go up"
    Recover     Folder "Nearest Available Parent" ["cmd-shift-up"]         "find recover"
    Hidden      Folder "Toggle Hidden Files"      ["cmd-."]                "dotfiles show hide"
    Git         Folder "Toggle Git Status"        ["cmd-g"]                "branch changes"
    SortName     Folder "Sort by Name"            ["cmd-ctrl-1"]           "order"
    SortKind     Folder "Sort by Kind"            ["cmd-ctrl-2"]           "order type"
    SortModified Folder "Sort by Modified"        ["cmd-ctrl-5"]           "order date newest"
    SortCreated  Folder "Sort by Date Created"    ["cmd-ctrl-7"]           "order date made"
    SortAdded    Folder "Sort by Date Added"      ["cmd-ctrl-4"]           "order date arrived"
    SortSize     Folder "Sort by Size"            ["cmd-ctrl-6"]           "order largest"
    Settings    Folder "Settings…"                ["cmd-,"]                "preferences options window size default"
    Larger      Window "Larger Text"              ["cmd-+", "cmd-="]       "zoom in bigger size"
    Smaller     Window "Smaller Text"             ["cmd--"]                "zoom out size"
    NormalSize  Window "Default Text Size"        ["cmd-0"]                "zoom reset"
    Commands    Folder "Commands…"                ["cmd-k", "cmd-shift-p"] ""
    ShowResult  Window "Show Last Result"         ["cmd-j"]                "copied moved created arrived"
    Split       Window "Toggle Split View"        ["cmd-\\"]               "two panes second"
    Follow      Window "Second Pane Follows"      ["cmd-alt-\\"]          "split beside selection"
    SwitchPane  Window "Switch Pane"              ["tab"]                  "other focus"
    Sidebar     Window "Toggle Sidebar"           ["cmd-ctrl-s"]           "places show hide"
    GoSidebar   Window "Go to Sidebar"            ["shift-tab"]            "places focus"
    Forget      Window "Clear Remembered Folders…" []                      "history recent privacy"
    NewTab      Window "New Tab"                  ["cmd-t"]                ""
    CloseTab    Window "Close Tab"                ["cmd-w"]                ""
    NextTab     Window "Next Tab"                 ["ctrl-tab"]             ""
    PreviousTab Window "Previous Tab"             ["ctrl-shift-tab"]       ""
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Folder,
    Package,
    Link,
    Other,
}

impl Kind {
    pub(super) fn of(entry: &Entry) -> Self {
        if entry.package {
            Self::Package
        } else if entry.kind.is_dir() {
            Self::Folder
        } else if entry.kind.is_symlink() {
            Self::Link
        } else if entry.kind.is_file() {
            Self::File
        } else {
            Self::Other
        }
    }
}

/// What commands need to know about a tab to describe or refuse themselves.
#[derive(Clone, Default)]
pub(super) struct State {
    /// The open folder. None until its first listing arrives.
    folder: Option<String>,
    order: Option<Order>,
    /// The selected item. With several, the one at the cursor.
    item: Option<(String, Kind)>,
    /// How many items are selected, or 0 if it is only that one.
    several: usize,
    parent: Option<String>,
    back: Option<String>,
    forward: Option<String>,
    loading: bool,
    stale: bool,
    busy: bool,
    quick_look: bool,
    hidden: bool,
    git: bool,
    split: bool,
    tabs: usize,
    /// Step of the text size. The default is 0.
    size: usize,
    /// Why reading or changing the selected item has to wait.
    copy_waits: Option<&'static str>,
    change_waits: Option<&'static str>,
    /// The last item that was created, copied or moved, and its folder.
    result: Option<(String, String)>,
    working: bool,
    /// Why nothing can be copied to the other pane.
    beside_waits: Option<&'static str>,
    /// The sidebar has the keys, so nobody is looking at the selected item.
    aside: bool,
    sidebar: bool,
    /// The preview is open.
    previewing: bool,
    following: bool,
    /// Why the second pane cannot follow.
    follow_waits: Option<&'static str>,
    /// The folder that can be pinned, and whether it is already.
    pin: Option<(String, bool)>,
}

impl State {
    /// Something can be copied to the other pane.
    pub(super) fn beside_ready(&self) -> bool {
        self.beside_waits.is_none()
    }

    /// The name of the selected item, or how many there are.
    pub(super) fn item_name(&self) -> Option<String> {
        let (name, _) = self.item.as_ref()?;
        Some(match self.several {
            0 => name.clone(),
            count => bar::items(count),
        })
    }
}

const BUSY: &str = "Answer the open question first";
const ASIDE: &str = "Press Esc to leave the sidebar";
const LOADING: &str = "Folder is still loading";

impl Id {
    pub(super) fn command(self) -> &'static Command {
        &ALL[self as usize]
    }

    /// Commands that change files.
    fn edits(self) -> bool {
        use Id::*;
        matches!(self, CopyTo | MoveTo | Rename | Trash | NewFile | NewFolder)
    }

    /// The column this command sorts by.
    fn column(self) -> Option<Column> {
        match self {
            Id::SortName => Some(Column::Name),
            Id::SortKind => Some(Column::Kind),
            Id::SortModified => Some(Column::Modified),
            Id::SortCreated => Some(Column::Created),
            Id::SortAdded => Some(Column::Added),
            Id::SortSize => Some(Column::Size),
            _ => None,
        }
    }

    /// Holding a key must not open, edit or toggle something over and over.
    pub(super) fn repeats(self) -> bool {
        use Id::*;
        matches!(
            self,
            Back | Forward | Up | SwitchPane | NextTab | PreviousTab
        )
    }

    /// Why this command cannot run now.
    pub(super) fn blocked(self, state: &State) -> Option<&'static str> {
        use Id::*;
        // Tabs and panes stay usable while a file operation runs.
        match self {
            NewTab | Split | Sidebar | GoSidebar | Forget => return None,
            Follow if state.following => return None,
            Follow => return state.follow_waits,
            SwitchPane => return (!state.split).then_some("Open two panes first"),
            ShowResult if state.result.is_some() => return None,
            ShowResult if state.working => return Some("It is not finished yet"),
            ShowResult => return Some("Nothing was copied, moved or created yet"),
            NextTab | PreviousTab => return (state.tabs < 2).then_some("This pane has one tab"),
            Larger => return (state.size == theme::LARGEST).then_some("Text is at its largest"),
            Smaller | NormalSize => {
                return (state.size == 0).then_some("Text is at its default size")
            }
            _ if state.busy => return Some(BUSY),
            CloseTab => return None,
            // These work without a listing, to get away from a missing folder.
            Reload | Recover | GoTo | Settings => return None,
            Up => return state.parent.is_none().then_some("Already at the top"),
            _ if state.folder.is_none() => {
                return Some(if state.loading {
                    LOADING
                } else {
                    "Folder is unavailable"
                })
            }
            // Leaving a slow folder is allowed.
            Back => return state.back.is_none().then_some("No earlier folder"),
            Forward => return state.forward.is_none().then_some("No later folder"),
            Hidden => return None,
            _ if state.loading => return Some(LOADING),
            _ => {}
        }
        if state.aside && (self.edits() || self == Pin || self.command().scope == Scope::Item) {
            return Some(ASIDE);
        }
        if self == Pin {
            return state.pin.is_none().then_some("This path cannot be saved");
        }
        // It can be closed whatever is selected.
        if self == Preview && state.previewing {
            return None;
        }
        let sorts = self.column().is_some();
        if (self.edits() || sorts) && state.stale {
            return Some("Reload the folder first");
        }
        if self.command().scope != Scope::Item {
            return None;
        }
        let Some((_, kind)) = state.item else {
            return Some("Select an item");
        };
        // The preview shows the item at the cursor.
        let together = matches!(self, CopyTo | MoveTo | Trash | Preview);
        if state.several > 0 && !together {
            return Some("Select one item");
        }
        match (self, kind) {
            (CopyTo | MoveTo, _) if state.beside_waits.is_some() => state.beside_waits,
            (OpenBeside, kind) if kind != Kind::Folder => Some("Select a folder"),
            (CopyTo, _) if state.copy_waits.is_some() => state.copy_waits,
            (MoveTo | Rename | Trash, _) if state.change_waits.is_some() => state.change_waits,
            (Open, Kind::Link) => Some("Links are not opened"),
            (Open, Kind::Other) => Some("Select a file, package or folder"),
            (Preview, _) if state.following => Some("The second pane already shows it"),
            (QuickLook, _) if state.quick_look => Some("Close the open Quick Look window first"),
            (QuickLook, Kind::Link | Kind::Other) => Some("Select a file or folder"),
            (Contents, kind) if kind != Kind::Package => Some("Select a package"),
            _ => None,
        }
    }

    /// What this command will do now, in words.
    pub(super) fn says(self, state: &State) -> String {
        use Id::*;
        let or = |name: &Option<String>, other: &str| name.clone().unwrap_or_else(|| other.into());
        let folder = or(&state.folder, "this folder");
        let (item, kind) = state
            .item
            .clone()
            .unwrap_or_else(|| ("the selected item".into(), Kind::Other));
        let all = state.item_name().unwrap_or_else(|| item.clone());
        match self {
            Open if matches!(kind, Kind::File | Kind::Package) => {
                format!("Open {item} in its default app")
            }
            Open => format!("Open {item}"),
            OpenBeside => format!("Open {item} in the other pane. The focus stays here"),
            CopyTo => format!("Choose a folder for a copy of {all}"),
            MoveTo => format!("Choose a folder to move {all} to"),
            Rename => format!("Type a new name for {item} in its row"),
            Preview if state.previewing => "Close the preview".into(),
            Preview => format!("Preview {item}, and what you select next"),
            QuickLook => format!("Show {item} in Quick Look"),
            Contents => format!("Show what is inside {item}"),
            CopyPath => format!("Put the path of {item} on the clipboard"),
            Trash => format!("Ask before moving {all} to the Trash"),
            Filter => format!("Hide names in {folder} that do not match"),
            Search => format!("Search {folder} and its subfolders"),
            SearchMac => "Search every folder on this Mac, by name, kind or date".into(),
            NewFile => format!("Ask for a name, then create a file in {folder}"),
            NewFolder => format!("Ask for a name, then create a folder in {folder}"),
            Pin => match &state.pin {
                Some((name, true)) => format!("Remove {name} from the sidebar"),
                Some((name, false)) => format!("Add {name} to the sidebar"),
                None => "Add this folder to the sidebar".into(),
            },
            Reload => format!("Read {folder} again"),
            Terminal => format!("Open Terminal in {folder}"),
            GoTo => "Ask for a folder name or a path".into(),
            Back => format!("Go back to {}", or(&state.back, "the last folder")),
            Forward => format!("Go forward to {}", or(&state.forward, "the next folder")),
            Up => format!("Go up to {}", or(&state.parent, "the enclosing folder")),
            Recover => "Go to the nearest folder that still exists".into(),
            Hidden if state.hidden => "Hide names that start with a dot".into(),
            Hidden => "Show names that start with a dot".into(),
            Git if state.git => "Hide Git status".into(),
            Git => format!("Show Git status for {folder}"),
            SortName | SortKind | SortModified | SortCreated | SortAdded | SortSize => {
                let column = self.column().unwrap_or(Column::Name);
                let next = state
                    .order
                    .map_or(Order::new(column), |order| order.choose(column));
                let (by, down, up) = match column {
                    Column::Name => ("name", "Z to A", "A to Z"),
                    Column::Kind => ("kind", "Z to A", "A to Z"),
                    Column::Modified => ("date", "newest first", "oldest first"),
                    Column::Created => ("date created", "newest first", "oldest first"),
                    Column::Added => ("date added", "newest first", "oldest first"),
                    Column::Size => ("size", "largest first", "smallest first"),
                };
                let way = if next.descending { down } else { up };
                format!("Sort {folder} by {by}, {way}")
            }
            Larger => "Make text and rows larger".into(),
            Smaller => "Make text and rows smaller".into(),
            NormalSize => "Return to the default text size".into(),
            Commands => "List every command".into(),
            Settings => "Choose how large the window is when Ferrum opens".into(),
            ShowResult => match &state.result {
                Some((name, folder)) => format!("Select {name} in {folder}"),
                None => "Select the last result".into(),
            },
            Split if state.split => "Show one pane".into(),
            Split => "Show a second pane beside this one".into(),
            Follow if state.following => "Stop following".into(),
            Follow => "Show whatever is selected in a second pane".into(),
            SwitchPane => "Move the focus to the other pane".into(),
            Sidebar if state.sidebar => "Hide the sidebar".into(),
            Sidebar => "Show the sidebar".into(),
            GoSidebar => "Move the focus to the sidebar".into(),
            Forget => "Ask before clearing remembered folders".into(),
            NewTab => format!("Open {folder} in a new tab"),
            CloseTab => "Close this tab".into(),
            NextTab => "Show the next tab".into(),
            PreviousTab => "Show the previous tab".into(),
        }
    }

    pub(super) fn refusal(self, reason: &str) -> String {
        let title = self.command().title.trim_end_matches('…');
        let title = title.strip_suffix(" to").unwrap_or(title);
        format!("{title} is not available. {reason}.")
    }
}

impl Command {
    pub(super) fn matches(&self, query: &str) -> bool {
        let text = format!("{} {}", self.title, self.also).to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| text.contains(word))
    }

    /// The shortcut as macOS writes it, or nothing.
    pub(super) fn shortcut(&self) -> String {
        self.keys
            .first()
            .map_or_else(String::new, |key| symbols(key))
    }
}

pub(super) fn parse(key: &str) -> Keystroke {
    Keystroke::parse(key).expect("command shortcuts are valid")
}

fn symbols(key: &str) -> String {
    let key = parse(key);
    let mut text = String::new();
    for (on, symbol) in [
        (key.modifiers.control, '⌃'),
        (key.modifiers.alt, '⌥'),
        (key.modifiers.shift, '⇧'),
        (key.modifiers.platform, '⌘'),
    ] {
        if on {
            text.push(symbol);
        }
    }
    text + &match key.key.as_str() {
        "enter" => "↩".into(),
        "backspace" => "⌫".into(),
        "tab" => "⇥".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "space" => "Space".into(),
        "-" => "−".into(),
        other => other.to_uppercase(),
    }
}

pub(super) fn for_key(key: &Keystroke) -> Option<&'static Command> {
    ALL.iter().find(|command| {
        command.keys.iter().any(|own| {
            let own = parse(own);
            own.key == key.key && own.modifiers == key.modifiers
        })
    })
}

pub(super) fn folder_name(path: &Path) -> String {
    display(path.file_name().unwrap_or(path.as_os_str()))
}

impl Explorer {
    pub(super) fn state(&self, cx: &App) -> State {
        let folder = self.browser.current();
        let visit = |direction| self.history.folder(direction).map(folder_name);
        let work = self.work.read(cx);
        // Going through thousands of items on every draw would be slow. A change is
        // checked again before it starts.
        let few = self.several.count() <= 500;
        let waits = |changes| {
            let items = self.selection().filter(|_| few);
            work.wait_for(items.map(|e| self.path().join(&e.name)), changes)
        };
        State {
            copy_waits: waits(false),
            change_waits: waits(true),
            result: work
                .last()
                .map(|(last, _)| (last.first(), last.place.clone())),
            working: !work.idle(),
            folder: folder.map(|b| folder_name(b.path())),
            order: folder.map(Browser::order),
            item: self
                .selected_entry()
                .map(|e| (display(&e.name), Kind::of(e))),
            several: self.several.count(),
            parent: self.path().parent().map(folder_name),
            back: visit(Direction::Back),
            forward: visit(Direction::Forward),
            loading: self.loading,
            stale: self.browser.stale(),
            busy: self.busy,
            quick_look: self.quick_look_active,
            hidden: folder.is_some_and(Browser::hidden),
            git: self.git.is_some(),
            split: self.split,
            tabs: self.tabs,
            size: theme::look(cx).step,
            beside_waits: self.beside_waits,
            aside: self.aside,
            sidebar: state::get(cx).sidebar,
            previewing: self.preview.is_some(),
            following: self.following,
            follow_waits: if self.cramped {
                Some("Needs a wider window")
            } else {
                let remote = volumes::remote(self.path(), cx);
                remote.then_some("Off on network drives")
            },
            pin: self.pin_target().map(|path| {
                let pinned = state::get(cx).pinned().contains(&path);
                (folder_name(&path), pinned)
            }),
        }
    }

    /// The state for buttons on screen. They ignore a folder that loads quickly.
    pub(super) fn steady_state(&self, cx: &App) -> State {
        State {
            loading: self.slow,
            ..self.state(cx)
        }
    }

    /// Say why a command did nothing, unless the bar already does.
    pub(super) fn refuse(&mut self, id: Id, reason: &str, cx: &mut Context<Self>) {
        if !self.busy && !self.loading {
            self.notice = Some(Notice::note(id.refusal(reason)));
            cx.notify();
        }
    }

    /// Run a command from the menu bar, ⌘K, a key, a right-click menu or a button.
    pub(super) fn run(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        self.close_item_menu(cx);
        if id != Id::Rename {
            self.stop_naming(cx);
        }
        if let Some(reason) = id.blocked(&self.state(cx)) {
            return self.refuse(id, reason, cx);
        }
        if id.command().scope == Scope::Window {
            return window.dispatch_action(id.action(), cx);
        }
        if id != Id::Commands {
            self.error = None;
            self.notice = None;
        }
        match id {
            Id::Open => self.open_selected(cx),
            Id::OpenBeside => self.open_beside(cx),
            Id::CopyTo => self.edit(Edit::Copy, cx),
            Id::MoveTo => self.edit(Edit::Move, cx),
            Id::Rename => self.start_naming(cx),
            Id::Preview => self.toggle_preview(cx),
            Id::QuickLook => self.quick_look(cx),
            Id::Contents => self.act(Action::Contents, cx),
            Id::CopyPath => self.copy_path(cx),
            Id::Trash => self.edit(Edit::Trash, cx),
            Id::Filter => self.open_filter(cx),
            Id::Search => self.start_search(false, cx),
            Id::SearchMac => self.start_search(true, cx),
            Id::GoTo => self.open_go(cx),
            Id::Pin => self.toggle_pin(cx),
            Id::NewFile => self.edit(Edit::File, cx),
            Id::NewFolder => self.edit(Edit::Folder, cx),
            Id::Reload => self.act(Action::Refresh, cx),
            Id::Terminal => self.open_terminal(cx),
            Id::Back => self.act(Action::Travel(Direction::Back), cx),
            Id::Forward => self.act(Action::Travel(Direction::Forward), cx),
            Id::Up => self.act(Action::Parent, cx),
            Id::Recover => self.act(Action::Recover, cx),
            Id::Hidden => self.act(Action::Hidden, cx),
            Id::Git => self.toggle_git(cx),
            Id::SortName => self.sort(Column::Name, cx),
            Id::SortKind => self.sort(Column::Kind, cx),
            Id::SortModified => self.sort(Column::Modified, cx),
            Id::SortCreated => self.sort(Column::Created, cx),
            Id::SortAdded => self.sort(Column::Added, cx),
            Id::SortSize => self.sort(Column::Size, cx),
            Id::Commands => self.toggle_palette(cx),
            Id::Settings => self.open_settings(cx),
            Id::Split
            | Id::Follow
            | Id::SwitchPane
            | Id::Sidebar
            | Id::GoSidebar
            | Id::Forget
            | Id::NewTab
            | Id::CloseTab
            | Id::NextTab
            | Id::PreviousTab
            | Id::ShowResult
            | Id::Larger
            | Id::Smaller
            | Id::NormalSize => unreachable!("the workspace runs window commands"),
        }
        cx.notify();
    }

    /// Open the selected folder in the other pane. It only navigates.
    fn open_beside(&mut self, cx: &mut Context<Self>) {
        let folder = self.selected_entry().filter(|entry| entry.kind.is_dir());
        if let Some(folder) = folder.map(|entry| self.path().join(&entry.name)) {
            cx.emit(Ask::Beside(go::Visit::Open(folder)));
        }
    }

    /// The selected folder, or else the one on screen. With several items it is
    /// not clear which one is meant.
    fn pin_target(&self) -> Option<PathBuf> {
        let folder = self.browser.current()?.path();
        let inside = self.selected_entry().filter(|_| !self.has_several());
        let inside = inside.filter(|entry| entry.kind.is_dir() && !entry.package);
        let path = inside.map_or(folder.to_owned(), |entry| folder.join(&entry.name));
        path.to_str().is_some().then_some(path)
    }

    fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.pin_target() else {
            return;
        };
        let mut pinned = false;
        state::change(cx, |saved| pinned = saved.toggle_pin(&path));
        let name = folder_name(&path);
        let count = state::get(cx).pinned().len();
        let text = match pinned {
            true if count < 10 => format!("Pinned {name} as ⌘{count}"),
            true => format!("Pinned {name}"),
            false => format!("Unpinned {name}"),
        };
        self.notice = Some(text.into());
    }

    /// Copy the real path. The name on screen may have unusual characters escaped.
    fn copy_path(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        match self.path().join(&entry.name).into_os_string().into_string() {
            Ok(path) => {
                self.notice = Some(format!("Copied the path of {}", display(&entry.name)).into());
                cx.write_to_clipboard(ClipboardItem::new_string(path));
            }
            Err(_) => self.error = Some("This path cannot be written as text.".into()),
        }
    }
}

/// Handle the commands in `scopes` that can run now. The others stay without a
/// handler, which dims them in the menu bar.
pub(super) fn handle<V: 'static, E: InteractiveElement>(
    mut element: E,
    scopes: &[Scope],
    state: &State,
    cx: &mut Context<V>,
    run: fn(&mut V, Id, &mut Window, &mut Context<V>),
) -> E {
    for command in ALL {
        let id = command.id;
        if scopes.contains(&command.scope) && id.blocked(state).is_none() {
            element = element.on_boxed_action(
                &*id.action(),
                cx.listener(move |view, _: &dyn GpuiAction, window, cx| {
                    // Dialogs and the About panel take keys from this window.
                    if window.is_window_active() {
                        run(view, id, window, cx)
                    }
                }),
            );
        }
    }
    element
}

/// Tabs in different situations, for tests of everything that lists commands.
#[cfg(test)]
pub(super) fn samples() -> Vec<State> {
    let ready = State {
        folder: Some("Work".into()),
        parent: Some("Home".into()),
        pin: Some(("Work".into(), true)),
        ..State::default()
    };
    let kinds = [Kind::File, Kind::Folder, Kind::Package, Kind::Link];
    let mut samples: Vec<_> = kinds
        .into_iter()
        .map(|kind| State {
            item: Some(("notes".into(), kind)),
            ..ready.clone()
        })
        .collect();
    let file = samples[0].clone();
    samples.extend([
        State::default(),
        ready,
        State {
            stale: true,
            ..file.clone()
        },
        State {
            loading: true,
            split: true,
            tabs: 2,
            ..file.clone()
        },
        State {
            busy: true,
            ..file.clone()
        },
        State {
            aside: true,
            ..file.clone()
        },
        State {
            several: 3,
            ..file.clone()
        },
        State {
            change_waits: Some("Wait for the copy to finish"),
            size: theme::LARGEST,
            ..file
        },
    ]);
    samples
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(kind: Kind) -> State {
        State {
            folder: Some("Work".into()),
            item: Some(("notes".into(), kind)),
            parent: Some("Home".into()),
            back: Some("Before".into()),
            forward: Some("After".into()),
            split: true,
            tabs: 2,
            result: Some(("copy".into(), "There".into())),
            pin: Some(("Work".into(), false)),
            ..State::default()
        }
    }

    fn available(state: &State) -> Vec<Id> {
        ALL.iter()
            .map(|c| c.id)
            .filter(|id| id.blocked(state).is_none())
            .collect()
    }

    #[test]
    fn shortcuts_are_unique_and_find_their_command() {
        let mut seen: Vec<Keystroke> = Vec::new();
        for command in ALL {
            assert_eq!(command.id.command().id, command.id);
            for key in command.keys {
                let key = parse(key);
                assert!(!seen.contains(&key), "{key:?} is used twice");
                assert_eq!(for_key(&key).unwrap().id, command.id);
                seen.push(key);
            }
        }
        assert_eq!(for_key(&parse("cmd-alt-c")).unwrap().id, Id::CopyPath);
        for other in ["cmd-c", "cmd-alt-h", "cmd-ctrl-f", "alt-c", "c", "enter"] {
            assert!(for_key(&parse(other)).is_none(), "{other}");
        }
    }

    #[test]
    fn every_command_says_what_it_does_or_why_it_cannot_run() {
        let kinds = [
            Kind::File,
            Kind::Folder,
            Kind::Package,
            Kind::Link,
            Kind::Other,
        ];
        let mut states: Vec<State> = kinds.into_iter().map(ready).collect();
        let base = ready(Kind::File);
        states.extend([
            State::default(),
            State {
                item: None,
                ..base.clone()
            },
            State {
                loading: true,
                ..base.clone()
            },
            State {
                stale: true,
                ..base.clone()
            },
            State {
                busy: true,
                ..base.clone()
            },
            State {
                hidden: true,
                git: true,
                size: 2,
                ..base
            },
        ]);
        for command in ALL {
            let mut ran = false;
            for state in &states {
                match command.id.blocked(state) {
                    None => {
                        ran = true;
                        let words = command.id.says(state);
                        assert!(words.contains(' ') && !words.ends_with('.'), "{words}");
                        assert!(!words.contains("the selected item"), "{words}");
                    }
                    Some(reason) => {
                        assert!(reason.contains(' ') && !reason.ends_with('.'), "{reason}")
                    }
                }
            }
            assert!(ran, "{} is never available", command.title);
        }
    }

    #[test]
    fn edits_wait_for_a_current_listing_but_leaving_a_folder_does_not() {
        use Id::*;
        let edits = [CopyTo, MoveTo, Rename, Trash, NewFile, NewFolder];
        let base = ready(Kind::File);
        assert!(edits.iter().all(|id| available(&base).contains(id)));
        for state in [
            State {
                loading: true,
                ..base.clone()
            },
            State {
                stale: true,
                ..base.clone()
            },
            State {
                busy: true,
                ..base.clone()
            },
            State {
                folder: None,
                item: None,
                ..base.clone()
            },
        ] {
            assert!(!available(&state).iter().any(|id| edits.contains(id)));
        }
        let slow = available(&State {
            loading: true,
            ..base.clone()
        });
        for id in [Back, Forward, Up, Recover, Reload, Hidden, NewTab] {
            assert!(slow.contains(&id), "{id:?}");
        }
        // A running operation keeps its tab open and leaves other tabs usable.
        assert_eq!(
            available(&State { busy: true, ..base }),
            [
                Larger,
                ShowResult,
                Split,
                Follow,
                SwitchPane,
                Sidebar,
                GoSidebar,
                Forget,
                NewTab,
                NextTab,
                PreviousTab
            ]
        );
    }

    #[test]
    fn reasons_follow_the_selected_item() {
        use Id::*;
        let blocked = |id: Id, kind| id.blocked(&ready(kind));
        assert_eq!(blocked(Open, Kind::Link), Some("Links are not opened"));
        assert_eq!(blocked(Open, Kind::Folder), None);
        // Every item has facts to show. An open preview can always be closed.
        assert_eq!(blocked(Preview, Kind::Package), None);
        let open = State {
            item: None,
            previewing: true,
            ..ready(Kind::File)
        };
        assert_eq!(Preview.blocked(&open), None);
        assert_eq!(blocked(Contents, Kind::Folder), Some("Select a package"));
        assert_eq!(blocked(CopyPath, Kind::Link), None);
        let top = State {
            parent: None,
            ..ready(Kind::File)
        };
        assert_eq!(Up.blocked(&top), Some("Already at the top"));
        assert_eq!(
            Open.says(&ready(Kind::File)),
            "Open notes in its default app"
        );
        assert_eq!(Open.says(&ready(Kind::Folder)), "Open notes");
        for (id, words) in [
            (CopyTo, "Copy is not available. Select an item."),
            (Trash, "Move to Trash is not available. Select an item."),
        ] {
            assert_eq!(id.refusal("Select an item"), words);
        }
    }

    #[test]
    fn only_some_commands_act_on_several_items() {
        let several = State {
            several: 3,
            ..ready(Kind::File)
        };
        let together = [Id::CopyTo, Id::MoveTo, Id::Trash];
        for command in ALL.iter().filter(|c| c.scope == Scope::Item) {
            let reason = command.id.blocked(&several);
            let runs = together.contains(&command.id) || command.id == Id::Preview;
            let expected = (!runs).then_some("Select one item");
            assert_eq!(reason, expected, "{}", command.title);
        }
        for id in together {
            assert!(id.says(&several).contains("3 items"), "{id:?}");
        }
        assert!(Id::Preview.says(&several).contains("notes"));
        let folder = [Id::NewFile, Id::NewFolder, Id::Filter, Id::Pin, Id::Up];
        assert!(folder.iter().all(|id| id.blocked(&several).is_none()));
    }

    #[test]
    fn follow_says_why_it_cannot_start_but_can_always_stop() {
        use Id::*;
        let narrow = State {
            follow_waits: Some("Needs a wider window"),
            ..ready(Kind::File)
        };
        assert_eq!(Follow.blocked(&narrow), Some("Needs a wider window"));
        let following = State {
            following: true,
            ..narrow
        };
        assert_eq!(Follow.blocked(&following), None);
        assert_eq!(Follow.says(&following), "Stop following");
        // Two places would show the same item.
        assert!(Preview.blocked(&following).is_some());
    }

    #[test]
    fn the_other_pane_must_be_ready_before_a_copy() {
        let why = "Other pane is still loading";
        let waits = State {
            beside_waits: Some(why),
            ..ready(Kind::File)
        };
        for command in ALL {
            let copies = matches!(command.id, Id::CopyTo | Id::MoveTo);
            let blocked = command.id.blocked(&waits) == Some(why);
            assert_eq!(blocked, copies, "{}", command.title);
        }
        assert!(Id::CopyTo.refusal(why).contains(why));
    }

    #[test]
    fn the_sidebar_keeps_commands_away_from_the_selected_item() {
        let aside = State {
            aside: true,
            ..ready(Kind::File)
        };
        for command in ALL {
            let on_item = command.scope == Scope::Item || command.id.edits();
            let blocked = command.id.blocked(&aside) == Some(ASIDE);
            assert_eq!(
                blocked,
                on_item || command.id == Id::Pin,
                "{}",
                command.title
            );
        }
    }

    #[test]
    fn an_item_in_use_can_still_be_opened_but_not_changed() {
        use Id::*;
        let wait = Some("Wait for the copy to finish");
        let copied = State {
            change_waits: wait,
            ..ready(Kind::File)
        };
        for id in [MoveTo, Rename, Trash] {
            assert_eq!(id.blocked(&copied), wait);
        }
        for id in [Open, CopyTo, Preview, CopyPath, NewFile, NewFolder] {
            assert_eq!(id.blocked(&copied), None);
        }
        let arriving = State {
            copy_waits: wait,
            ..copied
        };
        assert_eq!(CopyTo.blocked(&arriving), wait);
        assert_eq!(ShowResult.says(&ready(Kind::File)), "Select copy in There");
        let early = State {
            result: None,
            working: true,
            ..ready(Kind::File)
        };
        assert_eq!(ShowResult.blocked(&early), Some("It is not finished yet"));
    }

    #[test]
    fn sorting_says_what_comes_first_and_turns_around() {
        let order = |order| State {
            order: Some(order),
            ..ready(Kind::File)
        };
        let by_name = order(Order::new(Column::Name));
        assert_eq!(
            Id::SortModified.says(&by_name),
            "Sort Work by date, newest first"
        );
        assert_eq!(Id::SortName.says(&by_name), "Sort Work by name, Z to A");
        let by_size = order(Order::new(Column::Size));
        assert_eq!(
            Id::SortSize.says(&by_size),
            "Sort Work by size, smallest first"
        );
        assert_eq!(Id::SortSize.command().shortcut(), "⌃⌘6");
    }

    #[test]
    fn shortcuts_read_as_macos_writes_them() {
        for (id, text) in [
            (Id::NewFolder, "⇧⌘N"),
            (Id::CopyPath, "⌥⌘C"),
            (Id::Trash, "⌘⌫"),
            (Id::PreviousTab, "⌃⇧⇥"),
            (Id::Preview, "Space"),
            (Id::Split, "⌘\\"),
            (Id::Terminal, ""),
        ] {
            assert_eq!(id.command().shortcut(), text);
        }
    }
}
