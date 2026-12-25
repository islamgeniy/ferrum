use super::{
    transfer::{Source, Transfer},
    work::Request,
    *,
};
use ferrum::operations::Operation;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSTextField};
use objc2_foundation::{NSSize, NSString};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Edit {
    File,
    Folder,
    Rename,
    Copy,
    Move,
    Trash,
}

impl Edit {
    fn label(self) -> &'static str {
        match self {
            Self::File => "New file",
            Self::Folder => "New folder",
            Self::Rename => "Rename",
            Self::Copy => "Copy to…",
            Self::Move => "Move to…",
            Self::Trash => "Trash",
        }
    }

    fn creates(self) -> bool {
        matches!(self, Self::File | Self::Folder)
    }
}

struct Selection {
    directory: PathBuf,
    id: (u64, u64),
    source: Option<(PathBuf, u64)>,
}

impl Selection {
    fn capture(browser: &Browser, index: usize, edit: Edit) -> Option<Self> {
        let source = if edit.creates() {
            None
        } else {
            let entry = browser.entries().get(index)?;
            Some((browser.path().join(&entry.name), entry.inode))
        };
        Some(Self {
            directory: browser.path().into(),
            id: browser.directory_id,
            source,
        })
    }

    /// What to do once `target` is known. None if nobody confirmed it.
    fn request(self, edit: Edit, target: Option<PathBuf>) -> io::Result<Option<Request>> {
        let Some(path) = target else {
            return Ok(None);
        };
        let (source, inode) = match self.source {
            Some((source, inode)) => (Ok(source), Some(inode)),
            None => (Err(io::Error::other("Select an item first")), None),
        };
        let operation = match edit {
            Edit::File => Operation::NewFile(path),
            Edit::Folder => Operation::NewFolder(path),
            Edit::Rename => Operation::Rename(source?, path),
            Edit::Copy => Operation::Copy(source?, path),
            Edit::Move => Operation::Move(source?, path),
            Edit::Trash => Operation::Trash(source?),
        };
        Ok(Some(Request {
            operation,
            directory_id: self.id,
            inode,
            destination_id: None,
        }))
    }
}

fn name_dialog(edit: Edit, initial: &str) -> io::Result<Option<String>> {
    let mtm = MainThreadMarker::new().expect("AppKit dialog on the main thread");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(edit.label()));
    alert.setInformativeText(&NSString::from_str(
        "Enter a single name. Existing items will never be replaced.",
    ));
    let field = NSTextField::textFieldWithString(&NSString::from_str(initial), mtm);
    field.setFrameSize(NSSize::new(320., 26.));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str(if edit == Edit::Rename {
        "Rename"
    } else {
        "Create"
    }));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return Ok(None);
    }
    let name = field.stringValue().to_string();
    if matches!(name.as_str(), "" | "." | "..") || name.contains(['/', '\0']) {
        return Err(io::Error::other("Enter a file name without slashes."));
    }
    Ok(Some(name))
}

impl Explorer {
    pub(super) fn edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        if self.mutations_disabled() {
            return;
        }
        let Some(selection) = self
            .browser
            .current()
            .filter(|_| edit.creates() || (self.selected_entry().is_some() && !self.has_several()))
            .and_then(|b| Selection::capture(b, self.selected, edit))
        else {
            return;
        };
        if let (Edit::Copy | Edit::Move, Some((path, inode))) = (edit, &selection.source) {
            let transfer = Transfer {
                source: Source {
                    path: path.clone(),
                    parent: selection.id,
                    inode: *inode,
                },
                moves: edit == Edit::Move,
            };
            return self.open_chooser(transfer, "", cx);
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let source = selection
            .source
            .as_ref()
            .map(|(p, _)| p.clone())
            .unwrap_or_default();
        cx.spawn(async move |view, cx| {
            let result = async {
                let target = if edit == Edit::Trash {
                    let answer = trash_dialog::ask(&display(source.as_os_str()))?;
                    (answer.recv().await == Ok(true)).then_some(source)
                } else {
                    let name = source.file_name().and_then(OsStr::to_str).unwrap_or("");
                    name_dialog(edit, name)?.map(|name| selection.directory.join(name))
                };
                selection.request(edit, target)
            }
            .await;
            let _ = view.update(cx, |this, cx| this.answered(edit.label(), result, cx));
        })
        .detach();
    }

    /// A question was answered. Hand the change to the window and let this tab
    /// go on.
    pub(super) fn answered(
        &mut self,
        what: &str,
        result: io::Result<Option<Request>>,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        match result {
            Ok(Some(request)) => {
                let origin = cx.weak_entity();
                let operation = &request.operation;
                for path in [operation.source(), operation.target()] {
                    if let Some(folder) = path.and_then(Path::parent) {
                        state::used(folder, cx);
                    }
                }
                let started = self.work.update(cx, |w, cx| w.start(request, origin, cx));
                self.error = started.err();
            }
            Ok(None) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                self.error = Some(
                    "An item with that name already exists. Choose another name or folder.".into(),
                );
            }
            Err(error) => self.error = Some(recovery::describe(what, &error)),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cancelled_dialogs_never_mutate_and_stale_selection_is_rejected() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-dialog-{}", std::process::id()));
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let original = root.join("sample");
        fs::write(&original, b"original")?;
        let listing = Browser::open(root.clone())?;
        for edit in [
            Edit::File,
            Edit::Folder,
            Edit::Rename,
            Edit::Copy,
            Edit::Move,
            Edit::Trash,
        ] {
            let request = Selection::capture(&listing, 0, edit).unwrap();
            assert!(request.request(edit, None)?.is_none());
            assert_eq!(fs::read(&original)?, b"original");
            assert_eq!(fs::read_dir(&root)?.count(), 1);
        }
        let request = Selection::capture(&listing, 0, Edit::Rename).unwrap();
        fs::rename(&original, root.join("saved"))?;
        fs::write(&original, b"replacement")?;
        let target = Some(root.join("other"));
        let request = request.request(Edit::Rename, target)?.unwrap();
        assert!(request.run().is_err());
        assert_eq!(fs::read(&original)?, b"replacement");
        assert!(!root.join("other").exists());
        fs::remove_dir_all(root)
    }

    #[test]
    fn actions_use_the_captured_folder_and_native_entry() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-confirm-{}", std::process::id()));
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let apply = |edit, name: &str, destination: &str| -> io::Result<()> {
            let listing = Browser::open(root.clone())?;
            let index = listing
                .entries()
                .iter()
                .position(|e| e.name == name)
                .unwrap_or(0);
            let request = Selection::capture(&listing, index, edit).unwrap();
            let target = root.join(destination);
            request.request(edit, Some(target))?.unwrap().run()
        };
        apply(Edit::File, "", "sample")?;
        apply(Edit::Folder, "", "folder")?;
        fs::write(root.join("sample"), "data")?;
        apply(Edit::Rename, "sample", "new")?;
        apply(Edit::Copy, "new", "folder/new")?;
        assert!(apply(Edit::Move, "new", "folder/new").is_err());
        apply(Edit::Rename, "new", "moved")?;
        apply(Edit::Move, "moved", "folder/moved")?;
        assert_eq!(fs::read(root.join("folder/new"))?, b"data");
        assert_eq!(fs::read(root.join("folder/moved"))?, b"data");
        assert!(!root.join("moved").exists());
        fs::remove_dir_all(root)
    }
}
