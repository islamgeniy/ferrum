//! Read the names, kinds, sizes and dates of everything in one folder.
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::fs::{DirEntryExt, MetadataExt},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    File,
    Directory,
    Symlink,
    Other,
}

impl FileKind {
    pub fn is_dir(self) -> bool {
        self == Self::Directory
    }

    pub fn is_file(self) -> bool {
        self == Self::File
    }

    pub fn is_symlink(self) -> bool {
        self == Self::Symlink
    }
}

impl From<fs::FileType> for FileKind {
    fn from(kind: fs::FileType) -> Self {
        if kind.is_dir() {
            Self::Directory
        } else if kind.is_symlink() {
            Self::Symlink
        } else if kind.is_file() {
            Self::File
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Item {
    pub name: OsString,
    pub kind: FileKind,
    pub inode: u64,
    /// None until it is known, and for anything but a file.
    pub size: Option<u64>,
    pub modified: Option<i64>,
}

/// Nanoseconds since 1970.
fn nanoseconds(seconds: i64, nanoseconds: i64) -> i64 {
    seconds
        .saturating_mul(1_000_000_000)
        .saturating_add(nanoseconds)
}

/// Links are described, never followed. An item that disappears is left out.
fn one(folder: &Path, name: OsString) -> io::Result<Option<Item>> {
    match fs::symlink_metadata(folder.join(&name)) {
        Ok(meta) => Ok(Some(Item {
            name,
            kind: meta.file_type().into(),
            inode: meta.ino(),
            size: meta.is_file().then(|| meta.size()),
            modified: Some(nanoseconds(meta.mtime(), meta.mtime_nsec())),
        })),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn one_by_one(
    folder: &Path,
    keep: impl Fn(&OsStr) -> bool,
    mut go_on: impl FnMut(usize) -> bool,
) -> io::Result<Option<Vec<Item>>> {
    let mut items = Vec::new();
    for entry in fs::read_dir(folder)? {
        if !go_on(items.len()) {
            return Ok(None);
        }
        let name = entry?.file_name();
        if keep(&name) {
            items.extend(one(folder, name)?);
        }
    }
    Ok(Some(items))
}

/// Read everything about the items in a folder. `go_on` gets the number read so
/// far, now and then. None if it said to stop.
pub(crate) fn details(
    folder: &Path,
    keep: impl Fn(&OsStr) -> bool,
    mut go_on: impl FnMut(usize) -> bool,
) -> io::Result<Option<Vec<Item>>> {
    #[cfg(target_os = "macos")]
    if let Some(items) = in_open_folder(&fs::File::open(folder)?, folder, &keep, &mut go_on)? {
        return Ok(items);
    }
    one_by_one(folder, keep, go_on)
}

/// The same for a folder that is already open, so that nothing can take its place
/// on the way. The outer None means that this volume only answers one item at a
/// time, as some network volumes do.
#[cfg(target_os = "macos")]
pub fn in_open_folder(
    directory: &fs::File,
    folder: &Path,
    keep: impl Fn(&OsStr) -> bool,
    go_on: impl FnMut(usize) -> bool,
) -> io::Result<Option<Option<Vec<Item>>>> {
    match bulk::read(directory, folder, keep, go_on) {
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS)
            ) =>
        {
            Ok(None)
        }
        result => result.map(Some),
    }
}

/// Read only what the folder itself stores: names, kinds and inodes. In a large
/// folder this takes a fraction of the time that sizes and dates need.
pub(crate) fn names(folder: &Path, keep: impl Fn(&OsStr) -> bool) -> io::Result<Vec<Item>> {
    let mut items = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        if keep(&name) {
            items.push(Item {
                name,
                kind: entry.file_type()?.into(),
                inode: entry.ino(),
                size: None,
                modified: None,
            });
        }
    }
    Ok(items)
}

#[cfg(target_os = "macos")]
mod bulk {
    //! One system call describes hundreds of items. Asking for each item takes
    //! more than twice as long in a large folder.
    use super::*;
    use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};

    const RETURNED: u32 = 0x8000_0000;
    const ERROR: u32 = 0x2000_0000;
    const NAME: u32 = 0x1;
    const KIND: u32 = 0x8;
    const MODIFIED: u32 = 0x400;
    const INODE: u32 = 0x200_0000;
    /// The length of a file, among the file attributes.
    const SIZE: u32 = 0x200;

    /// `struct attrlist` in <sys/attr.h>.
    #[repr(C)]
    struct Wanted {
        count: u16,
        reserved: u16,
        common: u32,
        volume: u32,
        directory: u32,
        file: u32,
        fork: u32,
    }

    /// Reads fields in order. Every read is checked against the end of the item.
    struct Fields<'a> {
        item: &'a [u8],
        at: usize,
    }

    impl Fields<'_> {
        fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
            let bytes = self
                .item
                .get(self.at..self.at + N)
                .ok_or(io::ErrorKind::InvalidData)?;
            self.at += N;
            Ok(bytes.try_into().unwrap())
        }

        fn u32(&mut self) -> io::Result<u32> {
            Ok(u32::from_ne_bytes(self.take()?))
        }

        fn i64(&mut self) -> io::Result<i64> {
            Ok(i64::from_ne_bytes(self.take()?))
        }

        /// A name is stored after the fields, at a distance from its own field.
        fn name(&mut self) -> io::Result<OsString> {
            let start = self.at;
            let offset = self.u32()? as i32;
            let length = self.u32()? as usize;
            let bytes = start
                .checked_add_signed(offset as isize)
                .and_then(|from| self.item.get(from..from.checked_add(length)?))
                .ok_or(io::ErrorKind::InvalidData)?;
            let bytes = bytes.strip_suffix(b"\0").unwrap_or(bytes);
            Ok(OsStr::from_bytes(bytes).to_owned())
        }
    }

    pub(super) fn read(
        directory: &fs::File,
        folder: &Path,
        keep: impl Fn(&OsStr) -> bool,
        mut go_on: impl FnMut(usize) -> bool,
    ) -> io::Result<Option<Vec<Item>>> {
        let mut wanted = Wanted {
            count: 5,
            reserved: 0,
            common: RETURNED | ERROR | NAME | KIND | MODIFIED | INODE,
            volume: 0,
            directory: 0,
            file: SIZE,
            fork: 0,
        };
        let mut items = Vec::new();
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            if !go_on(items.len()) {
                return Ok(None);
            }
            // SAFETY: The kernel reads one attrlist and writes at most
            // `buffer.len()` bytes into the buffer.
            let count = unsafe {
                libc::getattrlistbulk(
                    directory.as_raw_fd(),
                    (&raw mut wanted).cast(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    0,
                )
            };
            if count < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if count == 0 {
                return Ok(Some(items));
            }
            let mut rest = &buffer[..];
            for _ in 0..count {
                let length = Fields { item: rest, at: 0 }.u32()? as usize;
                let item = rest.get(..length).ok_or(io::ErrorKind::InvalidData)?;
                rest = &rest[length..];
                items.extend(parse(folder, item, &keep)?);
            }
        }
    }

    fn parse(
        folder: &Path,
        item: &[u8],
        keep: &impl Fn(&OsStr) -> bool,
    ) -> io::Result<Option<Item>> {
        let mut fields = Fields { item, at: 4 };
        // Which attributes follow. The kernel leaves out what it does not know.
        let common = fields.u32()?;
        let (_volume, _directory) = (fields.u32()?, fields.u32()?);
        let file = fields.u32()?;
        let _fork = fields.u32()?;
        let failed = common & ERROR != 0 && fields.u32()? != 0;
        if common & NAME == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let name = fields.name()?;
        if !keep(&name) {
            return Ok(None);
        }
        if failed || common & (KIND | MODIFIED | INODE) != KIND | MODIFIED | INODE {
            return one(folder, name);
        }
        // The values of `enum vtype` in <sys/vnode.h>.
        let kind = match fields.u32()? {
            1 => FileKind::File,
            2 => FileKind::Directory,
            5 => FileKind::Symlink,
            _ => FileKind::Other,
        };
        let modified = nanoseconds(fields.i64()?, fields.i64()?);
        let inode = u64::from_ne_bytes(fields.take()?);
        let size = if file & SIZE != 0 {
            Some(u64::from_ne_bytes(fields.take()?))
        } else {
            None
        };
        Ok(Some(Item {
            name,
            kind,
            inode,
            size: size.filter(|_| kind.is_file()),
            modified: Some(modified),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn sorted(mut items: Vec<Item>) -> Vec<Item> {
        items.sort_by(|a, b| a.name.cmp(&b.name));
        items
    }

    fn read(folder: &Path) -> io::Result<Vec<Item>> {
        Ok(sorted(details(folder, |_| true, |_| true)?.unwrap()))
    }

    fn slowly(folder: &Path) -> io::Result<Vec<Item>> {
        Ok(sorted(one_by_one(folder, |_| true, |_| true)?.unwrap()))
    }

    #[test]
    fn both_ways_of_reading_agree() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-read-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("folder"))?;
        fs::write(root.join("empty"), "")?;
        fs::write(root.join("Отчёт 🦀.txt"), vec![b'x'; 70_000])?;
        fs::write(root.join(".hidden"), "abc")?;
        symlink("missing target", root.join("link"))?;
        fs::write(root.join("n".repeat(255)), "long name")?;
        let old = fs::File::open(root.join("empty"))?;
        old.set_modified(std::time::UNIX_EPOCH + std::time::Duration::new(12, 345))?;

        let items = read(&root)?;
        assert_eq!(items, slowly(&root)?);
        assert_eq!(items.len(), 6);
        let find = |name: &str| items.iter().find(|i| i.name == name).unwrap();
        assert_eq!(find("Отчёт 🦀.txt").size, Some(70_000));
        assert_eq!(find("empty").modified, Some(12_000_000_345));
        assert!(find("link").kind.is_symlink() && find("folder").kind.is_dir());
        assert_eq!((find("folder").size, find("link").size), (None, None));

        let shown = |name: &OsStr| !name.as_encoded_bytes().starts_with(b".");
        assert_eq!(details(&root, shown, |_| true)?.unwrap().len(), 5);
        let quick = sorted(names(&root, |_| true)?);
        assert!(quick
            .iter()
            .all(|i| i.size.is_none() && i.modified.is_none()));
        let same = |a: &Item, b: &Item| (&a.name, a.kind, a.inode) == (&b.name, b.kind, b.inode);
        assert!(quick.iter().zip(&items).all(|(a, b)| same(a, b)));
        fs::remove_dir_all(root)
    }

    #[test]
    fn many_items_arrive_complete() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-read-many-{}", std::process::id()));
        fs::create_dir(&root)?;
        // Enough for several system calls.
        for i in 0..3_000 {
            fs::write(root.join(format!("a file with a longer name {i}")), "")?;
        }
        let items = read(&root)?;
        assert_eq!(items, slowly(&root)?);
        assert_eq!(items.len(), 3_000);
        // A newer request stops the work between two system calls.
        let mut calls = 0;
        let stopped = details(
            &root,
            |_| true,
            |_| {
                calls += 1;
                calls < 2
            },
        )?;
        assert_eq!((stopped, calls), (None, 2));
        fs::remove_dir_all(root)
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn system_folders_and_failures_match() {
        for folder in ["/", "/usr/bin", "/Applications", "/Volumes"] {
            let folder = Path::new(folder);
            let short = |items: Vec<Item>| -> Vec<_> {
                let items = items.into_iter();
                items.map(|i| (i.name, i.kind)).collect()
            };
            assert_eq!(
                short(read(folder).unwrap()),
                short(slowly(folder).unwrap()),
                "{folder:?}"
            );
        }
        let missing = read(Path::new("/no such folder")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        assert!(read(Path::new("/etc/hosts")).is_err());
    }
}
