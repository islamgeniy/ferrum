//! User-requested Git snapshots, scoped to one displayed directory.
use super::{theme::Colors, *};
use std::{
    collections::HashMap,
    ffi::OsString,
    io::Read,
    os::unix::ffi::OsStrExt,
    process::{Command, Stdio},
};

pub(super) enum Snapshot {
    Loading { _task: gpui::Task<()> },
    Ready(Report),
    Failed(String),
}

pub(super) struct Report {
    branch: String,
    changes: usize,
    deleted: usize,
    rows: HashMap<OsString, Mark>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mark {
    Staged,
    Modified,
    Both,
    Untracked,
    Conflict,
    Deleted,
    Mixed,
}

impl Mark {
    fn parse(code: &[u8]) -> Self {
        match code {
            b"??" => Self::Untracked,
            b"DD" | b"AA" | [b'U', _] | [_, b'U'] => Self::Conflict,
            [b'D', _] | [_, b'D'] => Self::Deleted,
            [b' ', _] => Self::Modified,
            [_, b' '] => Self::Staged,
            _ => Self::Both,
        }
    }
    fn merge(self, other: Self) -> Self {
        if self == other {
            self
        } else if [self, other].contains(&Self::Conflict) {
            Self::Conflict
        } else {
            Self::Mixed
        }
    }
    fn label(self, colors: &Colors) -> (&'static str, u32) {
        match self {
            Self::Staged => ("Staged", colors.ok),
            Self::Modified => ("Modified", colors.warn),
            Self::Both => ("Staged + edits", colors.warn),
            Self::Untracked => ("Untracked", colors.text2),
            Self::Conflict => ("Conflict", colors.danger),
            Self::Deleted => ("Deleted", colors.danger),
            Self::Mixed => ("Changes", colors.accent),
        }
    }
}

fn git(folder: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let mut child = Command::new("/usr/bin/git")
        .current_dir(folder)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > LIMIT {
        let _ = child.kill();
        let _ = child.wait();
        read?;
        return Err(io::Error::other("Git output exceeds 8 MiB"));
    }
    if !child.wait()?.success() {
        return Err(io::Error::other(
            "Git unavailable here. Open a working tree and check permissions.",
        ));
    }
    Ok(bytes)
}

fn load(folder: &Path) -> io::Result<Report> {
    let prefix = git(folder, &["rev-parse", "--show-prefix"])?;
    let bytes = git(
        folder,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--branch",
            "--no-renames",
            "--ignore-submodules=all",
            "--untracked-files=normal",
            "--",
            ".",
        ],
    )?;
    parse(prefix.strip_suffix(b"\n").unwrap_or(&prefix), &bytes)
}

// With -z even a subfolder request reports repository-relative native names.
// --no-renames represents a rename as deletion + addition, one path per record.
fn parse(prefix: &[u8], bytes: &[u8]) -> io::Result<Report> {
    let invalid = || io::Error::other("Unexpected Git output");
    let mut records = bytes.split(|&b| b == 0);
    let branch = records
        .next()
        .and_then(|r| r.strip_prefix(b"## "))
        .ok_or_else(invalid)?;
    let mut report = Report {
        branch: display(OsStr::from_bytes(branch)),
        changes: 0,
        deleted: 0,
        rows: HashMap::new(),
    };
    for record in records.filter(|r| !r.is_empty()) {
        if record.get(2) != Some(&b' ') {
            return Err(invalid());
        }
        let path = record[3..].strip_prefix(prefix).ok_or_else(invalid)?;
        let name = path
            .split(|&b| b == b'/')
            .next()
            .filter(|n| !n.is_empty())
            .ok_or_else(invalid)?;
        let mark = Mark::parse(&record[..2]);
        report.changes += 1;
        report.deleted += usize::from(mark == Mark::Deleted);
        report
            .rows
            .entry(OsStr::from_bytes(name).to_owned())
            .and_modify(|old| *old = old.merge(mark))
            .or_insert(mark);
    }
    Ok(report)
}

impl Snapshot {
    pub(super) fn label(&self, name: &OsStr, colors: &Colors) -> Option<(&'static str, u32)> {
        let Self::Ready(report) = self else {
            return None;
        };
        report.rows.get(name).map(|m| m.label(colors))
    }
    pub(super) fn summary(&self) -> String {
        match self {
            Self::Loading { .. } => "Checking Git…".into(),
            Self::Failed(msg) => msg.clone(),
            Self::Ready(r) => {
                let state = match r.changes {
                    0 => "Clean".into(),
                    1 => "1 change".into(),
                    n => format!("{n} changes"),
                };
                let deleted = if r.deleted > 0 {
                    format!("  ·  {} deleted", r.deleted)
                } else {
                    String::new()
                };
                format!("{}  ·  {state}{deleted}", r.branch)
            }
        }
    }
}

impl Explorer {
    pub(super) fn toggle_git(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.loading || self.browser.current().is_none() {
            return;
        }
        if self.git.take().is_none() {
            self.refresh_git(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let path = self.path().to_owned();
        let worker = cx.background_executor().spawn(async move { load(&path) });
        let task = cx.spawn(async move |view, cx| {
            let result = worker.await;
            let _ = view.update(cx, |this, cx| {
                this.git = Some(match result {
                    Ok(report) => Snapshot::Ready(report),
                    Err(e) => Snapshot::Failed(e.to_string()),
                });
                cx.notify();
            });
        });
        self.git = Some(Snapshot::Loading { _task: task });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn native_paths_and_mixed_children() {
        let r=parse(b"src/",b"## main\0MM src/a b\n.txt\0 M src/dir/test\0?? src/dir/new\0UU src/conflict\0 D src/missing\0A  src/\xff\0").unwrap();
        assert_eq!(r.rows[OsStr::new("a b\n.txt")], Mark::Both);
        assert_eq!(r.rows[OsStr::from_bytes(b"\xff")], Mark::Staged);
        assert_eq!(r.rows[OsStr::new("dir")], Mark::Mixed);
        assert_eq!(r.rows[OsStr::new("conflict")], Mark::Conflict);
        assert_eq!((r.changes, r.deleted), (6, 1));
        assert!(parse(b"src/", b"## main\0?? other/path\0").is_err());
    }
    #[test]
    fn snapshots_real_nested_repo_without_writing_index() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-git-{}", std::process::id()));
        fs::create_dir(&root)?;
        assert!(load(&root).is_err());
        git(&root, &["init", "-q", "-b", "main"])?;
        let sub = root.join("nested folder");
        fs::create_dir(&sub)?;
        fs::write(sub.join("edited"), "a")?;
        fs::write(sub.join("removed"), "b")?;
        git(&root, &["add", "."])?;
        git(
            &root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "base",
            ],
        )?;
        assert_eq!(load(&sub)?.changes, 0);
        fs::write(sub.join("edited"), "longer")?;
        fs::remove_file(sub.join("removed"))?;
        fs::write(sub.join("staged"), "")?;
        git(&sub, &["add", "staged"])?;
        fs::write(sub.join("new"), "")?;
        fs::write(root.join("outside"), "")?;
        let index = root.join(".git/index");
        let before = fs::read(&index)?;
        let r = load(&sub)?;
        assert_eq!(r.branch, "main");
        assert_eq!((r.changes, r.deleted), (4, 1));
        assert_eq!(r.rows[OsStr::new("edited")], Mark::Modified);
        assert_eq!(r.rows[OsStr::new("staged")], Mark::Staged);
        assert_eq!(r.rows[OsStr::new("new")], Mark::Untracked);
        assert_eq!(load(&root)?.rows[OsStr::new("nested folder")], Mark::Mixed);
        assert_eq!(before, fs::read(index)?);
        fs::remove_dir_all(root)
    }
}
