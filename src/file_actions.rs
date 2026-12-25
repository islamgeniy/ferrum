use super::{
    transfer::{Source, Transfer},
    work::{Request, Step},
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

impl Source {
    /// An item with the identity it has in this listing.
    fn listed(browser: &Browser, entry: &Entry) -> Self {
        Self {
            path: browser.path().join(&entry.name),
            parent: browser.directory_id,
            inode: entry.inode,
        }
    }
}

/// What a command on the items in a folder needs.
struct Selection {
    directory: PathBuf,
    id: (u64, u64),
    sources: Vec<Source>,
}

impl Selection {
    fn capture<'a>(browser: &Browser, items: impl Iterator<Item = &'a Entry>) -> Self {
        Self {
            directory: browser.path().into(),
            id: browser.directory_id,
            sources: items.map(|entry| Source::listed(browser, entry)).collect(),
        }
    }

    /// Create or rename an item. `target` is None if nobody confirmed it.
    fn name(self, edit: Edit, target: Option<PathBuf>) -> io::Result<Option<Request>> {
        let Some(path) = target else {
            return Ok(None);
        };
        let source = self.sources.into_iter().next();
        let inode = source.as_ref().map(|source| source.inode);
        let source = source.map(|source| source.path);
        let source = source.ok_or_else(|| io::Error::other("Select an item first"));
        let operation = match edit {
            Edit::File => Operation::NewFile(path),
            Edit::Folder => Operation::NewFolder(path),
            _ => Operation::Rename(source?, path),
        };
        Ok(Some(Request {
            steps: vec![Step {
                operation,
                directory_id: self.id,
                inode,
            }],
            destination_id: None,
        }))
    }

    fn trash(self) -> Request {
        let step = |source: Source| Step {
            operation: Operation::Trash(source.path),
            directory_id: source.parent,
            inode: Some(source.inode),
        };
        Request {
            steps: self.sources.into_iter().map(step).collect(),
            destination_id: None,
        }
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
    /// The selected items, with the identities they have in the listing.
    pub(super) fn sources(&self) -> Vec<Source> {
        let folder = self.browser.current();
        let source = |entry| Some(Source::listed(folder?, entry));
        self.selection().filter_map(source).collect()
    }

    pub(super) fn edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        if self.mutations_disabled() {
            return;
        }
        let Some(folder) = self.browser.current() else {
            return;
        };
        let items = self.selection().filter(|_| !edit.creates());
        let selection = Selection::capture(folder, items);
        match (edit, selection.sources.len()) {
            (Edit::File | Edit::Folder, _) | (Edit::Rename, 1) => {}
            // One name for several items makes no sense.
            (Edit::Rename, _) | (_, 0) => return,
            (Edit::Copy | Edit::Move, _) => {
                let transfer = Transfer {
                    sources: selection.sources.into(),
                    moves: edit == Edit::Move,
                };
                return self.open_chooser(transfer, "", cx);
            }
            (Edit::Trash, _) => {}
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = async {
                if edit == Edit::Trash {
                    let names = selection.sources.iter().map(Source::name);
                    let answer = trash_dialog::ask(&names.collect::<Vec<_>>())?;
                    let yes = answer.recv().await == Ok(true);
                    return Ok(yes.then(|| selection.trash()));
                }
                let source = selection.sources.first();
                let name = source.and_then(|source| source.path.file_name()?.to_str());
                let name = name_dialog(edit, name.unwrap_or(""))?;
                let target = name.map(|name| selection.directory.join(name));
                selection.name(edit, target)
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
                if let Some(Step { operation, .. }) = request.steps.first() {
                    for path in [operation.source(), operation.target()] {
                        if let Some(folder) = path.and_then(Path::parent) {
                            state::used(folder, cx);
                        }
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
    use std::{fs, sync::atomic::AtomicUsize};

    fn capture(listing: &Browser, names: &[&str]) -> Selection {
        let items = listing.entries().iter();
        let chosen = items.filter(|e| names.iter().any(|name| e.name == *name));
        Selection::capture(listing, chosen)
    }

    /// Run it, and say whether everything worked.
    fn run(request: Request) -> bool {
        let count = AtomicUsize::new(0);
        let ended = format!("{:?}", request.run(&count));
        ended.contains("failure: None")
    }

    #[test]
    fn cancelled_dialogs_never_mutate_and_stale_selection_is_rejected() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-dialog-{}", std::process::id()));
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let original = root.join("sample");
        fs::write(&original, b"original")?;
        let listing = Browser::open(root.clone())?;
        for edit in [Edit::File, Edit::Folder, Edit::Rename] {
            assert!(capture(&listing, &["sample"]).name(edit, None)?.is_none());
            assert_eq!(fs::read(&original)?, b"original");
            assert_eq!(fs::read_dir(&root)?.count(), 1);
        }
        let rename = capture(&listing, &["sample"]);
        let trash = capture(&listing, &["sample"]).trash();
        fs::rename(&original, root.join("saved"))?;
        fs::write(&original, b"replacement")?;
        let target = Some(root.join("other"));
        assert!(!run(rename.name(Edit::Rename, target)?.unwrap()));
        assert!(!run(trash));
        assert_eq!(fs::read(&original)?, b"replacement");
        assert!(!root.join("other").exists());
        fs::remove_dir_all(root)
    }

    #[test]
    fn nothing_goes_to_the_trash_if_one_item_was_replaced() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-together-{}", std::process::id()));
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        for name in ["a", "b", "c", "other"] {
            fs::write(root.join(name), name)?;
        }
        let listing = Browser::open(root.clone())?;
        let selection = capture(&listing, &["a", "b", "c"]);
        fs::rename(root.join("other"), root.join("c"))?;
        let request = selection.trash();
        assert_eq!(request.steps.len(), 3);
        assert!(!run(request));
        for name in ["a", "b", "c"] {
            assert!(root.join(name).exists(), "{name}");
        }
        fs::remove_dir_all(root)
    }

    #[test]
    fn actions_use_the_captured_folder_and_native_entry() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-confirm-{}", std::process::id()));
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let apply = |edit, name: &str, target: &str| -> io::Result<bool> {
            let listing = Browser::open(root.clone())?;
            let names: &[&str] = if name.is_empty() { &[] } else { &[name] };
            let request = capture(&listing, names).name(edit, Some(root.join(target)))?;
            Ok(run(request.unwrap()))
        };
        assert!(apply(Edit::File, "", "sample")?);
        assert!(apply(Edit::Folder, "", "folder")?);
        fs::write(root.join("sample"), "data")?;
        assert!(apply(Edit::Rename, "sample", "new")?);
        assert!(!apply(Edit::Rename, "new", "folder")?);
        assert!(!apply(Edit::Rename, "new", "folder/new")?);
        assert_eq!(fs::read(root.join("new"))?, b"data");
        assert!(apply(Edit::Rename, "", "new").is_err());
        fs::remove_dir_all(root)
    }
}
