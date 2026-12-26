//! macOS file operations. Run on a worker after the user confirms the request.
use objc2::rc::{autoreleasepool, Retained};
use objc2_foundation::{NSError, NSFileManager, NSString, NSURL};
use std::{
    ffi::CString,
    fs, io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub enum Operation {
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf, PathBuf),
    Copy(PathBuf, PathBuf),
    Move(PathBuf, PathBuf),
    Trash(PathBuf),
}

fn changed() -> io::Error {
    io::Error::other("Selection changed. Reload the folder and try again.")
}

fn parent_id(path: &Path) -> io::Result<(u64, u64)> {
    let parent = path.parent().ok_or_else(changed)?;
    let metadata = fs::symlink_metadata(parent)?;
    if !metadata.is_dir() || parent.canonicalize()? != parent {
        return Err(changed());
    }
    Ok((metadata.dev(), metadata.ino()))
}

impl Operation {
    /// The item this changes or copies. None if it creates one.
    pub fn source(&self) -> Option<&Path> {
        match self {
            Self::NewFile(_) | Self::NewFolder(_) => None,
            Self::Rename(from, _) | Self::Copy(from, _) | Self::Move(from, _) => Some(from),
            Self::Trash(path) => Some(path),
        }
    }

    /// Where an item will appear.
    pub fn target(&self) -> Option<&Path> {
        match self {
            Self::NewFile(path) | Self::NewFolder(path) => Some(path),
            Self::Rename(_, to) | Self::Copy(_, to) | Self::Move(_, to) => Some(to),
            Self::Trash(_) => None,
        }
    }

    pub fn run(self) -> io::Result<()> {
        self.execute(|_, _| Ok(()))
    }

    /// Recheck the selection after preflight and just before each mutation.
    /// These checks reduce, but cannot eliminate, races with other processes
    /// because Foundation operates on paths rather than open file handles.
    pub fn run_checked(
        self,
        directory_id: (u64, u64),
        source_inode: Option<u64>,
    ) -> io::Result<()> {
        self.run_checked_to(directory_id, source_inode, None)
    }

    /// Drops also carry the destination identity captured before confirmation.
    pub fn run_checked_to(
        self,
        directory_id: (u64, u64),
        source_inode: Option<u64>,
        expected_destination: Option<(u64, u64)>,
    ) -> io::Result<()> {
        let verify = self.verifier(directory_id, source_inode, expected_destination)?;
        self.execute(verify)
    }

    /// Everything that `run_checked_to` can find out without changing anything.
    /// Before several changes, check all of them this way.
    pub fn check_to(
        &self,
        directory_id: (u64, u64),
        source_inode: Option<u64>,
        expected_destination: Option<(u64, u64)>,
    ) -> io::Result<()> {
        self.verifier(directory_id, source_inode, expected_destination)
            .map(drop)?;
        match (self.source(), self.target()) {
            (Some(from), Some(to)) => {
                transfer(from, to, matches!(self, Self::Rename(..))).map(drop)
            }
            _ => Ok(()),
        }
    }

    /// Checks the identities now, and again whenever it is called.
    fn verifier(
        &self,
        directory_id: (u64, u64),
        source_inode: Option<u64>,
        expected_destination: Option<(u64, u64)>,
    ) -> io::Result<impl Fn(&Path, Option<&Path>) -> io::Result<()> + '_> {
        let (path, destination, creates) = match self {
            Self::NewFile(path) | Self::NewFolder(path) => (path, None, true),
            Self::Rename(path, to) | Self::Copy(path, to) | Self::Move(path, to) => {
                (path, Some(to), false)
            }
            Self::Trash(path) => (path, None, false),
        };
        if creates != source_inode.is_none() {
            return Err(changed());
        }
        let destination_id = destination.map(|p| parent_id(p)).transpose()?;
        if expected_destination.is_some() && destination_id != expected_destination {
            return Err(changed());
        }
        let verify = move |actual: &Path, target: Option<&Path>| {
            if actual != path
                || target != destination.map(PathBuf::as_path)
                || destination.map(|p| parent_id(p)).transpose()? != destination_id
                || parent_id(path)? != directory_id
            {
                return Err(changed());
            }
            if let Some(inode) = source_inode {
                let source = fs::symlink_metadata(path)?;
                if (source.dev(), source.ino()) != (directory_id.0, inode) {
                    return Err(changed());
                }
            }
            Ok(())
        };
        verify(path, destination.map(PathBuf::as_path))?;
        Ok(verify)
    }

    fn execute(&self, verify: impl Fn(&Path, Option<&Path>) -> io::Result<()>) -> io::Result<()> {
        autoreleasepool(|_| match self {
            Self::NewFile(path) | Self::NewFolder(path) => {
                let target = item(path)?;
                verify(&target, None)?;
                if matches!(self, Self::NewFile(_)) {
                    fs::File::create_new(target).map(drop)
                } else {
                    fs::create_dir(target)
                }
            }
            Self::Rename(from, to) | Self::Move(from, to) | Self::Copy(from, to) => {
                let (source, target) = transfer(from, to, matches!(self, Self::Rename(..)))?;
                if matches!(self, Self::Rename(..)) && source.parent() != target.parent() {
                    return Err(invalid("Rename must stay in the same folder"));
                }
                if !matches!(self, Self::Copy(..)) {
                    verify(&source, Some(&target))?;
                    match rename_exclusive(&source, &target) {
                        Err(error)
                            if matches!(self, Self::Move(..))
                                && error.raw_os_error() == Some(libc::EXDEV) => {}
                        result => return result,
                    }
                }
                // Foundation handles copies and cross-volume moves without
                // replacing existing items or following the last symlink.
                let manager = NSFileManager::defaultManager();
                let source_url = url(&source)?;
                let target_url = url(&target)?;
                verify(&source, Some(&target))?;
                if matches!(self, Self::Copy(..)) {
                    manager.copyItemAtURL_toURL_error(&source_url, &target_url)
                } else {
                    manager.moveItemAtURL_toURL_error(&source_url, &target_url)
                }
                .map_err(native_error)?;
                keep_spelling(&target);
                Ok(())
            }
            Self::Trash(path) => trash(path, |resolved| verify(resolved, None)).map(drop),
        })
    }
}

// Never fall back to permanent deletion if the volume has no Trash.
fn trash(path: &Path, verify: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<Option<PathBuf>> {
    let resolved = item(path)?;
    let source = url(&resolved)?;
    let mut result = None;
    let manager = NSFileManager::defaultManager();
    verify(&resolved)?;
    manager
        .trashItemAtURL_resultingItemURL_error(&source, Some(&mut result))
        .map_err(native_error)?;
    Ok(result.and_then(|url| url.to_file_path()))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

// Resolve the parent only. Following a final link could move its target to Trash.
fn item(path: &Path) -> io::Result<PathBuf> {
    let bytes = path.as_os_str().as_bytes();
    if !path.is_absolute()
        || bytes.contains(&0)
        || bytes.ends_with(b"/")
        || bytes.split(|b| *b == b'/').any(|c| c == b"." || c == b"..")
    {
        return Err(invalid("Expected a full path to a named item"));
    }
    let name = path.file_name().ok_or_else(|| invalid("Missing name"))?;
    Ok(path.parent().unwrap().canonicalize()?.join(name))
}

fn transfer(from: &Path, to: &Path, rename: bool) -> io::Result<(PathBuf, PathBuf)> {
    let from = item(from)?;
    let to = item(to)?;
    let source = fs::symlink_metadata(&from)?;
    match fs::symlink_metadata(&to) {
        // On a case-insensitive volume, a new spelling of the same name finds
        // the source itself. A separate hard link looks identical here, but
        // RENAME_EXCL still refuses to replace it.
        Ok(found)
            if rename
                && from != to
                && (found.dev(), found.ino()) == (source.dev(), source.ino()) => {}
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Destination already exists",
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if source.is_dir() {
        // Compare identities as well as resolving aliases: APFS names may differ
        // only by case or Unicode normalization.
        for parent in to.ancestors().skip(1) {
            let meta = fs::metadata(parent)?;
            if (meta.dev(), meta.ino()) == (source.dev(), source.ino()) {
                return Err(invalid("A folder cannot be placed inside itself"));
            }
        }
    }
    Ok((from, to))
}

/// Foundation takes accents apart in the name of a copy. Put them back. Both
/// spellings find the item on a Mac, so it is fine if this does not work.
fn keep_spelling(target: &Path) {
    let name = target.file_name().and_then(|name| name.to_str());
    if let Some(name) = name.filter(|name| !name.is_ascii()) {
        let apart = NSString::from_str(name).decomposedStringWithCanonicalMapping();
        let apart = apart.to_string();
        if apart != name {
            let _ = rename_exclusive(&target.with_file_name(apart), target);
        }
    }
}

fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: Both strings are NUL-terminated and live through the call.
    // RENAME_EXCL enforces no replacement even after the preflight check.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn url(path: &Path) -> io::Result<Retained<NSURL>> {
    NSURL::from_file_path(path).ok_or_else(|| invalid("Cannot represent this path as a file URL"))
}

fn native_error(error: Retained<NSError>) -> io::Error {
    use objc2_foundation::{
        NSCocoaErrorDomain, NSFileReadNoPermissionError, NSFileWriteNoPermissionError,
        NSFileWriteVolumeReadOnlyError, NSPOSIXErrorDomain,
    };
    let domain = error.domain();
    // SAFETY: These are the immutable Foundation domain constants.
    let (cocoa, posix) = unsafe { (NSCocoaErrorDomain, NSPOSIXErrorDomain) };
    if &*domain == posix {
        return io::Error::from_raw_os_error(error.code() as i32);
    }
    let code = error.code();
    let kind = if &*domain == cocoa
        && (code == NSFileReadNoPermissionError || code == NSFileWriteNoPermissionError)
    {
        io::ErrorKind::PermissionDenied
    } else if &*domain == cocoa && code == NSFileWriteVolumeReadOnlyError {
        io::ErrorKind::ReadOnlyFilesystem
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, error.localizedDescription().to_string())
}

#[cfg(test)]
mod tests {
    use super::{Operation::*, *};
    use std::os::unix::fs::{symlink, PermissionsExt};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(label: &str) -> io::Result<Self> {
            let path =
                std::env::temp_dir().join(format!("ferrum-ops-{label}-{}", std::process::id()));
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
    fn creates_renames_copies_and_moves_without_following_links() -> io::Result<()> {
        let root = Fixture::new("tree")?;
        let src = root.0.join(" папка ");
        let dst = root.0.join("copy");
        NewFolder(src.clone()).run()?;
        NewFile(src.join("file")).run()?;
        fs::write(src.join("file"), b"contents")?;
        fs::set_permissions(src.join("file"), fs::Permissions::from_mode(0o751))?;
        Rename(src.join("file"), src.join(".hidden")).run()?;
        let original = fs::metadata(src.join(".hidden"))?;
        symlink(".hidden", src.join("link"))?;
        symlink("missing", src.join("broken"))?;
        Copy(src.clone(), dst.clone()).run()?;
        assert_eq!(fs::read(dst.join(".hidden"))?, b"contents");
        let copied = fs::metadata(dst.join(".hidden"))?;
        assert_eq!(copied.mode(), original.mode());
        assert_eq!(copied.mtime(), original.mtime());
        assert_eq!(fs::read_link(dst.join("broken"))?, Path::new("missing"));
        Copy(src.join("link"), root.0.join("alias")).run()?;
        assert_eq!(fs::read_link(root.0.join("alias"))?, Path::new(".hidden"));
        Move(dst.join("link"), src.join("moved")).run()?;
        assert_eq!(fs::read_link(src.join("moved"))?, Path::new(".hidden"));
        Move(dst.clone(), src.join("sub")).run()?;
        assert!(!dst.exists());
        assert_eq!(fs::read(src.join("sub/.hidden"))?, b"contents");
        Ok(())
    }

    #[test]
    fn existing_files_and_dangling_links_block_every_write() -> io::Result<()> {
        let root = Fixture::new("conflict")?;
        let source = root.0.join("source");
        let occupied = root.0.join("occupied");
        let broken = root.0.join("broken");
        fs::write(&source, "source")?;
        fs::write(&occupied, "keep")?;
        symlink("missing", &broken)?;
        for target in [&occupied, &broken] {
            for operation in [
                NewFile(target.clone()),
                NewFolder(target.clone()),
                Rename(source.clone(), target.clone()),
                Move(source.clone(), target.clone()),
                Copy(source.clone(), target.clone()),
            ] {
                assert_eq!(
                    operation.run().unwrap_err().kind(),
                    io::ErrorKind::AlreadyExists
                );
            }
            assert!(rename_exclusive(&source, target).is_err());
        }
        assert_eq!(fs::read(&source)?, b"source");
        assert_eq!(fs::read(&occupied)?, b"keep");
        assert_eq!(fs::read_link(&broken)?, Path::new("missing"));
        assert!(!root.0.join("missing").exists());
        Ok(())
    }

    #[test]
    fn rename_can_change_only_the_spelling_of_a_name() -> io::Result<()> {
        let root = Fixture::new("spelling")?;
        let root = root.0.canonicalize()?;
        let names = || -> io::Result<Vec<_>> {
            let mut names = fs::read_dir(&root)?
                .map(|e| e.map(|e| e.file_name()))
                .collect::<io::Result<Vec<_>>>()?;
            names.sort();
            Ok(names)
        };
        fs::write(root.join("Readme.md"), "text")?;
        fs::create_dir(root.join("Docs"))?;
        symlink("missing", root.join("Link"))?;
        for (from, to) in [
            ("Readme.md", "README.md"),
            ("Docs", "docs"),
            ("Link", "link"),
        ] {
            let (from, to) = (root.join(from), root.join(to));
            let inode = fs::symlink_metadata(&from)?.ino();
            Rename(from.clone(), to.clone()).run_checked(parent_id(&from)?, Some(inode))?;
            assert_eq!(fs::symlink_metadata(&to)?.ino(), inode);
        }
        assert_eq!(names()?, ["README.md", "docs", "link"]);
        assert_eq!(fs::read(root.join("README.md"))?, b"text");

        // A hard link shares the inode but is a separate item, as is any other
        // file whose name differs only by case. Neither may be replaced.
        fs::hard_link(root.join("README.md"), root.join("twin"))?;
        fs::write(root.join("Other"), "keep")?;
        let before = names()?;
        for to in ["twin", "TWIN", "other", "README.md"] {
            let error = Rename(root.join("README.md"), root.join(to))
                .run()
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{to}");
        }
        for operation in [
            Copy(root.join("README.md"), root.join("readme.md")),
            NewFile(root.join("readme.md")),
        ] {
            assert_eq!(
                operation.run().unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
        }
        assert_eq!(names()?, before);
        assert_eq!(fs::read(root.join("Other"))?, b"keep");
        Ok(())
    }

    #[test]
    #[ignore = "uses the real macOS Trash and requires access to restore the test file"]
    fn restores_disposable_file_from_trash() -> io::Result<()> {
        let root = Fixture::new("trash")?;
        let source = root
            .0
            .join(format!("ferrum-disposable-{}.txt", std::process::id()));
        fs::write(&source, "restore test")?;
        let original = fs::metadata(&source)?;
        let trashed = autoreleasepool(|_| trash(&source, |_| Ok(())))?.expect("missing Trash URL");
        assert!(!source.try_exists()?);
        let recovered = fs::symlink_metadata(&trashed)?;
        assert_eq!(
            (original.dev(), original.ino()),
            (recovered.dev(), recovered.ino())
        );
        rename_exclusive(&trashed, &source)?;
        assert_eq!(fs::read(source)?, b"restore test");
        Ok(())
    }

    #[test]
    fn checked_operations_reject_replaced_files_and_redirected_parents() -> io::Result<()> {
        let root = Fixture::new("identity")?;
        let root = root.0.canonicalize()?;
        let folder = root.join("folder");
        fs::create_dir(&folder)?;
        let file = folder.join("file");
        let id = parent_id(&file)?;
        NewFile(file.clone()).run_checked(id, None)?;
        let inode = fs::symlink_metadata(&file)?.ino();
        fs::rename(&file, folder.join("original"))?;
        symlink("original", &file)?;
        let target = folder.join("target");
        assert!(Rename(file.clone(), target.clone())
            .run_checked(id, Some(inode))
            .is_err());
        assert!(!target.try_exists()?);
        assert!(file.is_symlink());

        // The original directory still has the same ID through this symlink.
        // Re-checking only the resolved directory's ID would allow the write.
        fs::rename(&folder, root.join("saved"))?;
        symlink("saved", &folder)?;
        assert!(NewFolder(target.clone()).run_checked(id, None).is_err());
        assert!(!target.try_exists()?);
        fs::remove_file(&folder)?;
        fs::create_dir(&folder)?;
        assert!(NewFile(target.clone()).run_checked(id, None).is_err());
        assert!(!target.try_exists()?);
        Ok(())
    }

    #[test]
    fn copies_and_moves_keep_the_spelling_of_a_name() -> io::Result<()> {
        let root = Fixture::new("accents")?;
        // An accent can be part of the letter or stand after it.
        for (i, name) in ["caf\u{e9}", "cafe\u{301}"].into_iter().enumerate() {
            let folder = |kind: &str| root.0.join(format!("{kind}{i}"));
            for kind in ["from", "copy", "move"] {
                fs::create_dir(folder(kind))?;
            }
            let from = folder("from").join(name);
            fs::create_dir(&from)?;
            fs::write(from.join(name), "text")?;
            Copy(from.clone(), folder("copy").join(name)).run()?;
            Move(from, folder("move").join(name)).run()?;
            // The same goes for what is inside a folder.
            for within in [folder("copy"), folder("copy").join(name), folder("move")] {
                let items: Vec<_> = fs::read_dir(&within)?.collect::<io::Result<_>>()?;
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].file_name(), name, "{}", within.display());
            }
        }
        Ok(())
    }

    #[test]
    fn a_check_finds_the_same_problems_and_changes_nothing() -> io::Result<()> {
        let root = Fixture::new("check")?;
        let root = root.0.canonicalize()?;
        fs::create_dir(root.join("to"))?;
        for name in ["file", "to/taken"] {
            fs::write(root.join(name), name)?;
        }
        let (from, id) = (root.join("file"), parent_id(&root.join("file"))?);
        let inode = Some(fs::symlink_metadata(&from)?.ino());
        let there = Some(parent_id(&root.join("to/taken"))?);
        let free = root.join("to/free");
        for operation in [Copy(from.clone(), free.clone()), Move(from.clone(), free)] {
            operation.check_to(id, inode, there)?;
            assert!(operation.check_to(id, inode, Some(id)).is_err());
            assert!(operation.check_to(id, Some(1), there).is_err());
        }
        Trash(from.clone()).check_to(id, inode, None)?;
        assert!(Trash(from.clone()).check_to(id, Some(1), None).is_err());
        let taken = Copy(from.clone(), root.join("to/taken")).check_to(id, inode, there);
        assert_eq!(taken.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&from)?, b"file");
        assert_eq!(fs::read_dir(root.join("to"))?.count(), 1);
        Ok(())
    }

    #[test]
    fn rejects_invalid_targets_and_descendants_through_aliases() -> io::Result<()> {
        let root = Fixture::new("alias")?;
        let src = root.0.join("tree");
        fs::create_dir_all(src.join("child"))?;
        symlink("tree/child", root.0.join("alias"))?;
        for dst in [
            src.clone(),
            src.join("child/copy"),
            root.0.join("alias/copy"),
        ] {
            assert!(Copy(src.clone(), dst.clone()).run().is_err());
            assert!(Move(src.clone(), dst).run().is_err());
        }
        for invalid in [
            "",
            "/",
            ".",
            "relative",
            "/tmp/.",
            "/tmp/../x",
            "/tmp/dir/",
            "/tmp/x\0",
        ] {
            assert!(item(Path::new(invalid)).is_err());
        }
        assert!(src.join("child").is_dir());
        assert!(!src.join("child/copy").exists());
        Ok(())
    }
}
