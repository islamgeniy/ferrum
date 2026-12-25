//! Changes to files that run while the window stays usable. There is one list
//! for the window, so two of them can never touch the same item.
use super::*;
use ferrum::{
    operations::Operation,
    unfinished::{self, fold},
};
use gpui::{Entity, EventEmitter, Task, WeakEntity};
use std::{
    ffi::OsString,
    time::{Duration, Instant},
};

/// A change that somebody confirmed, with the identities of the items at the
/// moment they asked for it.
pub(super) struct Request {
    pub(super) operation: Operation,
    pub(super) directory_id: (u64, u64),
    pub(super) inode: Option<u64>,
    /// The folder that receives a copy or a move.
    pub(super) destination_id: Option<(u64, u64)>,
}

impl Request {
    pub(super) fn run(self) -> io::Result<()> {
        self.operation
            .run_checked_to(self.directory_id, self.inode, self.destination_id)
    }
}

/// The paths that a change reads and writes, folded.
#[derive(Debug, Default)]
struct Claim {
    reads: Vec<PathBuf>,
    writes: Vec<PathBuf>,
}

fn touches(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn any_touch(a: &[PathBuf], b: &[PathBuf]) -> bool {
    a.iter().any(|a| b.iter().any(|b| touches(a, b)))
}

impl Claim {
    fn of(operation: &Operation) -> Self {
        let list = |path: Option<&Path>| path.map(fold).into_iter().collect::<Vec<_>>();
        let (source, target) = (list(operation.source()), list(operation.target()));
        match operation {
            Operation::Copy(..) => Self {
                reads: source,
                writes: target,
            },
            _ => Self {
                reads: Vec::new(),
                writes: [source, target].concat(),
            },
        }
    }

    /// One writes the same path as the other reads or writes, or a path inside
    /// or around it. Two copies may read the same item.
    fn conflicts(&self, other: &Self) -> bool {
        any_touch(&self.writes, &other.writes)
            || any_touch(&self.writes, &other.reads)
            || any_touch(&self.reads, &other.writes)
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

struct Running {
    id: u64,
    name: String,
    /// The folder that receives the item.
    place: Option<String>,
    doing: &'static str,
    waiting_for: &'static str,
    claim: Claim,
    since: Instant,
}

/// The last item that was created, copied or moved.
pub(super) struct Outcome {
    pub(super) done: &'static str,
    pub(super) name: String,
    pub(super) place: String,
    target: PathBuf,
    /// Someone went to see it, so the bar stops mentioning it.
    seen: bool,
}

struct Mark {
    folder: PathBuf,
    name: OsString,
    text: &'static str,
}

#[derive(Default)]
pub(super) struct Work {
    running: Vec<Running>,
    last: Option<Outcome>,
    failure: Option<String>,
    marks: Vec<Mark>,
    next: u64,
    clock: Option<Task<()>>,
}

/// A change ended, well or badly. These folders may look different now.
pub(super) struct Finished {
    pub(super) folders: Vec<PathBuf>,
    /// The item that left its place. Tabs inside it have to notice.
    pub(super) gone: Option<PathBuf>,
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

    /// Why a command on this item has to wait, if it does.
    pub(super) fn wait_for(&self, item: &Path, changes: bool) -> Option<&'static str> {
        if self.running.is_empty() {
            return None;
        }
        let item = vec![fold(item)];
        let claim = if changes {
            Claim {
                writes: item,
                ..Claim::default()
            }
        } else {
            Claim {
                reads: item,
                ..Claim::default()
            }
        };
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
    pub(super) fn progress(&self) -> Option<(&'static str, &str, Option<&str>, String, usize)> {
        let slow = |r: &&Running| r.since.elapsed() >= PATIENCE;
        let latest = self.running.iter().rev().find(slow)?;
        let seconds = latest.since.elapsed().as_secs();
        Some((
            latest.doing,
            &latest.name,
            latest.place.as_deref(),
            format!("{}:{:02}", seconds / 60, seconds % 60),
            self.running.iter().filter(slow).count() - 1,
        ))
    }

    /// Items that appeared in this folder since the selection last moved there.
    pub(super) fn marks(&self, folder: &Path) -> Vec<(OsString, &'static str)> {
        let marks = self.marks.iter().filter(|mark| mark.folder == folder);
        marks.map(|mark| (mark.name.clone(), mark.text)).collect()
    }

    pub(super) fn clear_marks(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let count = self.marks.len();
        self.marks.retain(|mark| mark.folder != folder);
        if self.marks.len() != count {
            cx.notify();
        }
    }

    /// Why this change has to wait for another one, if it does.
    pub(super) fn clash(&self, operation: &Operation) -> Option<String> {
        let claim = Claim::of(operation);
        let other = self.running.iter().find(|r| r.claim.conflicts(&claim))?;
        Some(format!(
            "{} is still being {}. Wait for it to finish.",
            other.name, other.waiting_for
        ))
    }

    /// Start a change, unless another one is using the same items.
    pub(super) fn start(
        &mut self,
        request: Request,
        origin: WeakEntity<Explorer>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let operation = &request.operation;
        let claim = Claim::of(operation);
        if let Some(clash) = self.clash(operation) {
            return Err(clash);
        }
        let (doing, _, waiting_for) = words(operation);
        let moves = matches!(operation, Operation::Copy(..) | Operation::Move(..));
        let target = operation.target().map(Path::to_owned);
        let item = target.as_deref().or(operation.source());
        self.next += 1;
        let id = self.next;
        self.running.push(Running {
            id,
            name: item.map(commands::folder_name).unwrap_or_default(),
            place: target
                .as_deref()
                .filter(|_| moves)
                .and_then(Path::parent)
                .map(commands::folder_name),
            doing,
            waiting_for,
            claim,
            since: Instant::now(),
        });
        self.last = None;
        self.failure = None;
        // Hide it before it exists. Only a copy or move can be seen half done.
        let hidden = target.as_deref().filter(|_| moves).map(unfinished::hide);
        let operation = operation.clone();
        let running = cx.background_executor().spawn(async move { request.run() });
        // This belongs to the window. The tab may close before it is done.
        cx.spawn(async move |work, cx| {
            let result = running.await;
            drop(hidden);
            let _ = work.update(cx, |work, cx| {
                work.finish(id, &operation, result, origin, cx)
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
        operation: &Operation,
        result: io::Result<()>,
        origin: WeakEntity<Explorer>,
        cx: &mut Context<Self>,
    ) {
        self.running.retain(|running| running.id != id);
        if self.idle() {
            self.clock = None;
        }
        let (source, target) = (operation.source(), operation.target());
        let name = target
            .or(source)
            .map(commands::folder_name)
            .unwrap_or_default();
        let (_, done, _) = words(operation);
        let leaves = matches!(
            operation,
            Operation::Rename(..) | Operation::Move(..) | Operation::Trash(_)
        );
        let gone = source.filter(|_| leaves && result.is_ok());
        let folders = [source, target].into_iter().flatten();
        let folders = folders.filter_map(Path::parent).map(Path::to_owned);
        cx.emit(Finished {
            folders: folders.collect(),
            gone: gone.map(Path::to_owned),
        });
        cx.notify();

        let place = target.and_then(Path::parent);
        let appeared = match operation {
            Operation::Copy(..) | Operation::Move(..) => Some("Arrived"),
            Operation::NewFile(_) | Operation::NewFolder(_) => Some("New"),
            Operation::Rename(..) | Operation::Trash(_) => None,
        };
        match (result, target, place, appeared) {
            (Ok(()), Some(target), Some(place), Some(text)) => {
                self.marks.push(Mark {
                    folder: place.to_owned(),
                    name: target.file_name().unwrap_or_default().to_owned(),
                    text,
                });
                self.last = Some(Outcome {
                    done,
                    name,
                    place: commands::folder_name(place),
                    target: target.to_owned(),
                    seen: false,
                });
            }
            (Ok(()), ..) => {
                let _ = origin.update(cx, |tab, cx| {
                    let was = source.map(commands::folder_name).unwrap_or_default();
                    let text = match operation {
                        Operation::Rename(..) => format!("Renamed {was} to {name}"),
                        _ => format!("Moved {was} to the Trash"),
                    };
                    tab.notice = Some(text.into());
                    cx.notify();
                });
            }
            (Err(error), ..) => {
                let what = match (operation, place) {
                    (Operation::Copy(..) | Operation::Move(..), Some(place)) => {
                        format!("{name} did not reach {}", commands::folder_name(place))
                    }
                    _ => format!("{name} was not {}", done.to_lowercase()),
                };
                self.failure = Some(if error.kind() == io::ErrorKind::AlreadyExists {
                    format!("{what} · An item with that name already exists there.")
                } else {
                    recovery::describe(&what, &error)
                });
            }
        }
    }
}

/// The list of the window, for its tabs.
pub(super) type Shared = Entity<Work>;

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(operation: Operation) -> Claim {
        Claim::of(&operation)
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
        assert_eq!(work.wait_for(Path::new("/a/album"), true), None);
        work.running.push(Running {
            id: 1,
            name: "album".into(),
            place: None,
            doing: "Copying",
            waiting_for: "copied",
            claim: copy("/a/album", "/b/album"),
            since: Instant::now(),
        });
        let wait = Some("Wait for the copy to finish");
        assert_eq!(work.wait_for(Path::new("/a/album"), true), wait);
        assert_eq!(work.wait_for(Path::new("/a/album"), false), None);
        assert_eq!(work.wait_for(Path::new("/b/album"), false), wait);
        assert_eq!(work.wait_for(Path::new("/a/other"), true), None);
        // A copy that ends at once is never mentioned.
        assert!(work.progress().is_none());
    }
}
