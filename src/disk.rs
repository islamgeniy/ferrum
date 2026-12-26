//! The names of everything on this Mac, read by Ferrum itself. Spotlight can be
//! off, behind or broken, and nobody can tell from its answers.
//!
//! All of it is read again whenever a search on the whole Mac opens. That takes
//! about a second, and the last reading answers until it is done.
use super::search::{Dated, Wanted};
use ferrum::FileKind;
use std::{
    ffi::{CString, OsStr},
    fs::File,
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
    time::Duration,
};

/// Folders of macOS and of other apps. What people look for there, Spotlight knows.
const SYSTEM: [&str; 9] = [
    "/System", "/Library", "/private", "/usr", "/bin", "/sbin", "/cores", "/dev", "/Volumes",
];
/// Two cores stay free for the window and for other apps.
fn threads() -> usize {
    let cores = thread::available_parallelism().map_or(4, |cores| cores.get());
    cores.saturating_sub(2).clamp(2, 8)
}
const TOP: u32 = u32::MAX;

/// One item in 28 bytes. A Mac has hundreds of thousands of them.
struct Item {
    /// Where its name starts in the names of its part.
    name: u32,
    length: u16,
    kind: FileKind,
    package: bool,
    folder: u32,
    /// Seconds since 1970, or 0 if the volume does not say.
    modified: u32,
    created: u32,
    added: u32,
}

/// What one thread has read.
#[derive(Default)]
struct Part {
    names: Vec<u8>,
    items: Vec<Item>,
}

struct Folder {
    parent: u32,
    /// A whole path at the top, where there is no parent.
    name: Box<OsStr>,
}

/// Everything that one reading found.
#[derive(Default)]
pub(super) struct Disk {
    folders: Vec<Folder>,
    parts: Vec<Part>,
    pub(super) skipped: usize,
}

impl Disk {
    pub(super) fn len(&self) -> usize {
        self.parts.iter().map(|part| part.items.len()).sum()
    }

    fn path(&self, mut folder: u32) -> PathBuf {
        let mut names = Vec::new();
        while let Some(found) = self.folders.get(folder as usize) {
            names.push(&*found.name);
            folder = found.parent;
        }
        names.into_iter().rev().collect()
    }

    /// Everything that is wanted, the best matches first. None if `stop` said so.
    pub(super) fn find(
        &self,
        wanted: &Wanted,
        most: usize,
        stop: &mut impl FnMut() -> bool,
    ) -> Option<(Vec<PathBuf>, bool)> {
        struct Row<'a> {
            starts: bool,
            date: u32,
            item: &'a Item,
            name: &'a OsStr,
        }
        let mut rows = Vec::new();
        for part in &self.parts {
            for (i, item) in part.items.iter().enumerate() {
                if i % 16_384 == 0 && stop() {
                    return None;
                }
                let start = item.name as usize;
                let name = &part.names[start..start + usize::from(item.length)];
                let name = OsStr::from_bytes(name);
                let date = match wanted.dated {
                    Dated::Modified => item.modified,
                    Dated::Created => item.created,
                    Dated::Added => item.added,
                };
                if wanted.since.is_some_and(|since| i64::from(date) < since) {
                    continue;
                }
                if let Some(starts) = wanted.fits(name, item.kind, item.package) {
                    let date = if wanted.since.is_some() {
                        date
                    } else {
                        item.modified
                    };
                    rows.push(Row {
                        starts,
                        date,
                        item,
                        name,
                    });
                }
            }
        }
        rows.sort_by_key(|row| (!row.starts, std::cmp::Reverse(row.date)));
        let cut = rows.len() > most;
        rows.truncate(most);
        let paths = rows
            .into_iter()
            .map(|row| self.path(row.item.folder).join(row.name));
        Some((paths.collect(), cut))
    }
}

struct Queue {
    folders: Vec<Folder>,
    /// Folders to read, by number.
    waiting: Vec<(u32, PathBuf)>,
    /// Threads that may still add some.
    busy: usize,
    skipped: usize,
}

/// Reading a folder that is only in iCloud would download its listing.
fn stay_offline() {
    extern "C" {
        fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
    }
    const DATALESS: i32 = 3;
    const THREAD: i32 = 1;
    const OFF: i32 = 1;
    // SAFETY: It changes a setting of this thread and nothing else.
    unsafe { setiopolicy_np(DATALESS, THREAD, OFF) };
}

fn seconds(time: Option<i64>) -> u32 {
    time.and_then(|time| u32::try_from(time / 1_000_000_000).ok())
        .unwrap_or(0)
}

fn read(roots: Vec<PathBuf>, leave_out: &(impl Fn(&Path) -> bool + Sync)) -> Disk {
    let mut queue = Queue {
        folders: Vec::new(),
        waiting: Vec::new(),
        busy: 0,
        skipped: 0,
    };
    for root in roots {
        queue
            .waiting
            .push((queue.folders.len() as u32, root.clone()));
        queue.folders.push(Folder {
            parent: TOP,
            name: root.into_os_string().into_boxed_os_str(),
        });
    }
    let queue = (Mutex::new(queue), Condvar::new());
    let parts = thread::scope(|scope| {
        let threads: Vec<_> = (0..threads())
            .map(|_| scope.spawn(|| walk(&queue, leave_out)))
            .collect();
        let parts = threads.into_iter().filter_map(|thread| thread.join().ok());
        parts.collect()
    });
    let queue = queue.0.into_inner().unwrap_or_else(|e| e.into_inner());
    Disk {
        folders: queue.folders,
        parts,
        skipped: queue.skipped,
    }
}

fn walk((queue, more): &(Mutex<Queue>, Condvar), leave_out: &impl Fn(&Path) -> bool) -> Part {
    stay_offline();
    let lock = || queue.lock().unwrap_or_else(|e| e.into_inner());
    let mut part = Part::default();
    loop {
        let mut state = lock();
        let (number, path) = loop {
            if let Some(next) = state.waiting.pop() {
                state.busy += 1;
                break next;
            }
            if state.busy == 0 {
                more.notify_all();
                return part;
            }
            state = more.wait(state).unwrap_or_else(|e| e.into_inner());
        };
        drop(state);
        let inside = list(&path, number, &mut part, leave_out);
        let mut state = lock();
        state.busy -= 1;
        match inside {
            Ok(inside) => {
                for name in inside {
                    let child = state.folders.len() as u32;
                    state.waiting.push((child, path.join(&name)));
                    state.folders.push(Folder {
                        parent: number,
                        name: name.into_boxed_os_str(),
                    });
                }
            }
            // Gone since its parent was read, or not on this Mac.
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::EDEADLK) => {}
            Err(_) => state.skipped += 1,
        }
        more.notify_all();
    }
}

/// Add what is in one folder. Returns the folders to read next.
fn list(
    path: &Path,
    number: u32,
    part: &mut Part,
    leave_out: &impl Fn(&Path) -> bool,
) -> io::Result<Vec<std::ffi::OsString>> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let keep = |name: &OsStr| !name.as_bytes().starts_with(b".");
    // Volumes that describe one item at a time would take too long.
    let items = ferrum::in_open_folder(&file, path, keep, |_| true)?;
    let mut inside = Vec::new();
    for item in items.flatten().unwrap_or_default() {
        let bytes = item.name.as_bytes();
        let (Ok(name), Ok(length)) = (u32::try_from(part.names.len()), u16::try_from(bytes.len()))
        else {
            continue;
        };
        // Asking about every folder takes longer than reading it.
        let package = item.kind.is_dir()
            && bytes.contains(&b'.')
            && ferrum::packages::is_package(&path.join(&item.name));
        part.names.extend_from_slice(bytes);
        part.items.push(Item {
            name,
            length,
            kind: item.kind,
            package,
            folder: number,
            modified: seconds(item.modified),
            created: seconds(item.created),
            added: seconds(item.added),
        });
        if item.kind.is_dir() && !package && !leave_out(&path.join(&item.name)) {
            inside.push(item.name);
        }
    }
    Ok(inside)
}

/// Other disks in this Mac or connected to it. Network drives are too slow.
fn other_disks() -> Vec<PathBuf> {
    let Ok(start) = Path::new("/").metadata() else {
        return Vec::new();
    };
    let Ok(entries) = Path::new("/Volumes").read_dir() else {
        return Vec::new();
    };
    let disks = entries.flatten().map(|entry| entry.path());
    let disks = disks.filter(|path| {
        let Ok(meta) = path.symlink_metadata() else {
            return false;
        };
        let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `statfs` is plain data, and the call fills it in.
        let mut about: libc::statfs = unsafe { std::mem::zeroed() };
        let known = unsafe { libc::statfs(name.as_ptr(), &mut about) } == 0;
        let hidden = libc::MNT_DONTBROWSE as u32;
        let local = libc::MNT_LOCAL as u32;
        meta.is_dir()
            && meta.dev() != start.dev()
            && known
            && about.f_flags & local != 0
            && about.f_flags & hidden == 0
    });
    disks.collect()
}

fn whole() -> Disk {
    let home = std::env::home_dir();
    let library = home.map(|home| home.join("Library"));
    let leave_out = |path: &Path| {
        SYSTEM.iter().any(|system| path == Path::new(system))
            || library.as_deref() == Some(path)
            // The same place in the homes of other people.
            || (path.ends_with("Library") && path.starts_with("/Users"))
                && path.components().count() == 4
    };
    // Apps of macOS are the one thing in /System that people open.
    let mut roots = vec!["/".into(), "/System/Applications".into()];
    roots.extend(other_disks());
    read(roots, &leave_out)
}

static LAST: Mutex<Option<Arc<Disk>>> = Mutex::new(None);
static READING: AtomicBool = AtomicBool::new(false);

/// The last reading, and whether a newer one is on its way.
pub(super) fn now() -> (Option<Arc<Disk>>, bool) {
    // In this order, a reading that ends in between is not missed.
    let reading = READING.load(Ordering::SeqCst);
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    (last, reading)
}

/// Read everything again in the background, unless that is happening already.
pub(super) fn refresh() {
    if READING.swap(true, Ordering::SeqCst) {
        return;
    }
    /// Says that nobody reads any more, even after a panic.
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            READING.store(false, Ordering::SeqCst);
        }
    }
    let done = Done;
    // If the thread does not start, `done` is dropped with its work.
    let _ = thread::Builder::new()
        .name("ferrum-disk".into())
        .spawn(move || {
            let _done = done;
            let disk = Arc::new(whole());
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(disk);
        });
}

/// Forget it after a while, so that it takes no memory for the rest of the day.
pub(super) fn forget_later() {
    static OPEN: Mutex<u64> = Mutex::new(0);
    const KEEP: Duration = Duration::from_secs(5 * 60);
    let turn = {
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        *open += 1;
        *open
    };
    let _ = thread::Builder::new()
        .name("ferrum-forget".into())
        .spawn(move || {
            thread::sleep(KEEP);
            if *OPEN.lock().unwrap_or_else(|e| e.into_inner()) == turn {
                LAST.lock().unwrap_or_else(|e| e.into_inner()).take();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{Query, Since};
    use ferrum::kinds::Group;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn a_disk_is_read_once_without_packages_links_and_hidden_folders() {
        let name = format!("ferrum-disk-{}", std::process::id());
        let root = std::env::temp_dir().canonicalize().unwrap().join(name);
        for folder in ["a/b/c", "Library/x", ".git", "Tool.app/Contents", "v1.2"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in [
            "Plan.pdf",
            "a/plan b.txt",
            "a/b/c/Résumé.pdf",
            "Library/x/plan.pdf",
            ".git/plan.pdf",
            "Tool.app/Contents/plan.pdf",
            "v1.2/my plan.pdf",
        ] {
            fs::write(root.join(file), "").unwrap();
        }
        symlink("..", root.join("a/loop")).unwrap();
        let old = File::options()
            .write(true)
            .open(root.join("v1.2/my plan.pdf"))
            .unwrap();
        old.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(9))
            .unwrap();
        let out = root.join("Library");
        let disk = read(vec![root.clone()], &|path: &Path| path == out);
        let find = |query: Query| -> Vec<String> {
            let wanted = Wanted::new(&query);
            let (found, _) = disk.find(&wanted, 99, &mut || false).unwrap();
            let paths = found.iter().map(|path| {
                let path = path.strip_prefix(&root).unwrap();
                path.to_str().unwrap().to_owned()
            });
            paths.collect()
        };
        let mut plans = find("PLAN".into());
        // Names that start with it come first.
        assert_eq!(plans.pop().unwrap(), "v1.2/my plan.pdf");
        plans.sort();
        assert_eq!(plans, ["Plan.pdf", "a/plan b.txt"]);
        assert_eq!(find("resume .pdf".into()), ["a/b/c/Résumé.pdf"]);
        assert_eq!(find("loop".into()), ["a/loop"]);
        let kind = |group| Query {
            group: Some(group),
            ..Query::default()
        };
        assert_eq!(find(kind(Group::Apps)), ["Tool.app"]);
        // Folders that are left out are still there themselves.
        assert_eq!(find(kind(Group::Folders)).len(), 5);
        let recent = Query {
            since: Some(Since::Today),
            ..kind(Group::Pdfs)
        };
        assert_eq!(find(recent).len(), 2);
        let wanted = Wanted::new(&"plan".into());
        let (one, cut) = disk.find(&wanted, 1, &mut || false).unwrap();
        assert!(one.len() == 1 && cut);
        assert!(disk.find(&wanted, 1, &mut || true).is_none());
        assert_eq!((disk.skipped, disk.len()), (0, 11));
        fs::remove_dir_all(root).unwrap();
    }
}
