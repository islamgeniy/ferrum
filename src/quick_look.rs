use super::*;
use std::{
    fs,
    os::unix::fs::MetadataExt,
    process::{Command, Stdio},
    thread,
};

/// Confirm that the path still names the listed file or folder, not a link.
pub(super) fn check(path: &Path, parent_id: (u64, u64), inode: u64) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let folder = parent.metadata()?;
    let item = fs::symlink_metadata(path)?;
    if parent.canonicalize()? != parent
        || (folder.dev(), folder.ino()) != parent_id
        || (item.dev(), item.ino()) != (parent_id.0, inode)
        || !(item.is_file() || item.is_dir())
    {
        return Err(io::Error::other(
            "Selection changed or unsupported. Reload the folder.",
        ));
    }
    Ok(())
}

fn command(path: &Path, parent_id: (u64, u64), inode: u64) -> io::Result<Command> {
    check(path, parent_id, inode)?;
    let mut cmd = Command::new("/usr/bin/qlmanage");
    cmd.arg("-p")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}

impl Explorer {
    pub(super) fn quick_look(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        if self.quick_look_active {
            self.error = Some("Close the current Quick Look window first.".into());
            cx.notify();
            return;
        }
        let Some(folder) = self.browser.current() else {
            return;
        };
        let Some(item) = folder
            .entries()
            .get(self.selected)
            .filter(|e| e.kind.is_file() || e.kind.is_dir())
        else {
            self.error = Some("Select a file or folder for Quick Look.".into());
            cx.notify();
            return;
        };
        let path = folder.path().join(&item.name);
        let id = folder.directory_id;
        let inode = item.inode;
        let (send, recv) = async_channel::bounded(1);
        // Wait for the native window off GPUI's executor, and reap the process
        // even if the tab disappears while the preview is open.
        let started = thread::Builder::new()
            .name("ferrum-quick-look".into())
            .spawn(move || {
                let result = command(&path, id, inode)
                    .and_then(|mut cmd| cmd.status())
                    .and_then(|status| {
                        if status.success() {
                            Ok(())
                        } else {
                            Err(io::Error::other("macOS could not preview this item"))
                        }
                    });
                let _ = send.try_send(result);
            });
        if let Err(e) = started {
            self.error = Some(recovery::describe("Quick Look", &e));
        } else {
            self.error = None;
            self.quick_look_active = true;
            cx.spawn(async move |view, cx| {
                let result = recv
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err(io::Error::other("Preview stopped")));
                let _ = view.update(cx, |this, cx| {
                    this.quick_look_active = false;
                    if let Err(e) = result {
                        if this.browser.current().is_some_and(|b| b.directory_id == id) {
                            this.error = Some(recovery::describe("Quick Look", &e));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    #[test]
    fn native_preview_uses_literal_path_and_rejects_substitution() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-ql-{}", std::process::id()));
        fs::create_dir(&root)?;
        let file = root.join("-notes ' &.txt");
        fs::write(&file, "preview")?;
        let meta = root.metadata()?;
        let id = (meta.dev(), meta.ino());
        let inode = file.metadata()?.ino();
        let cmd = command(&file, id, inode)?;
        assert_eq!(cmd.get_program(), "/usr/bin/qlmanage");
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [OsStr::new("-p"), file.as_os_str()]
        );
        let saved = root.join("saved");
        fs::rename(&file, &saved)?;
        fs::create_dir(&file)?;
        assert!(command(&file, id, inode).is_err());
        assert!(command(&file, id, file.metadata()?.ino()).is_ok());
        fs::remove_dir(&file)?;
        symlink(&saved, &file)?;
        assert!(command(&file, id, inode).is_err());
        fs::remove_dir_all(root)
    }
}
