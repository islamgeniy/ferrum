use super::Browser;
use std::{
    fs, io,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread,
};

pub(super) enum Scan {
    Open(PathBuf),
    Enter(PathBuf, bool),
    Revisit(PathBuf, bool),
    Reveal(PathBuf, bool, u64),
    List(PathBuf, bool),
}

impl Scan {
    pub(super) fn run(self) -> io::Result<Browser> {
        match self {
            Self::Open(path) => Browser::open(path),
            Self::List(path, hidden) => Browser::scan(path, hidden),
            Self::Reveal(path, hidden, inode) => {
                let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
                let folder = Self::Revisit(parent.to_owned(), hidden).run()?;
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
            Self::Revisit(path, hidden) => {
                // History records canonical paths. A link replacing any component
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
                        "Нельзя открыть символическую ссылку",
                    ));
                }
                Browser::scan(path, hidden)
            }
        }
    }
}

#[derive(Default)]
struct Mailbox {
    pending: Option<Scan>,
    completed: Option<io::Result<Browser>>,
    closed: bool,
}

/// One active scan and at most one pending scan. The displayed listing
/// changes only when poll accepts a successful result.
pub struct BackgroundBrowser {
    current: Option<Browser>,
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

    fn start(
        path: PathBuf,
        notify: impl Fn() + Send + 'static,
        mut scan: impl FnMut(Scan) -> io::Result<Browser> + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new((
            Mutex::new(Mailbox {
                pending: Some(Scan::Open(path)),
                ..Mailbox::default()
            }),
            Condvar::new(),
        ));
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("ferrum-scan".into())
            .spawn(move || {
                let (lock, ready) = &*worker;
                loop {
                    let job = {
                        let mut state = ready
                            .wait_while(lock.lock().unwrap(), |s| !s.closed && s.pending.is_none())
                            .unwrap();
                        if state.closed {
                            return;
                        }
                        state.pending.take().unwrap()
                    };
                    let result = scan(job);
                    let mut state = lock.lock().unwrap();
                    // Only this worker consumes pending, so any queued job is newer.
                    if state.closed || state.pending.is_some() {
                        drop(state);
                        continue;
                    }
                    state.completed = Some(result);
                    drop(state);
                    notify();
                }
            })?;
        Ok(Self {
            current: None,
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
        self.enqueue(Scan::Revisit(path, hidden));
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

    fn enqueue(&self, job: Scan) {
        let (lock, ready) = &*self.shared;
        let mut state = lock.lock().unwrap();
        state.pending = Some(job);
        let obsolete = state.completed.take();
        drop(state);
        ready.notify_one();
        drop(obsolete);
    }

    pub fn poll(&mut self) -> Option<io::Result<()>> {
        let result = self.shared.0.lock().unwrap().completed.take()?;
        Some(result.map(|browser| self.current = Some(browser)))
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
                    Scan::Enter(..) | Scan::Revisit(..) | Scan::Reveal(..) => {
                        panic!("unexpected directory selection")
                    }
                };
                Ok(Browser {
                    directory_id: (0, 0),
                    path,
                    entries: Vec::new(),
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
}
