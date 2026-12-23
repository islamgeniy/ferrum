use super::*;
use ferrum::operations::Operation;
use gpui::{Keystroke, PathPromptOptions, PromptLevel};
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
    pub(super) fn shortcut(key: &Keystroke) -> Option<Self> {
        if !key.modifiers.platform {
            return None;
        }
        Some(match key.key.as_str() {
            "n" if key.modifiers.shift => Self::Folder,
            "n" => Self::File,
            "enter" => Self::Rename,
            "d" => Self::Copy,
            "m" if key.modifiers.shift => Self::Move,
            "backspace" => Self::Trash,
            _ => return None,
        })
    }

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

    fn apply(self, edit: Edit, target: Option<PathBuf>) -> io::Result<Option<PathBuf>> {
        let Some(target) = target else {
            return Ok(None);
        };
        let inode = self.source.as_ref().map(|(_, inode)| *inode);
        let operation = match edit {
            Edit::File => Operation::NewFile(target.clone()),
            Edit::Folder => Operation::NewFolder(target.clone()),
            _ => {
                let (path, _) = self
                    .source
                    .ok_or_else(|| io::Error::other("Select an item first"))?;
                match edit {
                    Edit::Rename => Operation::Rename(path, target.clone()),
                    Edit::Copy => Operation::Copy(path, target.clone()),
                    Edit::Move => Operation::Move(path, target.clone()),
                    Edit::Trash => Operation::Trash(path),
                    _ => unreachable!(),
                }
            }
        };
        operation.run_checked(self.id, inode)?;
        Ok(Some(target))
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
    pub(super) fn edit_bar(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let has_item = self
            .browser
            .current()
            .is_some_and(|b| self.selected < b.entries().len());
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .px(px(if compact { 6. } else { 12. }))
            .py_1()
            .border_b_1()
            .border_color(rgb(0xe0e2ec));
        for (edit, hint) in [
            (Edit::File, "⌘N"),
            (Edit::Folder, "⇧⌘N"),
            (Edit::Rename, "⌘↩"),
            (Edit::Copy, "⌘D"),
            (Edit::Move, "⇧⌘M"),
            (Edit::Trash, "⌘⌫"),
        ] {
            let disabled = self.busy || self.loading || (!has_item && !edit.creates());
            let label = edit.label();
            bar = bar.child(
                div()
                    .id(label)
                    .flex()
                    .gap_1()
                    .px(px(if compact { 5. } else { 8. }))
                    .py_1()
                    .rounded_md()
                    .text_size(px(13.))
                    .when(edit == Edit::Trash, |d| d.text_color(rgb(DANGER)))
                    .when(disabled, |d| d.opacity(0.45))
                    .when(!disabled, |d| {
                        d.cursor_pointer().hover(|s| s.bg(rgb(PANEL))).on_click(
                            cx.listener(move |this, _, window, cx| this.edit(edit, window, cx)),
                        )
                    })
                    .child(label)
                    .when(!compact, |d| {
                        d.child(div().text_color(rgb(MUTED)).text_size(px(11.)).child(hint))
                    }),
            );
        }
        bar
    }

    pub(super) fn edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        let Some(selection) = self
            .browser
            .current()
            .and_then(|b| Selection::capture(b, self.selected, edit))
        else {
            return;
        };
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let source = selection
            .source
            .as_ref()
            .map(|(p, _)| p.clone())
            .unwrap_or_default();
        let destination = matches!(edit, Edit::Copy | Edit::Move).then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(edit.label().into()),
            })
        });
        let trash = (edit == Edit::Trash).then(|| {
            window.prompt(
                PromptLevel::Warning,
                "Move this item to Trash?",
                Some(&display(source.as_os_str())),
                &["Cancel", "Move to Trash"],
                cx,
            )
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let result = async {
                let target = if let Some(picker) = destination {
                    picker
                        .await
                        .map_err(io::Error::other)?
                        .map_err(|e| io::Error::other(e.to_string()))?
                        .and_then(|paths| paths.into_iter().next())
                        .map(|folder| folder.join(source.file_name().unwrap()))
                } else if let Some(prompt) = trash {
                    (prompt.await.ok() == Some(1)).then_some(source)
                } else {
                    let name = source.file_name().and_then(OsStr::to_str).unwrap_or("");
                    name_dialog(edit, name)?.map(|name| selection.directory.join(name))
                };
                executor
                    .spawn(async move { selection.apply(edit, target) })
                    .await
            }
            .await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Some(target)) => {
                        let local = Some(this.browser.current().unwrap().path()) == target.parent();
                        let hidden = target
                            .file_name()
                            .is_some_and(|s| s.as_encoded_bytes().starts_with(b"."));
                        let show = local
                            && edit != Edit::Trash
                            && hidden
                            && !this.browser.current().unwrap().hidden();
                        if edit != Edit::Trash {
                            this.reveal = Some(target);
                        }
                        this.act(
                            if show {
                                Action::Hidden
                            } else {
                                Action::Refresh
                            },
                            cx,
                        );
                        this.notice = Some(
                            match edit {
                                Edit::File => "File created",
                                Edit::Folder => "Folder created",
                                Edit::Rename => "Renamed",
                                Edit::Copy => "Copied",
                                Edit::Move => "Moved",
                                Edit::Trash => "Moved to Trash",
                            }
                            .into(),
                        );
                    }
                    Ok(None) => (),
                    Err(error) => {
                        this.error = Some(if error.kind() == io::ErrorKind::AlreadyExists {
                            "An item with that name already exists. Choose another name or folder."
                                .into()
                        } else {
                            format!("{} failed · {error}", edit.label())
                        })
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
            assert_eq!(request.apply(edit, None)?, None);
            assert_eq!(fs::read(&original)?, b"original");
            assert_eq!(fs::read_dir(&root)?.count(), 1);
        }
        let request = Selection::capture(&listing, 0, Edit::Rename).unwrap();
        fs::rename(&original, root.join("saved"))?;
        fs::write(&original, b"replacement")?;
        assert!(request
            .apply(Edit::Rename, Some(root.join("other")))
            .is_err());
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
            assert_eq!(request.apply(edit, Some(target.clone()))?, Some(target));
            Ok(())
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
