//! Hand the selected file or package to its default macOS app.
use super::*;
use std::process::{Command, Stdio};

const OPENING: &str = "Opening…";

// Launch Services receives one literal absolute path. No shell is involved.
fn command(path: &Path, parent_id: (u64, u64), inode: u64) -> io::Result<Command> {
    quick_look::check(path, parent_id, inode)?;
    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg(path).stdin(Stdio::null()).stdout(Stdio::null());
    Ok(cmd)
}

fn launch(path: &Path, parent_id: (u64, u64), inode: u64) -> io::Result<()> {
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
                .browser
                .current()
                .and_then(|b| b.entries().get(self.selected))
                .is_some_and(|e| e.kind.is_file() || e.package)
    }

    pub(super) fn open_selected(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        let Some(folder) = self.browser.current() else {
            return;
        };
        let Some(entry) = folder.entries().get(self.selected) else {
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
        let id = folder.directory_id;
        let inode = entry.inode;
        self.error = None;
        self.notice = Some(OPENING.into());
        // macOS may verify a new app before `open` returns. Keep the tab usable.
        let worker = cx
            .background_executor()
            .spawn(async move { launch(&path, id, inode) });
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
        let cmd = command(&file, id, inode)?;
        assert_eq!(cmd.get_program(), "/usr/bin/open");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), [file.as_os_str()]);

        let saved = root.join("saved");
        fs::rename(&file, &saved)?;
        assert!(command(&file, id, inode).is_err());
        fs::write(&file, "replacement")?;
        assert!(command(&file, id, inode).is_err());
        fs::remove_file(&file)?;
        symlink(&saved, &file)?;
        assert!(command(&file, id, inode).is_err());
        assert!(command(&file, id, fs::symlink_metadata(&file)?.ino()).is_err());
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
