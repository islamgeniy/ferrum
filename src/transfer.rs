//! Copy and Move in two steps: choose a folder, then look at both paths and
//! confirm. Dropped items start at the second step.
use super::{
    overlay::{Strip, Word},
    theme::Look,
    work::{Claim, Request, Step},
    *,
};
use ferrum::{operations::Operation, unfinished::fold};
use gpui::{AnyElement, Task};
use std::{collections::HashSet, fs, os::unix::fs::MetadataExt, sync::Arc};

type Identity = (u64, u64);

/// An item with its identity at the moment somebody chose it. Another item that
/// takes its name later is never copied or moved instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pub(super) path: PathBuf,
    pub(super) parent: Identity,
    pub(super) inode: u64,
}

impl Source {
    pub(super) fn name(&self) -> String {
        commands::folder_name(&self.path)
    }

    /// The item, if it is still the one that somebody chose.
    fn read(&self) -> Option<fs::Metadata> {
        let item = fs::symlink_metadata(&self.path).ok()?;
        let parent = self.path.parent()?.metadata().ok()?;
        let same = (parent.dev(), parent.ino()) == self.parent && item.ino() == self.inode;
        same.then_some(item)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Transfer {
    /// Never empty. They may be many, so clones share them.
    pub(super) sources: Arc<[Source]>,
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

    fn several(&self) -> bool {
        self.sources.len() > 1
    }

    /// The name of the item, or how many there are.
    pub(super) fn name(&self) -> String {
        match &self.sources[..] {
            [source] => source.name(),
            sources => bar::items(sources.len()),
        }
    }

    /// The folder that has all of them now.
    fn home(&self) -> Option<&Path> {
        let home = self.sources.first()?.path.parent()?;
        let mut others = self.sources.iter().skip(1);
        others
            .all(|source| source.path.parent() == Some(home))
            .then_some(home)
    }

    fn operations(&self, folder: &Path) -> Vec<Operation> {
        let operation = |source: &Source| {
            let target = folder.join(source.path.file_name()?);
            let source = source.path.clone();
            Some(if self.moves {
                Operation::Move(source, target)
            } else {
                Operation::Copy(source, target)
            })
        };
        self.sources.iter().filter_map(operation).collect()
    }

    fn request(&self, ready: &Ready) -> Request {
        let steps = self.operations(&ready.folder).into_iter();
        let steps = steps.zip(self.sources.iter());
        Request {
            steps: steps
                .map(|(operation, source)| Step {
                    operation,
                    directory_id: source.parent,
                    inode: Some(source.inode),
                })
                .collect(),
            destination_id: Some(ready.id),
        }
    }
}

/// What the check of a destination found.
#[derive(Clone, Debug)]
struct Ready {
    /// Where the items go, without links.
    folder: PathBuf,
    id: Identity,
    /// Lines about the items: a label and a text.
    about: Vec<(&'static str, String)>,
    /// To find out quickly whether a running change uses the same items.
    claim: Arc<Claim>,
}

/// Look at the items and their destination. Err says why nothing can happen. One
/// problem with one item stops all of them. This reads them, so it runs on a
/// worker.
fn check(transfer: &Transfer, folder: &Path) -> Result<Ready, String> {
    let here = commands::folder_name(folder);
    let missing = |_: io::Error| format!("{here} is not available.");
    let several = transfer.several();
    // With one item, there is no need to say which.
    let which = |source: &Source, one: &str| match several {
        true => source.name(),
        false => one.to_owned(),
    };
    let mut items = Vec::with_capacity(transfer.sources.len());
    for source in transfer.sources.iter() {
        let changed = || {
            let which = which(source, "The item");
            format!("{which} changed. Reload its folder and start again.")
        };
        items.push((source, source.read().ok_or_else(changed)?));
    }
    let folder = folder.canonicalize().map_err(missing)?;
    let meta = folder.metadata().map_err(missing)?;
    if !meta.is_dir() {
        return Err(format!("{here} is not a folder."));
    }
    let id = (meta.dev(), meta.ino());
    let above: Vec<Identity> = folder
        .ancestors()
        .filter_map(|above| above.metadata().ok())
        .map(|above| (above.dev(), above.ino()))
        .collect();
    let mut names = HashSet::new();
    let mut taken = Vec::new();
    for (source, item) in &items {
        if id == source.parent {
            let which = which(source, "The item");
            return Err(format!("{which} is already in this folder."));
        }
        if item.is_dir() && above.contains(&(item.dev(), item.ino())) {
            let which = which(source, "A folder");
            return Err(format!("{which} cannot go inside itself."));
        }
        let name = source.path.file_name().unwrap_or_default();
        if !names.insert(fold(Path::new(name))) {
            return Err(format!("Two of the items are named {}.", source.name()));
        }
        match fs::symlink_metadata(folder.join(name)) {
            Ok(other) => taken.push((source, item, other)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(recovery::describe(&here, &error)),
        }
    }
    let clock = Clock::now();
    let date = |meta: &fs::Metadata| {
        let nanoseconds = meta.mtime().saturating_mul(1_000_000_000);
        clock.mention(nanoseconds.saturating_add(meta.mtime_nsec()), false)
    };
    match &taken[..] {
        [] => {}
        [(source, ..)] if several => {
            return Err(format!(
                "{here} already has an item named {}.",
                source.name()
            ));
        }
        [(_, item, other)] => {
            let age =
                match (other.mtime(), other.mtime_nsec()).cmp(&(item.mtime(), item.mtime_nsec())) {
                    _ if !(other.is_file() && item.is_file()) => "",
                    std::cmp::Ordering::Less => "an older one ",
                    std::cmp::Ordering::Greater => "a newer one ",
                    std::cmp::Ordering::Equal => "also ",
                };
            return Err(format!(
                "{here} already has an item with this name, {age}from {}.",
                date(other)
            ));
        }
        _ => {
            let names: Vec<_> = taken.iter().map(|(source, ..)| source.name()).collect();
            let names = bar::names(&names, 3);
            return Err(format!("{here} already has items named {names}."));
        }
    }
    let about = match &items[..] {
        [(source, item)] if item.is_dir() => {
            let count = fs::read_dir(&source.path).map(Iterator::count);
            let count = count.map_or_else(|_| "Not known".into(), bar::items);
            vec![("Inside", count)]
        }
        [(_, item)] if item.is_symlink() => vec![("Kind", "Link. It stays a link.".into())],
        [(_, item)] => {
            let size = columns::bytes(item.len());
            vec![("Size", format!("{size}, modified {}", date(item)))]
        }
        _ => {
            let names: Vec<_> = transfer.sources.iter().map(Source::name).collect();
            let sizes = items.iter().map(|(_, item)| {
                let size = item.is_file().then_some(item.len());
                (item.is_dir(), size)
            });
            let size = several::weigh(sizes).map(|size| ("Size", size));
            let names = ("Items", bar::names(&names, 5));
            [names].into_iter().chain(size).collect()
        }
    };
    let claim = Arc::new(Claim::of(&transfer.operations(&folder)));
    Ok(Ready {
        folder,
        id,
        about,
        claim,
    })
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

/// What Return does now: use this folder, or nothing. `clash` is a running change
/// that uses the same items.
fn intent(confirm: &Confirm, clash: Option<String>) -> Strip<PathBuf> {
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
            let home = transfer.home().map(commands::folder_name);
            let home = home.unwrap_or_else(|| "their folders".into());
            let now = match (transfer.moves, transfer.several()) {
                (true, false) => "Move it now. It leaves ",
                (true, true) => "Move them now. They leave ",
                (false, false) => "Copy it now. The original stays in ",
                (false, true) => "Copy them now. The originals stay in ",
            };
            Strip::does(
                vec![
                    Word::Plain(now.into()),
                    Word::Name(home),
                    Word::Plain(".".into()),
                ],
                ready.folder.clone(),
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
        self.work.read(cx).clash(&ready.claim)
    }

    /// Return or the button. The destination is checked once more, because it may
    /// have changed while the question was open.
    pub(super) fn accept_transfer(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = &self.confirm else {
            return;
        };
        let clash = self.clash(confirm, cx);
        if intent(confirm, clash).action.is_none() {
            return;
        }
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
            let request = confirm.transfer.request(&ready);
            let what = confirm.transfer.verb();
            this.close_overlay(cx);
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
        // One item has a path of its own. Several share the paths of the folders.
        let (from, to_line) = match &transfer.sources[..] {
            [source] => {
                let name = source.path.file_name().unwrap_or_default();
                (short(&source.path), short(&to.join(name)))
            }
            _ => {
                let home = transfer.home().map(short);
                (home.unwrap_or_else(|| "Several folders".into()), short(to))
            }
        };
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
                match transfer.several() {
                    true => format!("{here} has no items with these names."),
                    false => format!("{here} has no item with this name."),
                },
            ),
        };
        let about = match &confirm.check {
            Some(Ok(ready)) => ready.about.as_slice(),
            _ => &[],
        };
        let about = about
            .iter()
            .map(|(label, text)| line(label, text.clone(), false));
        let details = div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .px(px(14.))
            .py(px(12.))
            .line_height(look.names() + px(5.))
            .child(line("From", from, false))
            .child(line("To", to_line, true))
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
            self.several(&[name], moves)
        }

        fn several(&self, names: &[&str], moves: bool) -> Transfer {
            let source = |name: &&str| {
                let path = self.0.join(name);
                let parent = path.parent().unwrap().metadata().unwrap();
                Source {
                    inode: path.symlink_metadata().unwrap().ino(),
                    parent: (parent.dev(), parent.ino()),
                    path,
                }
            };
            Transfer {
                sources: names.iter().map(source).collect(),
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
        assert_eq!(ready.about[0].0, "Size");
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
        assert_eq!(check(&album, &path("target")).unwrap().about[0].1, "1 item");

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
    fn one_problem_stops_all_items() -> io::Result<()> {
        let root = Fixture::new("several")?;
        let path = |name: &str| root.0.join(name);
        fs::create_dir_all(path("album/inside"))?;
        fs::create_dir(path("target"))?;
        for name in ["a", "b", "c", "d", "e", "album/a"] {
            fs::write(path(name), name)?;
        }
        let all = root.several(&["a", "b", "c", "d", "e", "album"], false);
        let ready = check(&all, &path("target")).unwrap();
        let about = ready
            .about
            .iter()
            .map(|(label, text)| format!("{label} {text}"));
        assert_eq!(
            about.collect::<Vec<_>>(),
            ["Items a, b, c, d, e and album", "Size 5 B without folders"]
        );
        assert_eq!((all.name(), all.home()), ("6 items".into(), Some(&*root.0)));
        let request = all.request(&ready);
        assert_eq!(request.steps.len(), 6);
        let last = &request.steps[5];
        assert_eq!(last.operation.target(), Some(&*path("target/album")));
        assert_eq!(last.inode, Some(path("album").metadata()?.ino()));
        assert_eq!(request.destination_id, Some(ready.id));

        // The message names the items in the way.
        let why = |transfer: &Transfer, to: &str| check(transfer, &path(to)).unwrap_err();
        fs::write(path("target/C"), "other")?;
        assert!(why(&all, "target").ends_with("already has an item named c."));
        fs::write(path("target/e"), "other")?;
        assert!(why(&all, "target").ends_with("already has items named c and e."));
        assert_eq!(why(&all, "album"), "album cannot go inside itself.");
        assert_eq!(why(&all, ""), "a is already in this folder.");
        // Items from two folders can want the same name.
        let twins = root.several(&["a", "album/a"], false);
        assert_eq!(why(&twins, "target"), "Two of the items are named a.");
        assert_eq!(twins.home(), None);
        fs::remove_file(path("b"))?;
        fs::write(path("b"), "replacement")?;
        assert!(why(&all, "target").starts_with("b changed."));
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
            assert_eq!(strip.action.as_ref(), Some(&folder));
            let Some(Ok(ready)) = &confirm.check else {
                panic!("the folder is ready");
            };
            let request = confirm.transfer.request(ready);
            let operation = &request.steps[0].operation;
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
