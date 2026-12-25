//! Hand the selected file or package to its default macOS app.
use super::*;
use std::{
    os::unix::fs::MetadataExt,
    process::{Command, Stdio},
};

const OPENING: &str = "Opening…";

// Launch Services receives one literal absolute path. No shell is involved.
fn command(path: &Path, parent_id: Option<(u64, u64)>, inode: u64) -> io::Result<Command> {
    let parent_id = match parent_id {
        Some(id) => id,
        // A search result knows its own identity, but not that of its folder.
        None => {
            let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
            let folder = folder.metadata()?;
            (folder.dev(), folder.ino())
        }
    };
    quick_look::check(path, parent_id, inode)?;
    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg(path).stdin(Stdio::null()).stdout(Stdio::null());
    Ok(cmd)
}

fn launch(path: &Path, parent_id: Option<(u64, u64)>, inode: u64) -> io::Result<()> {
    let output = command(path, parent_id, inode)?.output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(failure(&output.stderr))
}

fn failure(stderr: &[u8]) -> io::Error {
    let unknown = String::from_utf8_lossy(stderr).contains("kLSApplicationNotFoundErr");
    io::Error::other(if unknown {
        "No app is set to open this kind of file. Choose one in Finder with Open With."
    } else {
        "macOS could not open this item"
    })
}

impl Explorer {
    /// Links are left out, as in previews, so a replaced target cannot launch.
    pub(super) fn can_open(&self) -> bool {
        !self.loading
            && !self.busy
            && self
                .selected_entry()
                .is_some_and(|e| e.kind.is_file() || e.package)
    }

    pub(super) fn open_selected(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        let Some(folder) = self.browser.current() else {
            return;
        };
        let Some(entry) = self.selected_entry() else {
            return;
        };
        if !self.can_open() {
            if entry.kind.is_dir() {
                self.act(Action::Enter, cx);
            } else {
                self.error = Some("Select a file, package or folder to open.".into());
                cx.notify();
            }
            return;
        }
        let path = folder.path().join(&entry.name);
        let (id, inode) = (folder.directory_id, entry.inode);
        self.open_item(path, Some(id), inode, cx);
    }

    /// Open an item in this folder or below it. The folder is `parent_id`, if that
    /// is known.
    pub(super) fn open_item(
        &mut self,
        path: PathBuf,
        parent_id: Option<(u64, u64)>,
        inode: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.browser.current().map(|b| b.directory_id) else {
            return;
        };
        if let Some(folder) = path.parent() {
            state::used(folder, cx);
        }
        self.error = None;
        self.notice = Some(Notice::note(OPENING));
        // macOS may verify a new app before `open` returns. Keep the tab usable.
        let worker = cx
            .background_executor()
            .spawn(async move { launch(&path, parent_id, inode) });
        cx.spawn(async move |view, cx| {
            let result = worker.await;
            let _ = view.update(cx, |this, cx| {
                if this.notice.as_deref() == Some(OPENING) {
                    this.notice = result.is_ok().then(|| "Opened in default app".into());
                }
                if let Err(e) = result {
                    if this.browser.current().is_some_and(|b| b.directory_id == id) {
                        this.error = Some(recovery::describe("Open", &e));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{symlink, MetadataExt},
    };

    #[test]
    fn default_app_gets_one_literal_path_and_replaced_items_are_rejected() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-open-{}", std::process::id()));
        fs::create_dir(&root)?;
        let file = root.join("-notes ' $HOME &.txt");
        fs::write(&file, "text")?;
        let meta = root.metadata()?;
        let id = (meta.dev(), meta.ino());
        let inode = file.metadata()?.ino();
        let cmd = command(&file, Some(id), inode)?;
        assert!(command(&file, None, inode).is_ok());
        assert_eq!(cmd.get_program(), "/usr/bin/open");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), [file.as_os_str()]);

        let saved = root.join("saved");
        fs::rename(&file, &saved)?;
        for id in [Some(id), None] {
            assert!(command(&file, id, inode).is_err());
        }
        fs::write(&file, "replacement")?;
        for id in [Some(id), None] {
            assert!(command(&file, id, inode).is_err());
        }
        fs::remove_file(&file)?;
        symlink(&saved, &file)?;
        for id in [Some(id), None] {
            assert!(command(&file, id, inode).is_err());
        }
        assert!(command(&file, Some(id), fs::symlink_metadata(&file)?.ino()).is_err());
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_file_type_without_an_app_is_explained() {
        let missing = b"No application knows how to open URL file:///tmp/data.unknown \
            (Error Domain=NSOSStatusErrorDomain Code=-10814 \"kLSApplicationNotFoundErr\")";
        assert!(failure(missing).to_string().starts_with("No app is set"));
        assert_eq!(
            failure(b"something else").to_string(),
            "macOS could not open this item"
        );
    }
}
