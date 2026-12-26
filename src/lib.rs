#[cfg(target_os = "macos")]
pub mod operations;
use std::os::unix::fs::MetadataExt;
use std::{borrow::Cow, ffi::OsString, fs, io, path::PathBuf};

pub mod kinds;
pub mod matching;
pub mod order;
pub mod packages;
mod read;
mod scan;
pub mod unfinished;
use order::{Column, Order};
#[cfg(target_os = "macos")]
pub use read::in_open_folder;
pub use read::{describe, FileKind, Item};
pub use scan::BackgroundBrowser;
use scan::Scan;

#[derive(Debug)]
pub struct Entry {
    pub name: OsString,
    pub kind: FileKind,
    pub inode: u64,
    pub package: bool,
    /// Bytes in a file. None for anything else, and until it is known.
    pub size: Option<u64>,
    /// Nanoseconds since 1970. None until it is known.
    pub modified: Option<i64>,
    pub created: Option<i64>,
    /// When it came into this folder. Some volumes do not say.
    pub added: Option<i64>,
}

impl Entry {
    /// The kind in words, such as "Image" or "Folder".
    pub fn label(&self) -> Cow<'static, str> {
        kinds::describe(self.kind, self.package, &self.name)
    }
}

pub struct Browser {
    pub directory_id: (u64, u64),
    path: PathBuf,
    entries: Vec<Entry>,
    hidden: bool,
    order: Order,
    /// Sizes and dates are known.
    detailed: bool,
}

/// A folder with more items than this shows names before sizes and dates.
const LARGE: usize = 2_048;

fn shown(folder: &std::path::Path, hidden: bool) -> impl Fn(&std::ffi::OsStr) -> bool {
    let unfinished = unfinished::Names::within(folder);
    move |name| (hidden || !name.as_encoded_bytes().starts_with(b".")) && !unfinished.contain(name)
}

impl Browser {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        Self::scan(path.canonicalize()?, false)
    }

    fn scan(path: PathBuf, hidden: bool) -> io::Result<Self> {
        #[cfg(feature = "benchmark")]
        let scan_start = std::time::Instant::now();
        let directory = fs::symlink_metadata(&path)?;
        if !directory.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let order = order::of(&path);
        // Sorting by size or date has to wait for them.
        let needed = !matches!(order.column, Column::Name | Column::Kind);
        let details = read::details(&path, shown(&path, hidden), |count| {
            needed || count <= LARGE
        })?;
        let detailed = details.is_some();
        let items = match details {
            Some(items) => items,
            None => read::names(&path, shown(&path, hidden))?,
        };
        let mut entries: Vec<_> = items
            .into_iter()
            .map(|item| Entry {
                package: item.kind.is_dir() && packages::is_package(&path.join(&item.name)),
                name: item.name,
                kind: item.kind,
                inode: item.inode,
                size: item.size,
                modified: item.modified,
                created: item.created,
                added: item.added,
            })
            .collect();
        #[cfg(feature = "benchmark")]
        let sort_start = std::time::Instant::now();
        order::sort(&mut entries, order);
        #[cfg(feature = "benchmark")]
        if std::env::var_os("FERRUM_BENCH").is_some() {
            let end = std::time::Instant::now();
            eprintln!(
                "entries={} scan_and_sort_ms={:.3} sort_ms={:.3}",
                entries.len(),
                (end - scan_start).as_secs_f64() * 1000.,
                (end - sort_start).as_secs_f64() * 1000.
            );
        }
        let after = fs::symlink_metadata(&path)?;
        if (after.dev(), after.ino()) != (directory.dev(), directory.ino()) {
            return Err(io::Error::other(
                "Folder changed while reading. Reload to try again.",
            ));
        }
        Ok(Self {
            directory_id: (directory.dev(), directory.ino()),
            path,
            entries,
            hidden,
            order,
            detailed,
        })
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// How this listing was sorted.
    pub fn order(&self) -> Order {
        self.order
    }

    /// False while a large folder shows names only. `BackgroundBrowser` adds the
    /// sizes and dates later.
    pub fn detailed(&self) -> bool {
        self.detailed
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn navigate(&mut self, command: &str) -> io::Result<()> {
        *self = self.plan(command)?.run()?;
        Ok(())
    }

    fn plan(&self, command: &str) -> io::Result<Scan> {
        let mut hidden = self.hidden;
        let mut path = self.path.clone();
        match command {
            ".." => {
                path.pop();
            }
            "h" => hidden = !hidden,
            "r" => (),
            number => {
                let entry = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| self.entries.get(i))
                    .filter(|e| e.kind.is_dir())
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidInput, "Выберите номер папки")
                    })?;
                path.push(&entry.name);
                return Ok(Scan::Enter(path, hidden));
            }
        }
        Ok(Scan::List(path, hidden))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn fixture(label: &str) -> io::Result<PathBuf> {
        let root = std::env::temp_dir().join(format!("ferrum-{label}-{}", std::process::id()));
        fs::create_dir(&root)?;
        Ok(root)
    }

    #[test]
    fn lists_only_immediate_children_and_preserves_native_names() -> io::Result<()> {
        let root = fixture("names")?;
        let child = root.join("  папка 🦀  ");
        fs::create_dir(&child)?;
        fs::write(child.join("nested"), "contents")?;

        let mut browser = Browser::open(root.clone())?;
        let entries = browser.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, child.file_name().unwrap());
        assert!(entries[0].kind.is_dir());

        browser.navigate("1")?;
        assert_eq!(browser.path(), child.canonicalize()?);
        assert_eq!(browser.entries().len(), 1);
        assert_eq!(browser.entries()[0].name, "nested");
        fs::remove_dir_all(root)
    }

    // macOS filesystems can reject filenames containing invalid UTF-8.
    #[cfg(target_os = "linux")]
    #[test]
    fn round_trips_non_utf8_names() -> io::Result<()> {
        use std::os::unix::ffi::OsStringExt;

        let root = fixture("bytes")?;
        let name = OsString::from_vec(vec![b'a', 0xff]);
        fs::create_dir(root.join(&name))?;
        let mut browser = Browser::open(root.clone())?;
        assert_eq!(browser.entries()[0].name, name);
        browser.navigate("1")?;
        assert_eq!(browser.path(), root.canonicalize()?.join(name));
        fs::remove_dir_all(root)
    }

    #[test]
    fn failed_toggle_preserves_state_until_refresh_succeeds() -> io::Result<()> {
        let root = fixture("recovery")?;
        let child = root.join("child");
        fs::create_dir(&child)?;
        fs::write(child.join(".before"), "")?;
        let mut browser = Browser::open(child.clone())?;
        browser.navigate("h")?;
        let path = browser.path().to_owned();
        fs::rename(&child, root.join("moved"))?;

        let error = browser.navigate("h").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(browser.path(), path);
        assert!(browser.hidden);
        assert_eq!(browser.entries().len(), 1);
        assert_eq!(browser.entries()[0].name, ".before");

        fs::create_dir(&child)?;
        fs::write(child.join(".after"), "")?;
        browser.navigate("r")?;
        assert_eq!(browser.entries().len(), 1);
        assert_eq!(browser.entries()[0].name, ".after");
        fs::remove_dir_all(root)
    }

    #[test]
    fn rejects_cached_directory_replaced_by_symlink() -> io::Result<()> {
        let root = fixture("replacement")?;
        let child = root.join("child");
        fs::create_dir(&child)?;
        let mut browser = Browser::open(root.clone())?;
        fs::rename(&child, root.join("moved"))?;
        symlink("moved", &child)?;

        let error = browser.navigate("1").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(browser.path(), root.canonicalize()?);
        assert_eq!(browser.entries().len(), 1);
        assert_eq!(browser.entries()[0].name, "child");
        assert!(browser.entries()[0].kind.is_dir());

        browser.navigate("r")?;
        assert_eq!(browser.entries().len(), 2);
        assert!(browser.entries()[1].kind.is_symlink());
        fs::remove_dir_all(root)
    }

    #[test]
    fn browse_fixture() -> io::Result<()> {
        let root = fixture("browse")?;
        fs::create_dir(root.join("z"))?;
        fs::write(root.join("a"), "")?;
        fs::write(root.join(".hidden"), "")?;
        symlink("z", root.join("link"))?;
        let mut b = Browser::open(root.clone())?;
        let names: Vec<_> = b
            .entries()
            .iter()
            .map(|e| e.name.to_str().unwrap())
            .collect();
        assert_eq!(names, ["z", "a", "link"]);
        for cmd in ["0", "2", "3", "99", "bad"] {
            assert!(b.navigate(cmd).is_err());
        }
        b.navigate("1")?;
        assert!(b.entries().is_empty());
        b.navigate("..")?;
        b.navigate("h")?;
        assert_eq!(b.entries().len(), 4);
        fs::remove_dir(root.join("z"))?;
        assert!(b.navigate("1").is_err());
        assert_eq!(b.path(), root.canonicalize()?);
        assert_eq!(b.entries().len(), 4);
        b.navigate("r")?;
        assert_eq!(b.entries().len(), 3);
        fs::remove_dir_all(root)
    }

    #[test]
    fn parent_at_root_stays_at_root() -> io::Result<()> {
        let mut b = Browser::open("/".into())?;
        b.navigate("..")?;
        assert_eq!(b.path(), std::path::Path::new("/"));
        Ok(())
    }
}
