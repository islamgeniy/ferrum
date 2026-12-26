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
    Copy,
    Move,
    Trash,
}

impl Edit {
    fn label(self) -> &'static str {
        match self {
            Self::File => "New file",
            Self::Folder => "New folder",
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
    pub(super) fn listed(browser: &Browser, entry: &Entry) -> Self {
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

    /// Create an item with this name. None if nobody confirmed it.
    fn create(self, edit: Edit, name: Option<String>) -> Option<Request> {
        let path = self.directory.join(name?);
        let operation = match edit {
            Edit::Folder => Operation::NewFolder(path),
            _ => Operation::NewFile(path),
        };
        Some(Request {
            steps: vec![Step {
                operation,
                directory_id: self.id,
                inode: None,
            }],
            destination_id: None,
        })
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

fn name_dialog(edit: Edit) -> io::Result<Option<String>> {
    let mtm = MainThreadMarker::new().expect("AppKit dialog on the main thread");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(edit.label()));
    alert.setInformativeText(&NSString::from_str(
        "Enter a single name. Existing items will never be replaced.",
    ));
    let field = NSTextField::textFieldWithString(&NSString::new(), mtm);
    field.setFrameSize(NSSize::new(320., 26.));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str("Create"));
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
            (Edit::File | Edit::Folder, _) => {}
            (_, 0) => return,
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
                Ok(selection.create(edit, name_dialog(edit)?))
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
        for edit in [Edit::File, Edit::Folder] {
            assert!(capture(&listing, &[]).create(edit, None).is_none());
            assert_eq!(fs::read(&original)?, b"original");
            assert_eq!(fs::read_dir(&root)?.count(), 1);
        }
        let trash = capture(&listing, &["sample"]).trash();
        fs::rename(&original, root.join("saved"))?;
        fs::write(&original, b"replacement")?;
        assert!(!run(trash));
        assert_eq!(fs::read(&original)?, b"replacement");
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
    fn new_items_go_into_the_folder_that_was_on_screen() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-confirm-{}", std::process::id()));
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let listing = Browser::open(root.clone())?;
        let create = |edit, name: &str| {
            let request = capture(&listing, &[]).create(edit, Some(name.into()));
            run(request.unwrap())
        };
        assert!(create(Edit::File, "sample") && create(Edit::Folder, "folder"));
        assert!(root.join("sample").is_file() && root.join("folder").is_dir());
        // The names are taken now.
        assert!(!create(Edit::File, "folder") && !create(Edit::Folder, "sample"));
        // Another folder took its place.
        fs::rename(&root, root.with_extension("saved"))?;
        fs::create_dir(&root)?;
        assert!(!create(Edit::File, "late"));
        assert_eq!(fs::read_dir(&root)?.count(), 0);
        fs::remove_dir_all(root.with_extension("saved"))?;
        fs::remove_dir_all(root)
    }
}
