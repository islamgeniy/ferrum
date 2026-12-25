//! Changes to files that run while the window stays usable. There is one list
//! for the window, so two of them can never touch the same item.
use super::*;
use ferrum::{
    operations::Operation,
    unfinished::{self, fold},
};
use gpui::{Entity, EventEmitter, Task, WeakEntity};
use std::{
    collections::{BTreeSet, HashMap},
    ffi::OsString,
    ops::Bound,
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// One item, with the identities of it and its folder at the moment somebody asked
/// for the change.
pub(super) struct Step {
    pub(super) operation: Operation,
    pub(super) directory_id: (u64, u64),
    pub(super) inode: Option<u64>,
}

/// A change that somebody confirmed. All its steps do the same with other items.
pub(super) struct Request {
    pub(super) steps: Vec<Step>,
    /// The folder that receives a copy or a move.
    pub(super) destination_id: Option<(u64, u64)>,
}

/// How far a change got. Steps after the one that failed never started.
#[derive(Debug)]
pub(super) struct Ended {
    done: usize,
    /// The step that failed, and why.
    failure: Option<(usize, io::Error)>,
}

impl Request {
    /// Check every item, and only then change one after another. `done` counts
    /// them for the bar.
    pub(super) fn run(&self, done: &AtomicUsize) -> Ended {
        let to = self.destination_id;
        let steps = || self.steps.iter().enumerate();
        let check = |step: &Step| step.operation.check_to(step.directory_id, step.inode, to);
        let run = |step: &Step| {
            let operation = step.operation.clone();
            operation.run_checked_to(step.directory_id, step.inode, to)
        };
        // One item is checked by its own change.
        let mut failure = steps()
            .filter(|_| self.steps.len() > 1)
            .find_map(|(at, step)| Some((at, check(step).err()?)));
        if failure.is_none() {
            failure = steps().find_map(|(at, step)| {
                let error = run(step).err();
                if error.is_none() {
                    done.store(at + 1, Ordering::Relaxed);
                }
                Some((at, error?))
            });
        }
        Ended {
            done: done.load(Ordering::Relaxed),
            failure,
        }
    }
}

/// Folded paths. They are sorted, so that finding one inside or around another
/// takes no walk through all of them.
#[derive(Debug, Default)]
struct Paths(BTreeSet<PathBuf>);

impl Paths {
    fn touch(&self, path: &Path) -> bool {
        let from = (Bound::Included(path), Bound::Unbounded);
        let mut after = self.0.range::<Path, _>(from);
        path.ancestors().any(|above| self.0.contains(above))
            || after.next().is_some_and(|next| next.starts_with(path))
    }

    fn meet(&self, other: &Self) -> bool {
        let (few, many) = if self.0.len() < other.0.len() {
            (self, other)
        } else {
            (other, self)
        };
        few.0.iter().any(|path| many.touch(path))
    }
}

/// The paths that a change reads and writes.
#[derive(Debug, Default)]
pub(super) struct Claim {
    reads: Paths,
    writes: Paths,
}

impl Claim {
    pub(super) fn of<'a>(operations: impl IntoIterator<Item = &'a Operation>) -> Self {
        let mut claim = Self::default();
        for operation in operations {
            if let Some(source) = operation.source() {
                let paths = match operation {
                    Operation::Copy(..) => &mut claim.reads,
                    _ => &mut claim.writes,
                };
                paths.0.insert(fold(source));
            }
            claim.writes.0.extend(operation.target().map(fold));
        }
        claim
    }

    /// One writes the same path as the other reads or writes, or a path inside
    /// or around it. Two copies may read the same item.
    fn conflicts(&self, other: &Self) -> bool {
        self.writes.meet(&other.writes)
            || self.writes.meet(&other.reads)
            || self.reads.meet(&other.writes)
    }
}

/// How each kind of change is described: while it runs, once it is done, and
/// what others have to wait for.
fn words(operation: &Operation) -> (&'static str, &'static str, &'static str) {
    match operation {
        Operation::NewFile(_) | Operation::NewFolder(_) => ("Creating", "Created", "created"),
        Operation::Rename(..) => ("Renaming", "Renamed", "renamed"),
        Operation::Copy(..) => ("Copying", "Copied", "copied"),
        Operation::Move(..) => ("Moving", "Moved", "moved"),
        Operation::Trash(_) => ("Moving to Trash", "Moved to Trash", "moved to the Trash"),
    }
}

/// The name of the item, as it is after the change.
fn name(step: &Step) -> String {
    let item = step.operation.target().or(step.operation.source());
    item.map(commands::folder_name).unwrap_or_default()
}

/// The name of one item, or how many there are.
fn title(steps: &[Step]) -> String {
    match steps {
        [step] => name(step),
        _ => bar::items(steps.len()),
    }
}

/// What went wrong, and with several items how far it got.
fn trouble(steps: &[Step], done: usize, at: usize, error: &io::Error) -> String {
    let Some(step) = steps.get(at) else {
        return recovery::describe("The change stopped", error);
    };
    let operation = &step.operation;
    let done_word = words(operation).1;
    let place = operation.target().and_then(Path::parent);
    let what = match (operation, place) {
        (Operation::Copy(..) | Operation::Move(..), Some(place)) => {
            let place = commands::folder_name(place);
            format!("{} did not reach {place}", name(step))
        }
        _ => format!("{} was not {}", name(step), done_word.to_lowercase()),
    };
    let mut text = if error.kind() == io::ErrorKind::AlreadyExists {
        format!("{what} · An item with that name already exists there.")
    } else {
        recovery::describe(&what, error)
    };
    if steps.len() == 1 {
        return text;
    }
    if !text.ends_with('.') {
        text.push('.');
    }
    let names = |steps: &[Step]| {
        let names: Vec<_> = steps.iter().map(name).collect();
        bar::names(&names, 3)
    };
    let word = done_word.to_lowercase();
    text + &match done {
        0 => format!(" None of the {} was {word}.", bar::items(steps.len())),
        _ => format!(
            " {done_word}: {}. Not {word}: {}.",
            names(&steps[..done]),
            names(&steps[done..])
        ),
    }
}

struct Running {
    id: u64,
    name: String,
    count: usize,
    /// How many of them are done.
    done: Arc<AtomicUsize>,
    /// The folder that receives the item.
    place: Option<String>,
    doing: &'static str,
    waiting_for: &'static str,
    claim: Claim,
    since: Instant,
}

/// The last items that were created, copied or moved.
pub(super) struct Outcome {
    pub(super) done: &'static str,
    /// Its name, or how many there are.
    pub(super) name: String,
    pub(super) place: String,
    /// The first of them.
    target: PathBuf,
    /// Someone went to see it, so the bar stops mentioning it.
    seen: bool,
}

impl Outcome {
    pub(super) fn first(&self) -> String {
        commands::folder_name(&self.target)
    }
}

/// What the list says beside items that just appeared, by name.
pub(super) type Marks = HashMap<OsString, &'static str>;

#[derive(Default)]
pub(super) struct Work {
    running: Vec<Running>,
    last: Option<Outcome>,
    failure: Option<String>,
    marks: HashMap<PathBuf, Rc<Marks>>,
    next: u64,
    clock: Option<Task<()>>,
}

/// A change ended, well or badly. These folders may look different now.
pub(super) struct Finished {
    pub(super) folders: BTreeSet<PathBuf>,
    /// The items that left their places. Tabs inside them have to notice.
    pub(super) gone: Vec<PathBuf>,
}

impl EventEmitter<Finished> for Work {}

impl Work {
    pub(super) fn idle(&self) -> bool {
        self.running.is_empty()
    }

    pub(super) fn failure(&self) -> Option<&String> {
        self.failure.as_ref()
    }

    /// Take the most important message out of the bar.
    pub(super) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.failure.take().is_none() {
            if let Some(last) = &mut self.last {
                last.seen = true;
            }
        }
        cx.notify();
    }

    /// The last result, and whether the bar should still mention it.
    pub(super) fn last(&self) -> Option<(&Outcome, bool)> {
        self.last.as_ref().map(|last| (last, !last.seen))
    }

    /// Where the last result is. It counts as seen from now on.
    pub(super) fn show_last(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        let last = self.last.as_mut()?;
        last.seen = true;
        cx.notify();
        Some(last.target.clone())
    }

    /// Why a command on these items has to wait, if it does.
    pub(super) fn wait_for(
        &self,
        items: impl Iterator<Item = PathBuf>,
        changes: bool,
    ) -> Option<&'static str> {
        if self.running.is_empty() {
            return None;
        }
        let mut claim = Claim::default();
        let paths = if changes {
            &mut claim.writes
        } else {
            &mut claim.reads
        };
        paths.0.extend(items.map(|item| fold(&item)));
        let clash = self.running.iter().find(|r| r.claim.conflicts(&claim))?;
        Some(match clash.doing {
            "Copying" => "Wait for the copy to finish",
            "Moving" => "Wait for the move to finish",
            _ => "Wait for the last change to finish",
        })
    }

    /// The running change for the bar: what it does, its item, where to, the time
    /// it has taken and how many others there are. Quick ones are not worth a
    /// mention.
    pub(super) fn progress(&self) -> Option<(&'static str, String, Option<&str>, String, usize)> {
        let slow = |r: &&Running| r.since.elapsed() >= PATIENCE;
        let latest = self.running.iter().rev().find(slow)?;
        let seconds = latest.since.elapsed().as_secs();
        let name = match latest.count {
            1 => latest.name.clone(),
            count => {
                let now = (latest.done.load(Ordering::Relaxed) + 1).min(count);
                format!("{} of {}", bar::grouped(now), latest.name)
            }
        };
        Some((
            latest.doing,
            name,
            latest.place.as_deref(),
            format!("{}:{:02}", seconds / 60, seconds % 60),
            self.running.iter().filter(slow).count() - 1,
        ))
    }

    /// Items that appeared in this folder since the selection last moved there.
    pub(super) fn marks(&self, folder: &Path) -> Rc<Marks> {
        self.marks.get(folder).cloned().unwrap_or_default()
    }

    pub(super) fn clear_marks(&mut self, folder: &Path, cx: &mut Context<Self>) {
        if self.marks.remove(folder).is_some() {
            cx.notify();
        }
    }

    /// Why this change has to wait for another one, if it does.
    pub(super) fn clash(&self, claim: &Claim) -> Option<String> {
        let other = self.running.iter().find(|r| r.claim.conflicts(claim))?;
        Some(format!(
            "{} {} still being {}. Wait for it to finish.",
            other.name,
            if other.count == 1 { "is" } else { "are" },
            other.waiting_for
        ))
    }

    /// Start a change, unless another one is using the same items.
    pub(super) fn start(
        &mut self,
        request: Request,
        origin: WeakEntity<Explorer>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let operations = || request.steps.iter().map(|step| &step.operation);
        let Some(first) = operations().next() else {
            return Ok(());
        };
        let claim = Claim::of(operations());
        if let Some(clash) = self.clash(&claim) {
            return Err(clash);
        }
        let (doing, _, waiting_for) = words(first);
        let moves = matches!(first, Operation::Copy(..) | Operation::Move(..));
        let place = first.target().filter(|_| moves).and_then(Path::parent);
        self.next += 1;
        let id = self.next;
        let done = Arc::new(AtomicUsize::new(0));
        self.running.push(Running {
            id,
            name: title(&request.steps),
            count: request.steps.len(),
            done: done.clone(),
            place: place.map(commands::folder_name),
            doing,
            waiting_for,
            claim,
            since: Instant::now(),
        });
        self.last = None;
        self.failure = None;
        // Hide them before they exist. Only a copy or move can be seen half done.
        let targets = operations().filter_map(Operation::target);
        let hidden = moves.then(|| unfinished::hide(targets));
        let request = Arc::new(request);
        let running = cx.background_executor().spawn({
            let request = request.clone();
            async move { request.run(&done) }
        });
        // This belongs to the window. The tab may close before it is done.
        cx.spawn(async move |work, cx| {
            let ended = running.await;
            drop(hidden);
            let _ = work.update(cx, |work, cx| {
                work.finish(id, &request.steps, ended, origin, cx)
            });
        })
        .detach();
        self.tick(cx);
        cx.notify();
        Ok(())
    }

    /// Keep the time in the bar current while anything runs. This starts over with
    /// each change, so that a new one shows up as soon as it is slow.
    fn tick(&mut self, cx: &mut Context<Self>) {
        self.clock = Some(cx.spawn(async move |work, cx| {
            let mut pause = PATIENCE;
            loop {
                cx.background_executor().timer(pause).await;
                pause = Duration::from_secs(1);
                let more = work.update(cx, |work, cx| {
                    cx.notify();
                    !work.idle()
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn finish(
        &mut self,
        id: u64,
        steps: &[Step],
        ended: Ended,
        origin: WeakEntity<Explorer>,
        cx: &mut Context<Self>,
    ) {
        self.running.retain(|running| running.id != id);
        if self.idle() {
            self.clock = None;
        }
        let Some(first) = steps.first().map(|step| &step.operation) else {
            return;
        };
        let changed = &steps[..ended.done];
        let leaves = matches!(
            first,
            Operation::Rename(..) | Operation::Move(..) | Operation::Trash(_)
        );
        let gone = changed.iter().filter(|_| leaves);
        let gone = gone.filter_map(|step| step.operation.source());
        let paths = steps.iter().map(|step| &step.operation);
        let paths = paths.flat_map(|operation| [operation.source(), operation.target()]);
        let folders = paths.flatten().filter_map(Path::parent);
        cx.emit(Finished {
            folders: folders.map(Path::to_owned).collect(),
            gone: gone.map(Path::to_owned).collect(),
        });
        cx.notify();

        let appeared = match first {
            Operation::Copy(..) | Operation::Move(..) => Some("Arrived"),
            Operation::NewFile(_) | Operation::NewFolder(_) => Some("New"),
            Operation::Rename(..) | Operation::Trash(_) => None,
        };
        let place = first.target().and_then(Path::parent);
        if let (Some(text), Some(place), false) = (appeared, place, changed.is_empty()) {
            let marks = self.marks.entry(place.to_owned()).or_default();
            let marks = Rc::make_mut(marks);
            for target in changed.iter().filter_map(|step| step.operation.target()) {
                marks.insert(target.file_name().unwrap_or_default().to_owned(), text);
            }
            self.last = Some(Outcome {
                done: words(first).1,
                name: title(changed),
                place: commands::folder_name(place),
                target: first.target().unwrap_or(place).to_owned(),
                seen: false,
            });
        }
        if let Some((at, error)) = ended.failure {
            self.failure = Some(trouble(steps, ended.done, at, &error));
        } else if appeared.is_none() {
            let _ = origin.update(cx, |tab, cx| {
                let was = first.source().map(commands::folder_name);
                let now = title(steps);
                tab.notice = Some(match first {
                    Operation::Rename(..) => {
                        format!("Renamed {} to {now}", was.unwrap_or_default()).into()
                    }
                    _ => format!("Moved {now} to the Trash").into(),
                });
                cx.notify();
            });
        }
    }
}

/// The list of the window, for its tabs.
pub(super) type Shared = Entity<Work>;

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(operation: Operation) -> Claim {
        Claim::of([&operation])
    }

    fn copy(from: &str, to: &str) -> Claim {
        claim(Operation::Copy(from.into(), to.into()))
    }

    fn moving(from: &str, to: &str) -> Claim {
        claim(Operation::Move(from.into(), to.into()))
    }

    #[test]
    fn changes_to_the_same_items_never_overlap() {
        let running = copy("/a/album", "/b/album");
        for (other, clash) in [
            // The same item, and items inside or around it.
            (moving("/a/album", "/c/album"), true),
            (moving("/a/album/one.jpg", "/c/one.jpg"), true),
            (moving("/a", "/c/a"), true),
            (claim(Operation::Trash("/a/album".into())), true),
            (claim(Operation::NewFile("/a/album/new".into())), true),
            (claim(Operation::NewFolder("/b/album".into())), true),
            (claim(Operation::Trash("/b".into())), true),
            (copy("/b/album", "/c/album"), true),
            (copy("/c/album", "/b/album"), true),
            // Reading the same item twice changes nothing.
            (copy("/a/album", "/c/album"), false),
            (copy("/a/album/one.jpg", "/c/one.jpg"), false),
            // Neighbors, and names that only start the same.
            (copy("/a/other", "/b/other"), false),
            (claim(Operation::NewFile("/b/new".into())), false),
            (claim(Operation::Trash("/a/album 2".into())), false),
        ] {
            assert_eq!(running.conflicts(&other), clash, "{other:?}");
            assert_eq!(other.conflicts(&running), clash, "{other:?}");
        }
    }

    #[test]
    fn another_spelling_is_still_the_same_item() {
        let running = moving("/Work/Отчёт", "/Done/Отчёт");
        assert!(running.conflicts(&claim(Operation::Trash("/work/ОТЧЕ\u{308}Т".into()))));
        assert!(running.conflicts(&claim(Operation::NewFile("/done/отчёт".into()))));
        assert!(!running.conflicts(&claim(Operation::NewFile("/done/отчет".into()))));
    }

    #[test]
    fn commands_on_items_in_use_wait() {
        let mut work = Work::default();
        let wait_for = |work: &Work, path: &str, changes| {
            work.wait_for(
                [PathBuf::from("/a/first"), path.into()].into_iter(),
                changes,
            )
        };
        assert_eq!(wait_for(&work, "/a/album", true), None);
        work.running.push(Running {
            id: 1,
            name: "album".into(),
            count: 1,
            done: Arc::default(),
            place: None,
            doing: "Copying",
            waiting_for: "copied",
            claim: copy("/a/album", "/b/album"),
            since: Instant::now(),
        });
        let wait = Some("Wait for the copy to finish");
        assert_eq!(wait_for(&work, "/a/album", true), wait);
        assert_eq!(wait_for(&work, "/a/album", false), None);
        assert_eq!(wait_for(&work, "/b/album", false), wait);
        assert_eq!(wait_for(&work, "/a/other", true), None);
        // A copy that ends at once is never mentioned.
        assert!(work.progress().is_none());
        // With several, the bar says which one it is at.
        let long = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        let running = work.running.remove(0);
        work.running.push(Running {
            name: "3 items".into(),
            count: 3,
            done: Arc::new(1.into()),
            since: long,
            ..running
        });
        assert_eq!(work.progress().unwrap().1, "2 of 3 items");
        let clash = work.clash(&copy("/b/album", "/c/album")).unwrap();
        assert!(clash.starts_with("3 items are still being copied"));
    }

    #[test]
    fn many_paths_are_compared_quickly() {
        let copies = |to: &str| -> Vec<_> {
            let copy = |i| Operation::Copy(format!("/from/{i}").into(), format!("{to}/{i}").into());
            (0..100_000).map(copy).collect()
        };
        let (one, other) = (Claim::of(&copies("/to")), Claim::of(&copies("/there")));
        let start = Instant::now();
        assert!(!one.conflicts(&other));
        assert!(one.conflicts(&claim(Operation::Trash("/from/99999".into()))));
        assert!(one.conflicts(&claim(Operation::Trash("/from".into()))));
        assert!(!one.conflicts(&claim(Operation::Trash("/from/100000".into()))));
        assert!(start.elapsed() < Duration::from_secs(20));
    }

    struct Fixture(PathBuf);

    impl Fixture {
        /// Files with their own names inside, and an empty folder `to`.
        fn new(label: &str, names: &[&str]) -> io::Result<Self> {
            let path = std::env::temp_dir()
                .canonicalize()?
                .join(format!("ferrum-work-{label}-{}", std::process::id()));
            std::fs::create_dir_all(path.join("to"))?;
            for name in names {
                std::fs::write(path.join(name), name)?;
            }
            Ok(Self(path))
        }

        fn request(&self, names: &[&str], moves: bool) -> Request {
            use std::os::unix::fs::MetadataExt;
            let id = |path: &Path| {
                let meta = path.symlink_metadata().unwrap();
                (meta.dev(), meta.ino())
            };
            let step = |name: &&str| {
                let (from, to) = (self.0.join(name), self.0.join("to").join(name));
                Step {
                    directory_id: id(&self.0),
                    inode: Some(id(&from).1),
                    operation: if moves {
                        Operation::Move(from, to)
                    } else {
                        Operation::Copy(from, to)
                    },
                }
            };
            Request {
                steps: names.iter().map(step).collect(),
                destination_id: Some(id(&self.0.join("to"))),
            }
        }

        fn there(&self) -> Vec<String> {
            let items = std::fs::read_dir(self.0.join("to")).unwrap();
            let name = |item: io::Result<std::fs::DirEntry>| item.unwrap().file_name();
            let mut names: Vec<_> = items
                .map(|item| name(item).into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn one_problem_stops_a_change_of_several_items_before_it_starts() -> io::Result<()> {
        let root = Fixture::new("before", &["a", "b", "c"])?;
        for moves in [false, true] {
            // The last name is taken.
            std::fs::write(root.0.join("to/c"), "other")?;
            let request = root.request(&["a", "b", "c"], moves);
            let ended = request.run(&AtomicUsize::new(0));
            let (at, error) = ended.failure.unwrap();
            assert_eq!((ended.done, at), (0, 2));
            assert_eq!(root.there(), ["c"]);
            assert_eq!(std::fs::read(root.0.join("to/c"))?, b"other");
            let text = trouble(&request.steps, 0, at, &error);
            assert!(text.starts_with("c did not reach to · An item with that name"));
            assert!(text.contains(". None of the 3 items was "), "{text}");
            std::fs::remove_file(root.0.join("to/c"))?;

            // One was replaced after it was selected.
            let request = root.request(&["a", "b"], moves);
            std::fs::write(root.0.join("new"), "new")?;
            std::fs::rename(root.0.join("new"), root.0.join("b"))?;
            let ended = request.run(&AtomicUsize::new(0));
            assert_eq!((ended.done, ended.failure.unwrap().0), (0, 1));
            assert!(root.there().is_empty());
        }
        Ok(())
    }

    #[test]
    fn a_change_that_stops_halfway_says_what_arrived() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let names = ["a", "b", "c", "d"];
        let root = Fixture::new("halfway", &names)?;
        // Nobody may read this one, which shows only when it is copied.
        let locked = root.0.join("c");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000))?;
        let request = root.request(&names, false);
        let count = AtomicUsize::new(0);
        let ended = request.run(&count);
        let (at, error) = ended.failure.unwrap();
        assert_eq!((ended.done, at, count.load(Ordering::Relaxed)), (2, 2, 2));
        assert_eq!(root.there(), ["a", "b"]);
        let text = trouble(&request.steps, ended.done, at, &error);
        assert!(text.starts_with("c did not reach to · "), "{text}");
        let end = " Copied: a and b. Not copied: c and d.";
        assert!(text.ends_with(end), "{text}");
        for name in names {
            assert!(root.0.join(name).exists(), "every original is still there");
        }

        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600))?;
        let request = root.request(&["c", "d"], true);
        let ended = request.run(&AtomicUsize::new(0));
        assert!(ended.failure.is_none() && ended.done == 2);
        assert_eq!(root.there(), names);
        assert!(!root.0.join("c").exists() && !root.0.join("d").exists());
        Ok(())
    }
}
