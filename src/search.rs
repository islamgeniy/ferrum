//! A search owns one in-memory index. Only the worker touches the filesystem.
use ferrum::{
    order,
    unfinished::{fold, Names},
    FileKind,
};
use rustix::fs::{statat, AtFlags, Dir, FileType};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::File,
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

pub(super) const INTERVAL: Duration = Duration::from_millis(1500);

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Hit {
    pub path: PathBuf, // relative to the opted-in folder
    pub kind: FileKind,
    pub package: bool,
    pub inode: u64,
    /// When its folder was last read. None if the volume does not say.
    pub modified: Option<i64>,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Results {
    pub hits: Vec<Hit>,
    pub indexed: usize,
    pub skipped: usize,
}

struct Item {
    name: OsString,
    folded: String,
    package: bool,
    kind: FileKind,
    inode: u64,
    modified: Option<i64>,
}

/// Case and the way accents are stored make no difference.
fn folded(name: &OsStr) -> String {
    fold(Path::new(name)).to_string_lossy().into_owned()
}

/// Names and kinds without dates, for volumes that only describe one item at a
/// time. Asking for every date there would take too long.
fn plain(
    file: &File,
    keep: impl Fn(&OsStr) -> bool,
    closed: &impl Fn() -> bool,
) -> io::Result<Vec<ferrum::Item>> {
    let mut items = Vec::new();
    for entry in Dir::read_from(file)? {
        if closed() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let entry = entry?;
        let bytes = entry.file_name().to_bytes();
        let name = OsStr::from_bytes(bytes);
        if bytes == b"." || bytes == b".." || !keep(name) {
            continue;
        }
        let kind = match entry.file_type() {
            FileType::Unknown => {
                let stat = statat(file, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW)?;
                FileType::from_raw_mode(stat.st_mode)
            }
            kind => kind,
        };
        items.push(ferrum::Item {
            name: name.to_owned(),
            kind: match kind {
                FileType::Directory => FileKind::Directory,
                FileType::Symlink => FileKind::Symlink,
                FileType::RegularFile => FileKind::File,
                _ => FileKind::Other,
            },
            inode: entry.ino(),
            size: None,
            modified: None,
        });
    }
    Ok(items)
}

#[derive(PartialEq, Eq)]
struct Stamp {
    id: (u64, u64),
    modified: (i64, i64),
    changed: (i64, i64),
    /// Left out while a copy or move is writing them. The folder itself does not
    /// change again when that ends, so they are part of its stamp.
    unfinished: Names,
}

struct Listing {
    stamp: Stamp,
    items: Vec<Item>,
    children: Vec<OsString>,
}

struct Index {
    root: PathBuf,
    id: (u64, u64),
    hidden: bool,
    folders: BTreeMap<PathBuf, Listing>,
    skipped: usize,
}

impl Index {
    fn read(
        &self,
        parent: &Path,
        file: File,
        stamp: Stamp,
        closed: &impl Fn() -> bool,
    ) -> io::Result<Listing> {
        let keep = |name: &OsStr| {
            (self.hidden || !name.as_bytes().starts_with(b".")) && !stamp.unfinished.contain(name)
        };
        let found = match ferrum::in_open_folder(&file, parent, keep, |_| !closed())? {
            Some(items) => items.ok_or(io::ErrorKind::Interrupted)?,
            None => plain(&file, keep, closed)?,
        };
        let mut items = Vec::with_capacity(found.len());
        let mut children = Vec::new();
        for item in found {
            let package =
                item.kind.is_dir() && ferrum::packages::is_package(&parent.join(&item.name));
            if item.kind.is_dir() && !package {
                children.push(item.name.clone());
            }
            items.push(Item {
                package,
                folded: folded(&item.name),
                name: item.name,
                kind: item.kind,
                inode: item.inode,
                modified: item.modified,
            });
        }
        items.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(Listing {
            stamp,
            items,
            children,
        })
    }

    fn folder(
        &mut self,
        relative: &Path,
        closed: &impl Fn() -> bool,
    ) -> io::Result<(Listing, bool)> {
        // Refuse a link substituted for *any* component since the parent scan.
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY)
            .open(self.root.join(relative))?;
        let meta = file.metadata()?;
        let stamp = Stamp {
            id: (meta.dev(), meta.ino()),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
            unfinished: Names::within(&self.root.join(relative)),
        };
        if relative.as_os_str().is_empty() && self.id != stamp.id {
            return Err(io::Error::other(
                "Folder changed. Reload it before searching again.",
            ));
        }
        if let Some(old) = self
            .folders
            .remove(relative)
            .filter(|old| old.stamp == stamp)
        {
            return Ok((old, false));
        }
        self.read(&self.root.join(relative), file, stamp, closed)
            .map(|listing| (listing, true))
    }

    fn refresh(&mut self, closed: &impl Fn() -> bool) -> io::Result<bool> {
        let mut pending = vec![PathBuf::new()];
        let mut next = BTreeMap::new();
        let mut skipped = 0;
        let mut changed = false;
        while let Some(relative) = pending.pop() {
            if closed() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match self.folder(&relative, closed) {
                Ok((listing, fresh)) => {
                    changed |= fresh;
                    pending.extend(listing.children.iter().map(|name| relative.join(name)));
                    next.insert(relative, listing);
                }
                Err(e) if relative.as_os_str().is_empty() => {
                    self.folders.clear();
                    return Err(e);
                }
                Err(_) => skipped += 1,
            }
        }
        // Unvisited cache entries belong to subtrees that disappeared.
        changed |= !self.folders.is_empty() || self.skipped != skipped;
        self.skipped = skipped;
        self.folders = next;
        Ok(changed)
    }

    /// The best matches first: names that start with the text, then the nearest
    /// folder. Items with the same name start with the newest.
    fn find(&self, query: &str) -> Results {
        let needle = folded(OsStr::new(query));
        let mut found = Vec::new();
        let mut indexed = 0;
        for (parent, listing) in &self.folders {
            indexed += listing.items.len();
            let depth = parent.components().count();
            let matching = listing.items.iter();
            let matching = matching.filter(|item| item.folded.contains(&needle));
            found.extend(matching.map(|item| (parent, depth, item)));
        }
        let names: Vec<_> = found
            .iter()
            .map(|(.., item)| item.name.as_os_str())
            .collect();
        let places = order::places(&names);
        let mut rows: Vec<_> = (0..found.len()).collect();
        // Folders are in the order of their paths, which decides the rest.
        rows.sort_by_key(|&row| {
            let (_, depth, item) = found[row];
            let inside = !item.folded.starts_with(&needle);
            (inside, depth, places[row], Reverse(item.modified))
        });
        let hits = rows.into_iter().map(|row| {
            let (parent, _, item) = found[row];
            Hit {
                path: parent.join(&item.name),
                kind: item.kind,
                package: item.package,
                inode: item.inode,
                modified: item.modified,
            }
        });
        Results {
            hits: hits.collect(),
            indexed,
            skipped: self.skipped,
        }
    }
}

pub(super) type Update = (String, io::Result<Results>);

pub(super) fn start(
    root: PathBuf,
    id: (u64, u64),
    hidden: bool,
    interval: Duration,
    updates: async_channel::Sender<Update>,
) -> io::Result<Sender<String>> {
    let (send, requests) = mpsc::channel::<String>();
    thread::Builder::new()
        .name("ferrum-search".into())
        .spawn(move || {
            let mut index = Index {
                root,
                id,
                hidden,
                folders: BTreeMap::new(),
                skipped: 0,
            };
            let mut query = String::new();
            let mut due = Instant::now();
            loop {
                let timeout = due.saturating_duration_since(Instant::now());
                let incoming = if query.is_empty() {
                    requests.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    requests.recv_timeout(timeout)
                };
                let requested = match incoming {
                    Ok(text) => {
                        query = text;
                        true
                    }
                    Err(RecvTimeoutError::Timeout) => false,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                if query.is_empty() {
                    continue;
                }
                let changed = if Instant::now() >= due || index.folders.is_empty() {
                    let result = index.refresh(&|| updates.is_closed());
                    due = Instant::now() + interval;
                    result
                } else {
                    Ok(false)
                };
                if updates.is_closed() {
                    break;
                }
                // Coalesce keystrokes that arrived while indexing.
                if let Some(latest) = requests.try_iter().last() {
                    query = latest;
                } else if !requested && matches!(changed, Ok(false)) {
                    continue;
                }
                if query.is_empty() {
                    continue;
                }
                let result = changed.map(|_| index.find(&query));
                if updates.force_send((query.clone(), result)).is_err() {
                    break;
                }
            }
        })?;
    Ok(send)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum::BackgroundBrowser;
    use std::{fs, os::unix::fs::symlink};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(label: &str) -> io::Result<Self> {
            let path =
                std::env::temp_dir().join(format!("ferrum-search-{label}-{}", std::process::id()));
            fs::create_dir(&path)?;
            Ok(Self(path.canonicalize()?))
        }
        fn index(&self, hidden: bool) -> io::Result<Index> {
            let meta = self.0.metadata()?;
            Ok(Index {
                root: self.0.clone(),
                id: (meta.dev(), meta.ino()),
                hidden,
                folders: BTreeMap::new(),
                skipped: 0,
            })
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn search_stops_at_package_boundaries_until_explicitly_opened() -> io::Result<()> {
        let root = Fixture::new("package")?;
        fs::create_dir_all(root.0.join("Editor.app/Contents"))?;
        fs::write(root.0.join("Editor.app/Contents/private.txt"), "")?;
        let mut index = root.index(true)?;
        index.refresh(&|| false)?;
        assert!(index.find("editor").hits[0].package);
        assert!(index.find("private").hits.is_empty());
        let package = Fixture(root.0.join("Editor.app"));
        let mut inside = package.index(false)?;
        inside.refresh(&|| false)?;
        assert_eq!(inside.find("private").hits.len(), 1);
        Ok(())
    }

    #[test]
    fn matches_native_names_without_following_links_or_hidden_subtrees() -> io::Result<()> {
        let root = Fixture::new("scope")?;
        for folder in ["one", "two", ".secret"] {
            fs::create_dir(root.0.join(folder))?;
            fs::write(root.0.join(folder).join("Проект 42.txt"), "")?;
        }
        symlink("one", root.0.join("alias"))?;
        symlink("..", root.0.join("one/loop"))?;
        fs::write(root.0.join(".Проект"), "")?;
        let mut index = root.index(false)?;
        assert!(index.refresh(&|| false)?);
        assert!(!index.refresh(&|| false)?);
        let found = index.find("ОЕкТ");
        assert_eq!(found.hits.len(), 2);
        // The same name in both folders. The newer file is first.
        assert_eq!(found.hits[0].path, Path::new("two/Проект 42.txt"));
        assert_eq!(found.hits[1].path, Path::new("one/Проект 42.txt"));
        assert_eq!(index.find("alias").hits[0].kind, FileKind::Symlink);
        assert_eq!(index.find("one").hits.len(), 1);
        let mut all = root.index(true)?;
        all.refresh(&|| false)?;
        assert_eq!(all.find("проект").hits.len(), 4);
        Ok(())
    }

    #[test]
    fn the_best_matches_come_first() -> io::Result<()> {
        let root = Fixture::new("rank")?;
        let day = Duration::from_secs(86_400);
        for folder in ["deep/er", "new", "old"] {
            fs::create_dir_all(root.0.join(folder))?;
        }
        for (path, days) in [
            ("deep/er/note.txt", 9),
            ("my note.txt", 9),
            ("note 10.txt", 1),
            ("note 2.txt", 1),
            ("old/note.txt", 2),
            ("new/note.txt", 5),
            ("new/a note.txt", 9),
        ] {
            let file = File::create(root.0.join(path))?;
            file.set_modified(std::time::UNIX_EPOCH + day * days)?;
        }
        let mut index = root.index(false)?;
        index.refresh(&|| false)?;
        let found = index.find("NOTE").hits;
        let paths: Vec<_> = found.iter().map(|hit| hit.path.to_str().unwrap()).collect();
        assert_eq!(
            paths,
            [
                "note 2.txt",
                "note 10.txt",
                "new/note.txt",
                "old/note.txt",
                "deep/er/note.txt",
                "my note.txt",
                "new/a note.txt",
            ]
        );
        assert_eq!(found[2].modified, Some(5 * 86_400 * 1_000_000_000));
        Ok(())
    }

    #[test]
    fn accents_and_kana_match_however_they_are_stored() -> io::Result<()> {
        let root = Fixture::new("accents")?;
        for name in ["Cafe\u{301} menu", "Résumé", "か\u{3099}くせい", "東京.txt"] {
            fs::write(root.0.join(name), "")?;
        }
        let mut index = root.index(false)?;
        index.refresh(&|| false)?;
        for query in ["CAFÉ", "re\u{301}sume\u{301}", "がく", "東京"] {
            assert_eq!(index.find(query).hits.len(), 1, "{query}");
        }
        Ok(())
    }

    #[test]
    fn both_ways_of_reading_find_the_same_items() -> io::Result<()> {
        let root = Fixture::new("plain")?;
        fs::create_dir(root.0.join("folder"))?;
        fs::write(root.0.join("file"), "")?;
        fs::write(root.0.join(".hidden"), "")?;
        symlink("file", root.0.join("link"))?;
        let shown = |name: &OsStr| !name.as_bytes().starts_with(b".");
        let sorted = |mut items: Vec<ferrum::Item>| {
            items.sort_by(|a, b| a.name.cmp(&b.name));
            let items = items.into_iter();
            items.map(|i| (i.name, i.kind, i.inode)).collect::<Vec<_>>()
        };
        let slow = plain(&File::open(&root.0)?, shown, &|| false)?;
        let quick = ferrum::in_open_folder(&File::open(&root.0)?, &root.0, shown, |_| true)?;
        let slow = sorted(slow);
        assert_eq!(slow.len(), 3);
        assert_eq!(slow, sorted(quick.unwrap().unwrap()));
        Ok(())
    }

    #[test]
    fn refuses_redirected_and_replaced_roots_and_recovers() -> io::Result<()> {
        let parent = Fixture::new("identity")?;
        let root = parent.0.join("scope");
        let saved = parent.0.join("saved");
        fs::create_dir(&root)?;
        fs::write(root.join("before"), "")?;
        let mut index = parent.index(false)?;
        index.root = root.clone();
        index.id.1 = root.metadata()?.ino();
        index.refresh(&|| false)?;
        fs::rename(&root, &saved)?;
        symlink(&saved, &root)?;
        assert!(index.refresh(&|| false).is_err());
        assert!(index.find("before").hits.is_empty());
        fs::remove_file(&root)?;
        fs::create_dir(&root)?;
        assert!(index.refresh(&|| false).is_err());
        fs::remove_dir(&root)?;
        fs::rename(&saved, &root)?;
        assert!(index.refresh(&|| false)?);
        assert_eq!(index.find("before").hits.len(), 1);
        assert_eq!(
            index.refresh(&|| true).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        Ok(())
    }

    #[test]
    fn worker_follows_renames_moves_and_deletes_without_resubmitting() -> io::Result<()> {
        let root = Fixture::new("live")?;
        let index = root.index(false)?;
        fs::create_dir(root.0.join("a"))?;
        fs::write(root.0.join("a/first-note"), "")?;
        let (updates, rx) = async_channel::bounded(1);
        let send = start(
            index.root,
            index.id,
            false,
            Duration::from_millis(30),
            updates,
        )?;
        let wait = |q: &str, paths: &[&str]| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok((query, result)) = rx.try_recv() {
                    let hits = result.unwrap().hits;
                    if q == query
                        && hits
                            .iter()
                            .map(|hit| hit.path.as_path())
                            .eq(paths.iter().map(Path::new))
                    {
                        return;
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("no update for {q} with {paths:?}");
        };
        send.send("first".into()).unwrap();
        send.send("NOTE".into()).unwrap();
        wait("NOTE", &["a/first-note"]);
        fs::rename(root.0.join("a/first-note"), root.0.join("a/next-note"))?;
        wait("NOTE", &["a/next-note"]);
        fs::rename(root.0.join("a"), root.0.join("b"))?;
        wait("NOTE", &["b/next-note"]);
        fs::remove_file(root.0.join("b/next-note"))?;
        wait("NOTE", &[]);
        fs::write(root.0.join("new-note"), "")?;
        wait("NOTE", &["new-note"]);
        drop(send);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !rx.is_closed() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(rx.is_closed());
        Ok(())
    }

    #[test]
    fn reveal_checks_scope_and_identity_before_replacing_the_listing() -> io::Result<()> {
        let root = Fixture::new("reveal")?;
        fs::create_dir(root.0.join("folder"))?;
        let file = root.0.join("folder/report");
        fs::write(&file, "old")?;
        let mut index = root.index(false)?;
        index.refresh(&|| false)?;
        let hit = index.find("report").hits.pop().unwrap();
        let (wake, events) = mpsc::channel();
        let mut browser = BackgroundBrowser::open_with_notify(root.0.clone(), move || {
            let _ = wake.send(());
        })?;
        let accept = |browser: &mut BackgroundBrowser| {
            events.recv_timeout(Duration::from_secs(3)).unwrap();
            browser.poll().unwrap()
        };
        accept(&mut browser)?;
        for invalid in ["/", "../report", ".hidden/report", ""] {
            assert!(browser.reveal(Path::new(invalid), hit.inode).is_err());
        }
        let saved = root.0.join("saved");
        fs::rename(&file, &saved)?;
        fs::write(&file, "replacement")?;
        browser.reveal(&hit.path, hit.inode)?;
        assert!(accept(&mut browser).is_err());
        assert_eq!(browser.current().unwrap().path(), root.0);
        fs::remove_file(&file)?;
        fs::rename(&saved, &file)?;
        browser.reveal(&hit.path, hit.inode)?;
        accept(&mut browser)?;
        assert_eq!(browser.current().unwrap().path(), root.0.join("folder"));
        Ok(())
    }

    #[test]
    fn a_finished_copy_appears_although_its_folder_did_not_change_again() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-search-copy-{}", std::process::id()));
        fs::create_dir(&root)?;
        let meta = root.metadata()?;
        let mut index = Index {
            root: root.clone(),
            id: (meta.dev(), meta.ino()),
            hidden: false,
            folders: BTreeMap::new(),
            skipped: 0,
        };
        let copy = ferrum::unfinished::hide(&root.join("half.mov"));
        fs::write(root.join("half.mov"), "part")?;
        index.refresh(&|| false)?;
        assert!(index.find("half").hits.is_empty());
        drop(copy);
        assert!(index.refresh(&|| false)?);
        assert_eq!(index.find("half").hits.len(), 1);
        fs::remove_dir_all(root)
    }
}
