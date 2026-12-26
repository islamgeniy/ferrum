//! What Ferrum remembers between launches: pinned folders, folders that were
//! opened, and the window. It stays in one file on this Mac.
use super::columns;
use ferrum::order::{self, Column, Order};
use gpui::{App, Global, Task};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Duration,
};

const VERSION: u32 = 1;
/// The oldest visits make room for new ones.
const FOLDERS: usize = 500;
const RECENT: usize = 5;
/// Wait this long after a change, so that a walk through folders is one write.
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    version: u32,
    /// None before the first launch.
    pub(super) pins: Option<Vec<PathBuf>>,
    /// Folders where something was done, or that were opened by name.
    pub(super) recent: Vec<PathBuf>,
    pub(super) folders: Vec<Known>,
    /// Width and height.
    pub(super) window: Option<(f32, f32)>,
    pub(super) layout: Layout,
    pub(super) sidebar: bool,
    /// How wide it is with the smallest text. None until somebody drags its edge.
    pub(super) sidebar_width: Option<f32>,
    /// The preview beside a list and below it, in the same way.
    pub(super) preview_width: Option<f32>,
    pub(super) preview_height: Option<f32>,
    /// The size of the window at the start. None for the last one.
    pub(super) opens: Option<(f32, f32)>,
    /// The columns that somebody turned off.
    pub(super) columns: columns::Hidden,
    /// Step of the text size.
    pub(super) text: usize,
    /// The shortcuts in the bar have been seen.
    pub(super) hints: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            version: VERSION,
            pins: None,
            recent: Vec::new(),
            folders: Vec::new(),
            window: None,
            layout: Layout::default(),
            sidebar: true,
            sidebar_width: None,
            preview_width: None,
            preview_height: None,
            opens: None,
            columns: Default::default(),
            text: 0,
            hints: false,
        }
    }
}

/// A folder that was opened.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Known {
    pub(super) path: PathBuf,
    pub(super) visits: u32,
    /// The last visit, in seconds since 1970.
    pub(super) opened: i64,
    order: Option<Sorting>,
    /// The item that was selected when it was left.
    selected: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Sorting {
    by: By,
    descending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum By {
    Name,
    Kind,
    Modified,
    Created,
    Added,
    Size,
}

impl From<Order> for Sorting {
    fn from(order: Order) -> Self {
        Self {
            by: match order.column {
                Column::Name => By::Name,
                Column::Kind => By::Kind,
                Column::Modified => By::Modified,
                Column::Created => By::Created,
                Column::Added => By::Added,
                Column::Size => By::Size,
            },
            descending: order.descending,
        }
    }
}

impl From<Sorting> for Order {
    fn from(sorting: Sorting) -> Self {
        Self {
            column: match sorting.by {
                By::Name => Column::Name,
                By::Kind => Column::Kind,
                By::Modified => Column::Modified,
                By::Created => Column::Created,
                By::Added => Column::Added,
                By::Size => Column::Size,
            },
            descending: sorting.descending,
        }
    }
}

/// Panes and their tabs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Layout {
    pub(super) panes: Vec<Tabs>,
    pub(super) active: usize,
    pub(super) split: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Tabs {
    pub(super) folders: Vec<PathBuf>,
    pub(super) active: usize,
}

impl Layout {
    pub(super) fn one(folder: PathBuf) -> Self {
        Self {
            panes: vec![Tabs {
                folders: vec![folder],
                active: 0,
            }],
            ..Self::default()
        }
    }

    /// A layout that can be shown, whatever the file says: one or two panes, each
    /// with tabs. Without any, the home folder.
    pub(super) fn or_home(mut self, home: Option<&Path>) -> Self {
        /// Every tab starts a worker of its own.
        const TABS: usize = 20;
        self.panes.retain(|pane| !pane.folders.is_empty());
        self.panes.truncate(2);
        for pane in &mut self.panes {
            pane.folders.truncate(TABS);
            pane.active = pane.active.min(pane.folders.len() - 1);
        }
        if self.panes.is_empty() {
            return Self::one(home.unwrap_or(Path::new("/")).to_owned());
        }
        self.split &= self.panes.len() == 2;
        self.active = self.active.min(self.panes.len() - 1);
        self
    }
}

impl Saved {
    fn known(&mut self, folder: &Path) -> Option<&mut Known> {
        // JSON holds text. Paths that are not text cannot be saved.
        folder.to_str()?;
        let at = self.folders.iter().position(|known| known.path == folder);
        let at = at.unwrap_or_else(|| {
            self.folders.push(Known {
                path: folder.to_owned(),
                ..Known::default()
            });
            self.folders.len() - 1
        });
        self.folders.get_mut(at)
    }

    fn visit(&mut self, folder: &Path, now: i64) {
        if let Some(known) = self.known(folder) {
            known.visits = known.visits.saturating_add(1);
            known.opened = now;
        }
        while self.folders.len() > FOLDERS {
            let oldest = self.folders.iter().enumerate();
            let Some((oldest, _)) = oldest.min_by_key(|(_, known)| known.opened) else {
                break;
            };
            self.folders.remove(oldest);
        }
    }

    /// Something was done in this folder. The list never changes its order, so
    /// that a place stays where people saw it.
    fn used(&mut self, folder: &Path) {
        let shown = self.recent.iter().chain(self.pins.iter().flatten());
        let top = folder.components().count() < 3;
        if top || folder.to_str().is_none() || shown.into_iter().any(|path| path == folder) {
            return;
        }
        self.recent.insert(0, folder.to_owned());
        self.recent.truncate(RECENT);
    }

    /// Pin a folder, or take it out again. True if it is pinned now.
    pub(super) fn toggle_pin(&mut self, folder: &Path) -> bool {
        let pins = self.pins.get_or_insert_default();
        if let Some(at) = pins.iter().position(|path| path == folder) {
            pins.remove(at);
            return false;
        }
        if folder.to_str().is_none() {
            return false;
        }
        pins.push(folder.to_owned());
        self.recent.retain(|path| path != folder);
        true
    }

    pub(super) fn pinned(&self) -> &[PathBuf] {
        self.pins.as_deref().unwrap_or_default()
    }

    fn forget(&mut self, folder: &Path) {
        self.folders.retain(|known| known.path != folder);
        self.recent.retain(|path| path != folder);
    }

    /// Forget every folder except the pinned ones.
    fn clear(&mut self) {
        self.folders.clear();
        self.recent.clear();
    }
}

static EMPTY: LazyLock<Saved> = LazyLock::new(Saved::default);

#[derive(Default)]
pub(super) struct Memory {
    saved: Saved,
    /// Where it is kept. None in tests, and if the old file is in the way.
    file: Option<PathBuf>,
    save: Option<Task<()>>,
}

impl Global for Memory {}

pub(super) fn get(cx: &App) -> &Saved {
    cx.try_global::<Memory>()
        .map_or(&EMPTY, |memory| &memory.saved)
}

/// Change something. It is written a moment later.
pub(super) fn change(cx: &mut App, change: impl FnOnce(&mut Saved)) {
    let before = get(cx).clone();
    let memory = cx.default_global::<Memory>();
    change(&mut memory.saved);
    if memory.saved == before || memory.file.is_none() {
        return;
    }
    let save = cx.spawn(async move |cx| {
        cx.background_executor().timer(PAUSE).await;
        let _ = cx.update(|cx| {
            if let Some(write) = pending(cx) {
                cx.background_executor()
                    .spawn(async move { write() })
                    .detach();
            }
        });
    });
    cx.default_global::<Memory>().save = Some(save);
}

/// The work of writing what has changed, if anything has.
fn pending(cx: &mut App) -> Option<impl FnOnce() + Send + 'static> {
    /// Two writes may overlap when Ferrum quits. The older one has to lose.
    static WRITTEN: Mutex<u64> = Mutex::new(0);
    static NEXT: Mutex<u64> = Mutex::new(0);
    let memory = cx.default_global::<Memory>();
    drop(memory.save.take()?);
    let file = memory.file.clone()?;
    let text = serde_json::to_string_pretty(&memory.saved).ok()?;
    let number = {
        let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
        *next += 1;
        *next
    };
    Some(move || {
        let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        if number > *written && write(&file, &text).is_ok() {
            *written = number;
        }
    })
}

/// Replace the file in one step, so that a crash leaves the old one or the new.
fn write(file: &Path, text: &str) -> io::Result<()> {
    let folder = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // Folder names can be private. Other users of this Mac cannot read them.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let new = file.with_extension("json.new");
    let _ = fs::remove_file(&new);
    let mut options = fs::File::options();
    let mut out = options
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    io::Write::write_all(&mut out, text.as_bytes())?;
    out.sync_all()?;
    fs::rename(new, file)
}

/// Read the file. If it makes no sense, it is set aside and Ferrum starts over.
/// Returns whether the file can be written, and what to tell people.
fn load(file: &Path) -> (Saved, bool, Option<String>) {
    let text = match fs::read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return (Saved::default(), true, None)
        }
        Err(_) => {
            let text = "Saved folders could not be read. Changes are not saved this time.";
            return (Saved::default(), false, Some(text.into()));
        }
    };
    match serde_json::from_slice::<Saved>(&text) {
        Ok(saved) if saved.version <= VERSION => (saved, true, None),
        _ => {
            let aside = file.with_extension("json.unreadable");
            let moved = fs::rename(file, &aside).is_ok();
            let text = if moved {
                "Saved folders could not be read, so Ferrum started over. The old file is state.json.unreadable."
            } else {
                "Saved folders could not be read. Changes are not saved this time."
            };
            (Saved::default(), moved, Some(text.into()))
        }
    }
}

/// New downloads are what people look for there. The path is not opened, so
/// macOS does not ask for access.
fn default_orders(home: Option<&Path>) {
    if let Some(home) = home {
        order::set(&home.join("Downloads"), Order::new(Column::Modified));
    }
}

/// Read the file and use it from now on. Returns what to tell people, if the file
/// was damaged.
pub(super) fn start(file: Option<PathBuf>, home: Option<&Path>, cx: &mut App) -> Option<String> {
    default_orders(home);
    let (mut saved, writable, problem) = file
        .as_deref()
        .map_or((Saved::default(), false, None), load);
    for known in &saved.folders {
        if let Some(order) = known.order {
            order::set(&known.path, order.into());
        }
    }
    if saved.pins.is_none() {
        let home = home.map(|home| {
            let folders = ["Desktop", "Documents", "Downloads"].map(|name| home.join(name));
            [vec![home.to_owned()], folders.to_vec()].concat()
        });
        saved.pins = home;
    }
    cx.set_global(Memory {
        saved,
        file: file.filter(|_| writable),
        save: None,
    });
    cx.on_app_quit(|cx| {
        if let Some(write) = pending(cx) {
            write();
        }
        async {}
    })
    .detach();
    problem
}

fn now() -> i64 {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    now.as_secs() as i64
}

pub(super) fn visit(folder: &Path, cx: &mut App) {
    change(cx, |saved| saved.visit(folder, now()));
}

pub(super) fn used(folder: &Path, cx: &mut App) {
    change(cx, |saved| saved.used(folder));
}

/// The folder does not exist any more.
pub(super) fn forget(folder: &Path, cx: &mut App) {
    change(cx, |saved| saved.forget(folder));
}

pub(super) fn clear(home: Option<&Path>, cx: &mut App) {
    order::forget();
    default_orders(home);
    change(cx, Saved::clear);
}

pub(super) fn set_order(folder: &Path, order: Order, cx: &mut App) {
    order::set(folder, order);
    change(cx, |saved| {
        if let Some(known) = saved.known(folder) {
            known.order = Some(order.into());
        }
    });
}

/// The item that was selected when somebody left this folder.
pub(super) fn selected<'a>(folder: &Path, cx: &'a App) -> Option<&'a str> {
    let mut folders = get(cx).folders.iter();
    folders
        .find(|known| known.path == folder)?
        .selected
        .as_deref()
}

pub(super) fn set_selected(folder: &Path, name: Option<&str>, cx: &mut App) {
    change(cx, |saved| {
        let mut folders = saved.folders.iter_mut();
        if let Some(known) = folders.find(|known| known.path == folder) {
            known.selected = name.map(str::to_owned);
        }
    });
}

/// `~/Library/Application Support/Ferrum/state.json`
pub(super) fn file(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Ferrum/state.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(label: &str) -> io::Result<Self> {
            let path =
                std::env::temp_dir().join(format!("ferrum-state-{label}-{}", std::process::id()));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn everything_returns_after_a_launch() -> io::Result<()> {
        let root = Fixture::new("return")?;
        let file = root.0.join("new folder/state.json");
        assert_eq!(load(&file), (Saved::default(), true, None));
        let mut saved = Saved::default();
        saved.visit(Path::new("/Work/Отчёты"), 7);
        saved.visit(Path::new("/Work/Отчёты"), 9);
        let known = saved.known(Path::new("/Work/Отчёты")).unwrap();
        known.order = Some(Order::new(Column::Size).into());
        known.selected = Some("a \"quoted\"\nname".into());
        saved.toggle_pin(Path::new("/Work"));
        saved.used(Path::new("/Work/Отчёты"));
        saved.window = Some((900., 600.));
        saved.layout = Layout {
            panes: vec![Tabs {
                folders: vec!["/Work".into()],
                active: 0,
            }],
            active: 0,
            split: false,
        };
        write(&file, &serde_json::to_string(&saved).unwrap())?;
        write(&file, &serde_json::to_string(&saved).unwrap())?;
        assert_eq!(load(&file), (saved.clone(), true, None));
        assert_eq!((saved.folders[0].visits, saved.folders[0].opened), (2, 9));
        // Nobody else can read it, and nothing is left behind.
        assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(file.parent().unwrap())?.count(), 1);
        Ok(())
    }

    #[test]
    fn any_saved_layout_can_be_shown() {
        let tabs = |folders: &[&str], active| Tabs {
            folders: folders.iter().map(PathBuf::from).collect(),
            active,
        };
        let home = Some(Path::new("/Users/me"));
        let empty = Layout::default().or_home(home);
        assert_eq!(empty, Layout::one("/Users/me".into()));
        let odd = Layout {
            panes: vec![tabs(&[], 3), tabs(&["/a", "/b"], 9)],
            active: 1,
            split: true,
        };
        let shown = odd.or_home(home);
        assert_eq!(shown.panes, [tabs(&["/a", "/b"], 1)]);
        assert_eq!((shown.active, shown.split), (0, false));
        let two = Layout {
            panes: vec![tabs(&["/a"], 0), tabs(&["/b"], 0)],
            active: 1,
            split: true,
        };
        assert_eq!(two.clone().or_home(home), two);
    }

    #[test]
    fn a_damaged_file_is_set_aside() -> io::Result<()> {
        let root = Fixture::new("damaged")?;
        let file = root.0.join("state.json");
        let aside = root.0.join("state.json.unreadable");
        for text in [
            "{\"version\": 1, \"recent\": [",
            "not json",
            "",
            "{\"version\": 99}",
        ] {
            fs::write(&file, text)?;
            let (saved, writable, problem) = load(&file);
            assert_eq!((saved, writable), (Saved::default(), true), "{text}");
            assert!(problem.is_some());
            assert_eq!(fs::read_to_string(&aside)?, text);
            assert!(!file.exists());
        }
        // Parts that are missing or unknown do no harm.
        fs::write(&file, r#"{"text": 2, "from a later version": true}"#)?;
        let (saved, _, problem) = load(&file);
        assert_eq!((saved.text, saved.sidebar, problem), (2, true, None));
        // A file that cannot be read is never replaced.
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000))?;
        assert!(!load(&file).1);
        assert!(file.exists());
        Ok(())
    }

    #[test]
    fn clearing_keeps_pinned_folders() {
        let mut saved = Saved::default();
        saved.toggle_pin(Path::new("/Work/Pinned"));
        saved.visit(Path::new("/Work/One"), 1);
        saved.used(Path::new("/Work/One"));
        saved.clear();
        assert!(saved.folders.is_empty() && saved.recent.is_empty());
        assert_eq!(saved.pinned(), [Path::new("/Work/Pinned")]);
        assert!(!saved.toggle_pin(Path::new("/Work/Pinned")));
        assert!(saved.pinned().is_empty());
    }

    #[test]
    fn recent_folders_keep_their_places() {
        let mut saved = Saved::default();
        saved.toggle_pin(Path::new("/a/pinned"));
        for folder in ["/a/1", "/a/2", "/a/pinned", "/a", "/", "/a/1"] {
            saved.used(Path::new(folder));
        }
        // Using a folder again does not move it.
        assert_eq!(saved.recent, [Path::new("/a/2"), Path::new("/a/1")]);
        for i in 3..9 {
            saved.used(Path::new(&format!("/a/{i}")));
        }
        assert_eq!(saved.recent.len(), RECENT);
        assert_eq!(saved.recent[0], Path::new("/a/8"));
        // Pinning moves it up there.
        saved.toggle_pin(Path::new("/a/8"));
        assert!(!saved.recent.contains(&"/a/8".into()));
        saved.forget(Path::new("/a/7"));
        assert!(!saved.recent.contains(&"/a/7".into()));
    }

    #[test]
    fn the_oldest_visits_make_room() {
        let mut saved = Saved::default();
        for i in 0..FOLDERS as i64 + 20 {
            saved.visit(Path::new(&format!("/a/{i}")), i);
        }
        assert_eq!(saved.folders.len(), FOLDERS);
        assert!(saved.folders.iter().all(|known| known.opened >= 20));
        // A path that is not text cannot be saved, and must not break the rest.
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let odd = Path::new(OsStr::from_bytes(b"/a/\xff"));
        saved.visit(odd, 9_999);
        saved.used(odd);
        assert!(!saved.toggle_pin(odd));
        assert!(serde_json::to_string(&saved).is_ok());
    }
}
