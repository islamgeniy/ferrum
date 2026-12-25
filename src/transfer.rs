//! Copy and Move in two steps: choose a folder, then look at both paths and
//! confirm. A dropped item starts at the second step.
use super::{
    overlay::{Strip, Word},
    theme::Look,
    work::Request,
    *,
};
use ferrum::operations::Operation;
use gpui::{AnyElement, Task};
use std::{fs, os::unix::fs::MetadataExt};

type Identity = (u64, u64);

/// An item with its identity at the moment somebody chose it. Another item that
/// takes its name later is never copied or moved instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pub(super) path: PathBuf,
    pub(super) parent: Identity,
    pub(super) inode: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Transfer {
    pub(super) source: Source,
    pub(super) moves: bool,
}

impl Transfer {
    pub(super) fn verb(&self) -> &'static str {
        if self.moves {
            "Move"
        } else {
            "Copy"
        }
    }

    pub(super) fn command(&self) -> Id {
        if self.moves {
            Id::MoveTo
        } else {
            Id::CopyTo
        }
    }

    pub(super) fn name(&self) -> String {
        commands::folder_name(&self.source.path)
    }

    /// The folder that has the item now.
    fn home(&self) -> String {
        self.source
            .path
            .parent()
            .map(commands::folder_name)
            .unwrap_or_default()
    }

    fn operation(&self, folder: &Path) -> Option<Operation> {
        let target = folder.join(self.source.path.file_name()?);
        let source = self.source.path.clone();
        Some(if self.moves {
            Operation::Move(source, target)
        } else {
            Operation::Copy(source, target)
        })
    }
}

/// What the check of a destination found.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Ready {
    /// Where the item goes, without links.
    folder: PathBuf,
    id: Identity,
    /// A line about the item: a label and a text.
    about: (&'static str, String),
}

/// Look at the item and its destination. Err says why nothing can happen. This
/// reads both, so it runs on a worker.
fn check(transfer: &Transfer, folder: &Path) -> Result<Ready, String> {
    let here = commands::folder_name(folder);
    let missing = |_: io::Error| format!("{here} is not available.");
    let changed = || "The item changed. Reload its folder and start again.".to_owned();
    let source = &transfer.source;
    let item = fs::symlink_metadata(&source.path).map_err(|_| changed())?;
    let parent = source
        .path
        .parent()
        .and_then(|parent| parent.metadata().ok());
    if parent.map(|parent| (parent.dev(), parent.ino())) != Some(source.parent)
        || item.ino() != source.inode
    {
        return Err(changed());
    }
    let folder = folder.canonicalize().map_err(missing)?;
    let meta = folder.metadata().map_err(missing)?;
    if !meta.is_dir() {
        return Err(format!("{here} is not a folder."));
    }
    let id = (meta.dev(), meta.ino());
    if id == source.parent {
        return Err("The item is already in this folder.".into());
    }
    let itself = |above: &Path| {
        let above = above.metadata();
        above.is_ok_and(|above| (above.dev(), above.ino()) == (item.dev(), item.ino()))
    };
    if item.is_dir() && folder.ancestors().any(itself) {
        return Err("A folder cannot go inside itself.".into());
    }
    let clock = Clock::now();
    let date = |meta: &fs::Metadata| {
        let nanoseconds = meta.mtime().saturating_mul(1_000_000_000);
        clock.mention(nanoseconds.saturating_add(meta.mtime_nsec()), false)
    };
    let name = source.path.file_name().ok_or_else(changed)?;
    match fs::symlink_metadata(folder.join(name)) {
        Ok(other) => {
            let age =
                match (other.mtime(), other.mtime_nsec()).cmp(&(item.mtime(), item.mtime_nsec())) {
                    _ if !(other.is_file() && item.is_file()) => "",
                    std::cmp::Ordering::Less => "an older one ",
                    std::cmp::Ordering::Greater => "a newer one ",
                    std::cmp::Ordering::Equal => "also ",
                };
            return Err(format!(
                "{here} already has an item with this name, {age}from {}.",
                date(&other)
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(recovery::describe(&here, &error)),
    }
    let about = if item.is_dir() {
        let count = fs::read_dir(&source.path).map(Iterator::count);
        (
            "Inside",
            count.map_or_else(|_| "Not known".into(), bar::items),
        )
    } else if item.is_symlink() {
        ("Kind", "Link. It stays a link.".into())
    } else {
        let size = columns::bytes(item.len());
        ("Size", format!("{size}, modified {}", date(&item)))
    };
    Ok(Ready { folder, id, about })
}

/// The second step.
pub(super) struct Confirm {
    pub(super) transfer: Transfer,
    folder: PathBuf,
    /// What was typed in the first step, to go back to it.
    text: String,
    /// None while it is checked.
    check: Option<Result<Ready, String>>,
    _work: Task<()>,
}

/// What Return does now. `clash` is a running change that uses the same items.
fn intent(confirm: &Confirm, clash: Option<String>) -> Strip<Operation> {
    let transfer = &confirm.transfer;
    let nothing = || {
        Strip::nothing(format!(
            "Return does nothing. Nothing will be {}.",
            if transfer.moves { "moved" } else { "copied" }
        ))
    };
    match &confirm.check {
        None => Strip::nothing("Checking…"),
        Some(Err(_)) => nothing(),
        Some(Ok(_)) if clash.is_some() => nothing(),
        Some(Ok(ready)) => {
            let Some(operation) = transfer.operation(&ready.folder) else {
                return nothing();
            };
            let (now, home) = if transfer.moves {
                ("Move it now. It leaves ", transfer.home())
            } else {
                ("Copy it now. The original stays in ", transfer.home())
            };
            Strip::does(
                vec![
                    Word::Plain(now.into()),
                    Word::Name(home),
                    Word::Plain(".".into()),
                ],
                operation,
            )
        }
    }
}

impl Explorer {
    /// Show the second step for this folder.
    pub(super) fn confirm(
        &mut self,
        transfer: Transfer,
        folder: PathBuf,
        text: String,
        cx: &mut Context<Self>,
    ) {
        self.close_overlay(cx);
        self.error = None;
        self.notice = None;
        let work = self.check_transfer(&transfer, &folder, cx, |this, check, _| {
            if let Some(confirm) = &mut this.confirm {
                confirm.check = Some(check);
            }
        });
        self.confirm = Some(Confirm {
            transfer,
            folder,
            text,
            check: None,
            _work: work,
        });
        cx.notify();
    }

    fn check_transfer(
        &self,
        transfer: &Transfer,
        folder: &Path,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Ready, String>, &mut Context<Self>) + 'static,
    ) -> Task<()> {
        let (transfer, folder) = (transfer.clone(), folder.to_owned());
        let worker = cx
            .background_executor()
            .spawn(async move { check(&transfer, &folder) });
        cx.spawn(async move |view, cx| {
            let check = worker.await;
            let _ = view.update(cx, |this, cx| {
                then(this, check, cx);
                cx.notify();
            });
        })
    }

    fn clash(&self, confirm: &Confirm, cx: &App) -> Option<String> {
        let Some(Ok(ready)) = &confirm.check else {
            return None;
        };
        let operation = confirm.transfer.operation(&ready.folder)?;
        self.work.read(cx).clash(&operation)
    }

    /// Return or the button. The destination is checked once more, because it may
    /// have changed while the question was open.
    pub(super) fn accept_transfer(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = &self.confirm else {
            return;
        };
        let clash = self.clash(confirm, cx);
        let Some(operation) = intent(confirm, clash).action else {
            return;
        };
        let (transfer, folder) = (confirm.transfer.clone(), confirm.folder.clone());
        let before = confirm.check.clone();
        let work = self.check_transfer(&transfer, &folder, cx, move |this, check, cx| {
            let Some(confirm) = &mut this.confirm else {
                return;
            };
            let same = match (&check, &before) {
                (Ok(now), Some(Ok(before))) => now.id == before.id && now.folder == before.folder,
                _ => false,
            };
            let ready = match check {
                Ok(ready) if same => ready,
                Ok(_) => {
                    let text = "The folder changed. Look at the paths again.";
                    confirm.check = Some(Err(text.into()));
                    return;
                }
                Err(why) => {
                    confirm.check = Some(Err(why));
                    return;
                }
            };
            let source = confirm.transfer.source.clone();
            let what = confirm.transfer.verb();
            this.close_overlay(cx);
            let request = Request {
                operation,
                directory_id: source.parent,
                inode: Some(source.inode),
                destination_id: Some(ready.id),
            };
            this.answered(what, Ok(Some(request)), cx);
        });
        if let Some(confirm) = &mut self.confirm {
            confirm.check = None;
            confirm._work = work;
        }
        cx.notify();
    }

    /// Back to the first step, with the words that were typed there.
    pub(super) fn choose_again(&mut self, cx: &mut Context<Self>) {
        if let Some(confirm) = self.confirm.take() {
            self.open_chooser(confirm.transfer, &confirm.text, cx);
        }
    }

    pub(super) fn confirm_view(
        &self,
        confirm: &Confirm,
        width: Pixels,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let home = std::env::home_dir();
        let short = |path: &Path| places::short(path, home.as_deref());
        let transfer = &confirm.transfer;
        let clash = self.clash(confirm, cx);
        let strip = intent(confirm, clash.clone());
        let to = match &confirm.check {
            Some(Ok(ready)) => &ready.folder,
            _ => &confirm.folder,
        };
        let name = transfer.source.path.file_name().unwrap_or_default();
        let line = |label: &'static str, text: String, bold: bool| {
            div()
                .flex()
                .gap(px(12.))
                .child(
                    div()
                        .flex_none()
                        .w(look.wide(48.))
                        .text_color(rgb(look.text2))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(bold, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(text),
                )
        };
        let here = commands::folder_name(to);
        let (shape, color, note) = match (&confirm.check, clash) {
            (_, Some(clash)) => (Icon::Error, look.danger, clash),
            (None, _) => (Icon::Running, look.text2, format!("Looking at {here}…")),
            (Some(Err(why)), _) => (Icon::Error, look.danger, why.clone()),
            (Some(Ok(_)), _) => (
                Icon::Done,
                look.ok,
                format!("{here} has no item with this name."),
            ),
        };
        let about = match &confirm.check {
            Some(Ok(ready)) => Some(line(ready.about.0, ready.about.1.clone(), false)),
            _ => None,
        };
        let details = div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .px(px(14.))
            .py(px(12.))
            .line_height(look.names() + px(5.))
            .child(line("From", short(&transfer.source.path), false))
            .child(line("To", short(&to.join(name)), true))
            .children(about)
            .child(
                div()
                    .flex()
                    .gap(px(7.))
                    .text_color(rgb(if color == look.danger {
                        color
                    } else {
                        look.text
                    }))
                    .child(
                        div()
                            .flex_none()
                            .pt(px(1.))
                            .child(icon(shape, look.icon(), color)),
                    )
                    .child(div().flex_1().min_w_0().child(note)),
            );
        let ready = strip.action.is_some();
        let again = if transfer.moves {
            "Change Folder ⇧⌘M"
        } else {
            "Change Folder ⌘D"
        };
        let accept = if transfer.moves {
            "Move ↩"
        } else {
            "Copy ↩"
        };
        // The second click of a double-click never lands on a step that has just
        // opened.
        let footer = overlay::footer(look)
            .child(button("again", again, look).on_click(cx.listener(
                |this, event: &ClickEvent, _, cx| {
                    if event.click_count() == 1 {
                        this.choose_again(cx);
                    }
                },
            )))
            .child(div().flex_1())
            .child(
                button("cancel", "Cancel", look)
                    .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx))),
            )
            .child(
                overlay::primary("accept", accept, ready, look).on_click(cx.listener(
                    |this, event: &ClickEvent, _, cx| {
                        if event.click_count() == 1 {
                            this.accept_transfer(cx);
                        }
                    },
                )),
            );
        let words = vec![
            Word::Plain(format!("{} ", transfer.verb())),
            Word::Name(transfer.name()),
        ];
        vec![
            overlay::title(&words, "Step 2 of 2", width, look, window).into_any_element(),
            strip.render(&[], width, look, window).into_any_element(),
            details.into_any_element(),
            footer.into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(label: &str) -> io::Result<Self> {
            let path = std::env::temp_dir()
                .canonicalize()?
                .join(format!("ferrum-transfer-{label}-{}", std::process::id()));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }

        fn transfer(&self, name: &str, moves: bool) -> Transfer {
            let path = self.0.join(name);
            let parent = path.parent().unwrap().metadata().unwrap();
            Transfer {
                source: Source {
                    inode: path.symlink_metadata().unwrap().ino(),
                    parent: (parent.dev(), parent.ino()),
                    path,
                },
                moves,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_destination_is_checked_before_anything_happens() -> io::Result<()> {
        let root = Fixture::new("check")?;
        let path = |name: &str| root.0.join(name);
        fs::create_dir_all(path("album/inside"))?;
        fs::create_dir(path("target"))?;
        fs::write(path("notes"), "text")?;
        symlink("target", path("shortcut"))?;
        let notes = root.transfer("notes", false);
        let ready = check(&notes, &path("target")).unwrap();
        assert_eq!(ready.folder, path("target"));
        assert_eq!(ready.about.0, "Size");
        // A link leads to the folder itself.
        assert_eq!(
            check(&notes, &path("shortcut")).unwrap().folder,
            path("target")
        );
        let why = |transfer: &Transfer, to: &str| check(transfer, &path(to)).unwrap_err();
        assert!(why(&notes, "").contains("already in this folder"));
        assert!(why(&notes, "gone").contains("not available"));
        assert!(why(&notes, "notes").contains("not a folder"));
        let album = root.transfer("album", true);
        assert!(why(&album, "album").contains("inside itself"));
        assert!(why(&album, "album/inside").contains("inside itself"));
        assert_eq!(check(&album, &path("target")).unwrap().about.1, "1 item");

        // A name that is taken blocks it, even by a link that leads nowhere.
        fs::write(path("target/notes"), "other")?;
        let old = fs::File::options().write(true).open(path("target/notes"))?;
        old.set_modified(std::time::UNIX_EPOCH)?;
        assert!(why(&notes, "target").contains("an older one from"));
        symlink("nowhere", path("target/album"))?;
        assert!(why(&album, "target").contains("already has an item"));

        // Another file that takes the name of the source is never used instead.
        fs::remove_file(path("target/notes"))?;
        fs::rename(path("notes"), path("moved"))?;
        assert!(why(&notes, "target").contains("changed"));
        fs::write(path("notes"), "replacement")?;
        assert!(why(&notes, "target").contains("changed"));
        Ok(())
    }

    #[test]
    fn the_strip_says_what_return_does() -> io::Result<()> {
        let root = Fixture::new("strip")?;
        fs::create_dir(root.0.join("target"))?;
        fs::write(root.0.join("notes"), "text")?;
        for moves in [false, true] {
            let transfer = root.transfer("notes", moves);
            let folder = root.0.join("target");
            let check = check(&transfer, &folder);
            let mut confirm = Confirm {
                transfer,
                folder: folder.clone(),
                text: String::new(),
                check: Some(check),
                _work: Task::ready(()),
            };
            let strip = intent(&confirm, None);
            let operation = strip.action.clone().unwrap();
            assert_eq!(matches!(operation, Operation::Move(..)), moves);
            assert_eq!(operation.source(), Some(&*root.0.join("notes")));
            assert_eq!(operation.target(), Some(&*folder.join("notes")));
            assert!(strip.text().starts_with(confirm.transfer.verb()));
            // A running change, a refusal and an unfinished check stop it.
            let clash = intent(&confirm, Some("notes is still being copied.".into()));
            assert!(clash.action.is_none());
            confirm.check = Some(Err("No.".into()));
            assert!(intent(&confirm, None).action.is_none());
            confirm.check = None;
            assert!(intent(&confirm, None).action.is_none());
        }
        Ok(())
    }
}
