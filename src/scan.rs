use super::{read, shown, Browser};
use std::{
    collections::HashMap,
    fs, io,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread,
};

pub(super) enum Scan {
    Open(PathBuf),
    Enter(PathBuf, bool),
    Recover(PathBuf, bool),
    Reveal(PathBuf, bool, u64),
    List(PathBuf, bool),
    Go(PathBuf, bool),
}

impl Scan {
    pub(super) fn run(self) -> io::Result<Browser> {
        match self {
            Self::Open(path) => Browser::open(path),
            // Somebody asked for this path by name, so a link may lead there.
            Self::Go(path, hidden) => Browser::scan(path.canonicalize()?, hidden),
            Self::Recover(path, hidden) => {
                // Never redirect through a replacement link on the way up.
                // Keep scanning on this worker so a slow mount cannot block the UI.
                let path = std::path::absolute(path)?;
                let mut last = io::ErrorKind::NotFound.into();
                for ancestor in path.ancestors().skip(1) {
                    match Self::List(ancestor.to_owned(), hidden).run() {
                        Ok(listing) => return Ok(listing),
                        Err(error) => last = error,
                    }
                }
                Err(last)
            }
            Self::Reveal(path, hidden, inode) => {
                let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
                let folder = Self::List(parent.to_owned(), hidden).run()?;
                let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
                if !folder
                    .entries()
                    .iter()
                    .any(|entry| entry.name == name && entry.inode == inode)
                {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "Search result changed. Try again.",
                    ));
                }
                Ok(folder)
            }
            Self::List(path, hidden) => {
                // Listings use canonical paths. A link replacing any component
                // must not silently redirect a previous visit to another folder.
                if path.canonicalize()? != path {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Folder path changed. Open the folder again.",
                    ));
                }
                Browser::scan(path, hidden)
            }
            Self::Enter(path, hidden) => {
                // A cached directory may have been replaced since the last scan.
                if fs::symlink_metadata(&path)?.is_symlink() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "This folder is a link now. Reload to see what changed.",
                    ));
                }
                Self::List(path, hidden).run()
            }
        }
    }
}

/// Sizes and dates that a listing still lacks. The worker reads them once the
/// names are on screen.
struct Missing {
    path: PathBuf,
    directory_id: (u64, u64),
    hidden: bool,
    scan: u64,
    inodes: Vec<u64>,
}

/// What a large listing learns about an item after its name.
#[derive(Clone, Copy, Default)]
struct Detail {
    size: Option<u64>,
    modified: Option<i64>,
    created: Option<i64>,
    added: Option<i64>,
}

/// One for each row of the listing made by `scan`.
struct Details {
    scan: u64,
    rows: Vec<Detail>,
}

impl Missing {
    fn of(browser: &Browser, scan: u64) -> Option<Self> {
        (!browser.detailed).then(|| Self {
            path: browser.path.clone(),
            directory_id: browser.directory_id,
            hidden: browser.hidden,
            scan,
            inodes: browser.entries.iter().map(|entry| entry.inode).collect(),
        })
    }

    /// None if `go_on` said to stop, or if the folder is no longer the same.
    fn read(&self, mut go_on: impl FnMut() -> bool) -> io::Result<Option<Details>> {
        let Some(items) = read::details(&self.path, shown(&self.path, self.hidden), |_| go_on())?
        else {
            return Ok(None);
        };
        let folder = fs::symlink_metadata(&self.path)?;
        if (folder.dev(), folder.ino()) != self.directory_id {
            return Err(io::ErrorKind::NotFound.into());
        }
        // Names that share an inode are one file, so they share these too.
        let found: HashMap<_, _> = items
            .into_iter()
            .map(|item| {
                let detail = Detail {
                    size: item.size,
                    modified: item.modified,
                    created: item.created,
                    added: item.added,
                };
                (item.inode, detail)
            })
            .collect();
        let rows = self.inodes.iter();
        Ok(Some(Details {
            scan: self.scan,
            rows: rows
                .map(|inode| found.get(inode).copied().unwrap_or_default())
                .collect(),
        }))
    }
}

/// Keep the sizes and dates on screen while a large folder is read again. Its
/// details arrive soon after. The two listings differ in a few rows at most, or
/// this gives up.
fn keep_details(old: &Browser, new: &mut Browser) {
    if new.detailed || old.directory_id != new.directory_id || old.order != new.order {
        return;
    }
    let mut rows = old.entries.iter().peekable();
    let mut missing = 0;
    for entry in &mut new.entries {
        let known = rows
            .clone()
            .take(8)
            .position(|row| row.inode == entry.inode);
        let Some(skip) = known else {
            missing += 1;
            if missing > 64 {
                return;
            }
            continue;
        };
        if let Some(row) = rows.nth(skip) {
            (entry.size, entry.modified) = (row.size, row.modified);
            (entry.created, entry.added) = (row.created, row.added);
        }
    }
}

#[derive(Default)]
struct Mailbox {
    pending: Option<Scan>,
    completed: Option<(u64, io::Result<Browser>)>,
    details: Option<Details>,
    closed: bool,
}

/// One active scan and at most one pending scan. The displayed listing
/// changes only when poll accepts a successful result.
pub struct BackgroundBrowser {
    current: Option<Browser>,
    /// Which scan made the current listing.
    scan: u64,
    initial: PathBuf,
    refreshing: bool,
    stale: bool,
    shared: Arc<(Mutex<Mailbox>, Condvar)>,
}

impl BackgroundBrowser {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        Self::open_with_notify(path, || {})
    }

    /// The callback runs on the worker thread and should only wake the UI.
    /// A later request may supersede the result before the UI polls.
    pub fn open_with_notify(path: PathBuf, notify: impl Fn() + Send + 'static) -> io::Result<Self> {
        Self::start(path, notify, Scan::run)
    }

    /// A worker with nothing to do until `list` names a folder.
    pub fn waiting(notify: impl Fn() + Send + 'static) -> io::Result<Self> {
        Self::begin(PathBuf::new(), None, notify, Scan::run)
    }

    fn start(
        path: PathBuf,
        notify: impl Fn() + Send + 'static,
        scan: impl FnMut(Scan) -> io::Result<Browser> + Send + 'static,
    ) -> io::Result<Self> {
        let first = Scan::Open(path.clone());
        Self::begin(path, Some(first), notify, scan)
    }

    fn begin(
        path: PathBuf,
        pending: Option<Scan>,
        notify: impl Fn() + Send + 'static,
        mut scan: impl FnMut(Scan) -> io::Result<Browser> + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new((
            Mutex::new(Mailbox {
                pending,
                ..Mailbox::default()
            }),
            Condvar::new(),
        ));
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("ferrum-scan".into())
            .spawn(move || {
                let (lock, ready) = &*worker;
                let mut missing: Option<Missing> = None;
                for number in 1.. {
                    let job = {
                        let mut state = ready
                            .wait_while(lock.lock().unwrap(), |s| {
                                !s.closed && s.pending.is_none() && missing.is_none()
                            })
                            .unwrap();
                        if state.closed {
                            return;
                        }
                        state.pending.take()
                    };
                    let Some(job) = job else {
                        // Nothing else to do, so complete the listing on screen.
                        // A request interrupts this at the next system call.
                        let wanted = missing.take();
                        let idle = || {
                            let state = lock.lock().unwrap();
                            !state.closed && state.pending.is_none()
                        };
                        match wanted.as_ref().map(|wanted| wanted.read(idle)) {
                            Some(Ok(Some(details))) => {
                                lock.lock().unwrap().details = Some(details);
                                notify();
                            }
                            // The scan that interrupted this may fail and leave
                            // the listing on screen, so try again after it.
                            Some(Ok(None)) => missing = wanted,
                            _ => {}
                        }
                        continue;
                    };
                    let result = scan(job);
                    let next = result.as_ref().ok().map(|b| Missing::of(b, number));
                    let mut state = lock.lock().unwrap();
                    // Only this worker consumes pending, so any queued job is newer.
                    if state.closed || state.pending.is_some() {
                        drop(state);
                        continue;
                    }
                    state.completed = Some((number, result));
                    drop(state);
                    if let Some(next) = next {
                        missing = next;
                    }
                    notify();
                }
            })?;
        Ok(Self {
            current: None,
            scan: 0,
            initial: path,
            refreshing: true,
            stale: false,
            shared,
        })
    }

    pub fn current(&self) -> Option<&Browser> {
        self.current.as_ref()
    }

    /// Resolve commands against the displayed listing, never a pending scan.
    pub fn request(&mut self, command: &str) -> io::Result<()> {
        let browser = self.current().ok_or(io::ErrorKind::WouldBlock)?;
        self.enqueue(browser.plan(command)?);
        Ok(())
    }

    /// Navigate to a parent breadcrumb of the displayed directory.
    pub fn ancestor(&mut self, path: PathBuf) -> io::Result<()> {
        let browser = self.current().ok_or(io::ErrorKind::WouldBlock)?;
        if !browser.path().ancestors().skip(1).any(|a| a == path) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.enqueue(Scan::List(path, browser.hidden));
        Ok(())
    }

    /// Restore a previously displayed canonical folder on the scan worker.
    pub fn revisit(&mut self, path: PathBuf, hidden: bool) -> io::Result<()> {
        if self.current.is_none() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.enqueue(Scan::List(path, hidden));
        Ok(())
    }

    /// List a folder that is on screen in another listing. A newer call takes the
    /// place of one that has not started.
    pub fn list(&mut self, path: PathBuf, hidden: bool) {
        self.enqueue(Scan::List(path, hidden));
    }

    /// Go to a folder that somebody chose by its path.
    pub fn go(&mut self, path: PathBuf) -> io::Result<()> {
        let hidden = self.current().ok_or(io::ErrorKind::WouldBlock)?.hidden;
        self.enqueue(Scan::Go(path, hidden));
        Ok(())
    }

    /// Reveal a search hit only if it still belongs to this tree and listing.
    pub fn reveal(&mut self, relative: &std::path::Path, inode: u64) -> io::Result<()> {
        let browser = self.current().ok_or(io::ErrorKind::WouldBlock)?;
        if relative.as_os_str().is_empty()
            || !relative.components().all(|part| {
                matches!(part, std::path::Component::Normal(name)
                if browser.hidden || !name.as_encoded_bytes().starts_with(b"."))
            })
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.enqueue(Scan::Reveal(
            browser.path().join(relative),
            browser.hidden,
            inode,
        ));
        Ok(())
    }

    /// A failed rescan leaves the old listing visible for reference only.
    pub fn stale(&self) -> bool {
        self.stale
    }

    /// Explicitly leave a missing subtree, including after a failed first open.
    pub fn recover_parent(&mut self) {
        let (path, hidden) = self
            .current()
            .map_or((&self.initial, false), |b| (&b.path, b.hidden));
        self.enqueue(Scan::Recover(path.clone(), hidden));
    }

    fn enqueue(&mut self, job: Scan) {
        self.refreshing =
            matches!(&job, Scan::List(path, _) if self.current().is_some_and(|b| b.path() == path));
        let (lock, ready) = &*self.shared;
        let mut state = lock.lock().unwrap();
        state.pending = Some(job);
        let obsolete = state.completed.take();
        drop(state);
        ready.notify_one();
        drop(obsolete);
    }

    pub fn poll(&mut self) -> Option<io::Result<()>> {
        let (scan, result) = self.shared.0.lock().unwrap().completed.take()?;
        Some(match result {
            Ok(mut browser) => {
                if let Some(old) = &self.current {
                    keep_details(old, &mut browser);
                }
                self.current = Some(browser);
                self.scan = scan;
                self.stale = false;
                Ok(())
            }
            Err(error) => {
                self.stale |= self.refreshing;
                Err(error)
            }
        })
    }

    /// Add sizes and dates that arrived after the names. Rows do not move. True
    /// if there were any for this listing.
    pub fn poll_details(&mut self) -> bool {
        let details = {
            let mut state = self.shared.0.lock().unwrap();
            state.details.take_if(|details| details.scan <= self.scan)
        };
        let (Some(details), Some(browser)) = (details, &mut self.current) else {
            return false;
        };
        if details.scan != self.scan {
            return false;
        }
        for (entry, detail) in browser.entries.iter_mut().zip(details.rows) {
            entry.size = detail.size.filter(|_| entry.kind.is_file());
            entry.modified = detail.modified;
            entry.created = detail.created;
            entry.added = detail.added;
        }
        browser.detailed = true;
        true
    }
}

impl Drop for BackgroundBrowser {
    fn drop(&mut self) {
        // Do not wait for a blocked filesystem call on the caller's thread.
        self.shared.0.lock().unwrap().closed = true;
        self.shared.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    const TIMEOUT: Duration = Duration::from_secs(5);

    fn listing(path: &str) -> io::Result<Browser> {
        Ok(Browser {
            directory_id: (0, 0),
            path: path.into(),
            entries: Vec::new(),
            order: crate::order::Order::new(crate::order::Column::Name),
            detailed: true,
            hidden: false,
        })
    }

    #[test]
    fn coalesces_requests_and_discards_stale_success_and_error() -> io::Result<()> {
        let (started, jobs) = mpsc::channel();
        let (finish, results) = mpsc::channel();
        let (wake, notified) = mpsc::channel();
        let caller = thread::current().id();
        let mut browser = BackgroundBrowser::start(
            "/root/child".into(),
            move || wake.send(()).unwrap(),
            move |job| {
                assert_ne!(thread::current().id(), caller);
                started.send(job).unwrap();
                results.recv_timeout(TIMEOUT).unwrap()
            },
        )?;

        assert!(matches!(jobs.recv_timeout(TIMEOUT).unwrap(), Scan::Open(_)));
        assert!(browser.current().is_none());
        assert_eq!(
            browser.request("r").unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        finish.send(listing("/root/child")).unwrap();
        notified.recv_timeout(TIMEOUT).unwrap();
        browser.poll().unwrap()?;

        for stale in [listing("/obsolete"), Err(io::ErrorKind::NotFound.into())] {
            browser.request("..")?;
            assert!(matches!(
                jobs.recv_timeout(TIMEOUT).unwrap(),
                Scan::List(_, false)
            ));
            browser.request("h")?;
            browser.request("r")?;
            finish.send(stale).unwrap();
            assert!(matches!(
                jobs.recv_timeout(TIMEOUT).unwrap(),
                Scan::List(path, false) if path == std::path::Path::new("/root/child")
            ));
            assert!(browser.poll().is_none());
            assert!(notified.try_recv().is_err());
            finish.send(listing("/root/child")).unwrap();
            notified.recv_timeout(TIMEOUT).unwrap();
            browser.poll().unwrap()?;
        }

        // Supersede a completed result before the UI consumes its notification.
        browser.request("..")?;
        jobs.recv_timeout(TIMEOUT).unwrap();
        finish.send(listing("/root")).unwrap();
        notified.recv_timeout(TIMEOUT).unwrap();
        browser.request("h")?;
        jobs.recv_timeout(TIMEOUT).unwrap();
        assert!(browser.poll().is_none());
        finish
            .send(Err(io::ErrorKind::PermissionDenied.into()))
            .unwrap();
        notified.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(
            browser.poll().unwrap().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            browser.current().unwrap().path(),
            std::path::Path::new("/root/child")
        );
        assert!(!browser.current().unwrap().hidden);
        assert!(browser.poll().is_none());
        Ok(())
    }

    #[test]
    fn breadcrumbs_only_accept_parents_and_preserve_hidden_files() -> io::Result<()> {
        let (wake, notified) = mpsc::channel();
        let mut browser = BackgroundBrowser::start(
            "/root/child/leaf".into(),
            move || wake.send(()).unwrap(),
            |job| {
                let (path, hidden) = match job {
                    Scan::Open(path) => (path, true),
                    Scan::List(path, hidden) => (path, hidden),
                    Scan::Enter(..) | Scan::Recover(..) | Scan::Reveal(..) | Scan::Go(..) => {
                        panic!("unexpected directory selection")
                    }
                };
                Ok(Browser {
                    directory_id: (0, 0),
                    path,
                    entries: Vec::new(),
                    order: crate::order::Order::new(crate::order::Column::Name),
                    detailed: true,
                    hidden,
                })
            },
        )?;
        notified.recv_timeout(TIMEOUT).unwrap();
        browser.poll().unwrap()?;
        for invalid in ["", "/roo", "/root/child/leaf", "/root/sibling", "/root/.."] {
            assert_eq!(
                browser.ancestor(invalid.into()).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        browser.ancestor("/root".into())?;
        notified.recv_timeout(TIMEOUT).unwrap();
        browser.poll().unwrap()?;
        let current = browser.current().unwrap();
        assert_eq!(current.path(), std::path::Path::new("/root"));
        assert!(current.hidden);
        Ok(())
    }

    #[test]
    fn disconnected_tree_can_reload_or_recover_to_nearest_parent() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-remount-{}", std::process::id()));
        fs::create_dir(&root)?;
        let volume = root.join("volume");
        let offline = root.join("offline");
        let leaf = volume.join("projects/deep");
        fs::create_dir_all(&leaf)?;
        fs::write(leaf.join(".marker"), "keep")?;
        let (wake, notified) = mpsc::channel();
        let mut browser =
            BackgroundBrowser::open_with_notify(leaf.clone(), move || wake.send(()).unwrap())?;
        let wait = |b: &mut BackgroundBrowser| {
            notified.recv_timeout(TIMEOUT).unwrap();
            b.poll().unwrap()
        };
        wait(&mut browser)?;
        browser.request("h")?;
        wait(&mut browser)?;
        fs::rename(&volume, &offline)?;
        browser.request("r")?;
        assert_eq!(
            wait(&mut browser).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(browser.stale());
        assert_eq!(browser.current().unwrap().entries()[0].name, ".marker");
        fs::rename(&offline, &volume)?;
        browser.request("r")?;
        wait(&mut browser)?;
        assert!(!browser.stale());
        assert_eq!(browser.current().unwrap().path(), leaf);
        fs::rename(&volume, &offline)?;
        std::os::unix::fs::symlink(&offline, &volume)?;
        browser.request("r")?;
        assert_eq!(
            wait(&mut browser).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(browser.stale());
        browser.recover_parent();
        wait(&mut browser)?;
        assert!(!browser.stale());
        assert_eq!(browser.current().unwrap().path(), root);
        assert!(browser.current().unwrap().hidden());
        fs::remove_dir_all(root)
    }

    #[test]
    fn startup_on_missing_volume_can_recover() -> io::Result<()> {
        let root = std::env::temp_dir().canonicalize()?;
        let leaf = root.join(format!("missing-volume-{}/sub/leaf", std::process::id()));
        let (wake, notified) = mpsc::channel();
        let mut browser =
            BackgroundBrowser::open_with_notify(leaf, move || wake.send(()).unwrap())?;
        notified.recv_timeout(TIMEOUT).unwrap();
        assert!(browser.poll().unwrap().is_err());
        browser.recover_parent();
        notified.recv_timeout(TIMEOUT).unwrap();
        browser.poll().unwrap()?;
        assert_eq!(browser.current().unwrap().path(), root);
        assert!(!browser.stale());
        Ok(())
    }

    #[test]
    fn opening_a_missing_path_reports_failure_asynchronously() -> io::Result<()> {
        let (wake, notified) = mpsc::channel();
        let mut browser = BackgroundBrowser::open_with_notify(PathBuf::new(), move || {
            wake.send(()).unwrap();
        })?;
        notified.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(
            browser.poll().unwrap().unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(browser.current().is_none());
        Ok(())
    }

    fn large_folder(label: &str, count: usize) -> io::Result<PathBuf> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-{label}-{}", std::process::id()));
        fs::create_dir(&root)?;
        for i in 0..count {
            fs::write(root.join(format!("file {i}")), vec![b'x'; i % 7])?;
        }
        Ok(root)
    }

    #[test]
    fn large_folders_show_names_first_and_then_the_same_rows_with_details() -> io::Result<()> {
        let root = large_folder("names-first", crate::LARGE * 3)?;
        let (tx, rx) = mpsc::channel();
        let mut browser = BackgroundBrowser::open_with_notify(root.clone(), move || {
            let _ = tx.send(());
        })?;
        rx.recv_timeout(TIMEOUT).unwrap();
        browser.poll().unwrap()?;
        let listing = browser.current().unwrap();
        assert!(!listing.detailed());
        assert!(listing.entries().iter().all(|e| e.size.is_none()));
        let names = |browser: &BackgroundBrowser| -> Vec<_> {
            let entries = browser.current().unwrap().entries();
            entries.iter().map(|e| e.name.clone()).collect()
        };
        let before = names(&browser);
        assert_eq!(before[10], "file 10");

        rx.recv_timeout(TIMEOUT).unwrap();
        assert!(browser.poll().is_none());
        assert!(browser.poll_details());
        assert!(!browser.poll_details());
        assert_eq!(names(&browser), before);
        let listing = browser.current().unwrap();
        assert!(listing.detailed());
        for (i, entry) in listing.entries().iter().enumerate() {
            assert_eq!(entry.size, Some(i as u64 % 7));
            assert!(entry.modified.is_some());
            // The same as when all of it is read at once.
            let item = crate::describe(&root.join(&entry.name)).unwrap();
            assert!(entry.created.is_some() || cfg!(not(target_os = "macos")));
            assert_eq!((entry.created, entry.added), (item.created, item.added));
        }
        fs::remove_dir_all(root)
    }

    #[test]
    fn details_never_reach_another_listing_and_return_after_a_failed_scan() -> io::Result<()> {
        let root = large_folder("interrupted", crate::LARGE * 2)?;
        fs::create_dir(root.join("inside"))?;
        let (tx, rx) = mpsc::channel();
        let mut browser = BackgroundBrowser::open_with_notify(root.clone(), move || {
            let _ = tx.send(());
        })?;
        rx.recv_timeout(TIMEOUT).unwrap();
        browser.poll().unwrap()?;

        // Leave at once. Details of the first folder must not land in this one.
        browser.request("1")?;
        while browser.poll().is_none() {
            rx.recv_timeout(TIMEOUT).unwrap();
        }
        assert_eq!(browser.current().unwrap().path(), root.join("inside"));
        assert!(!browser.poll_details());

        // A failed scan keeps the large listing, which still gets its details.
        browser.ancestor(root.clone())?;
        while browser.poll().is_none() {
            rx.recv_timeout(TIMEOUT).unwrap();
        }
        fs::remove_dir(root.join("inside"))?;
        browser.request("1")?;
        while !browser.poll().is_some_and(|result| result.is_err()) {
            rx.recv_timeout(TIMEOUT).unwrap();
        }
        while !browser.current().unwrap().detailed() {
            browser.poll_details();
            let _ = rx.recv_timeout(Duration::from_millis(20));
        }
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_date_order_waits_for_the_details() -> io::Result<()> {
        use crate::order::{set, Column, Order};
        let root = large_folder("by-size", crate::LARGE * 2)?;
        set(&root, Order::new(Column::Size));
        let listing = Browser::open(root.clone())?;
        assert!(listing.detailed());
        assert_eq!(listing.order().column, Column::Size);
        assert_eq!(listing.entries()[0].size, Some(6));
        fs::remove_dir_all(root)
    }
}
