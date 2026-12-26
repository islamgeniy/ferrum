//! Search on the whole Mac: what Ferrum read from the disk itself, together with
//! what Spotlight knows.
use super::{
    disk::{self, Disk},
    search::{Dated, Hit, Query, Results, Wanted},
};
use std::{
    cmp::Reverse,
    collections::HashSet,
    ffi::OsStr,
    io::{self, Read},
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// Nobody reads more results than this.
const MOST: usize = 5_000;
/// Wait this long for another letter before asking.
const PAUSE: Duration = Duration::from_millis(120);

/// A text inside the quotes of a Spotlight query.
fn quoted(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if matches!(c, '"' | '\\' | '*' | '?') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn moment(seconds: i64) -> String {
    // SAFETY: `tm` is plain data, and the call fills it in.
    let mut time: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::gmtime_r(&seconds, &mut time) };
    format!(
        "$time.iso({:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z)",
        time.tm_year + 1900,
        time.tm_mon + 1,
        time.tm_mday,
        time.tm_hour,
        time.tm_min,
        time.tm_sec
    )
}

/// The question in Spotlight's own language. Upper and lower case and accents make
/// no difference.
fn question(wanted: &Wanted) -> String {
    use ferrum::kinds::Group;
    let ends = |ending: &str| format!("kMDItemFSName == \"*{}\"cd", quoted(ending));
    let any = |parts: Vec<String>| format!("({})", parts.join(" || "));
    let mut parts = Vec::new();
    if !wanted.text.is_empty() {
        parts.push(format!("kMDItemFSName == \"*{}*\"cd", quoted(&wanted.text)));
    }
    if !wanted.endings.is_empty() {
        parts.push(any(wanted.endings.iter().map(|end| ends(end)).collect()));
    }
    match wanted.group {
        None => {}
        Some(Group::Folders) => parts.push("kMDItemContentType == \"public.folder\"".into()),
        Some(Group::Apps) => {
            parts.push("kMDItemContentType == \"com.apple.application-bundle\"".into())
        }
        Some(group) => {
            let endings = group.endings();
            parts.push(any(endings.map(|end| ends(&format!(".{end}"))).collect()));
        }
    }
    if let Some(since) = wanted.since {
        let date = match wanted.dated {
            Dated::Modified => "kMDItemFSContentChangeDate",
            Dated::Created => "kMDItemFSCreationDate",
            Dated::Added => "kMDItemDateAdded",
        };
        parts.push(format!("{date} >= {}", moment(since)));
    }
    parts.join(" && ")
}

/// Ends the search when it is dropped.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Whether there is something to read within a moment.
fn ready(file: &impl AsRawFd) -> bool {
    let mut poll = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: One descriptor, which stays open during the call.
    unsafe { libc::poll(&mut poll, 1, 50) > 0 }
}

/// Describe one result. Items that disappeared or cannot be seen are left out.
fn hit(path: &[u8]) -> Option<Hit> {
    let path = Path::new(OsStr::from_bytes(path));
    let item = ferrum::describe(path)?;
    Some(Hit {
        package: item.kind.is_dir() && ferrum::packages::is_package(path),
        path: path.to_owned(),
        kind: item.kind,
        inode: item.inode,
        modified: item.modified,
        created: item.created,
        added: item.added,
        size: item.size,
    })
}

/// Ask Spotlight. None if `stop` said that the answer is not wanted any more.
fn spotlight(wanted: &Wanted, stop: &mut impl FnMut() -> bool) -> io::Result<Option<Vec<Hit>>> {
    let child = Command::new("/usr/bin/mdfind")
        .arg("-0")
        .arg(question(wanted))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut child = Running(child);
    let mut out = child.0.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let mut text = Vec::new();
    let mut found = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        if stop() {
            return Ok(None);
        }
        if !ready(&out) {
            continue;
        }
        let read = out.read(&mut buffer)?;
        if read == 0 {
            if !child.0.wait()?.success() {
                return Err(io::Error::other("Spotlight did not answer"));
            }
            break;
        }
        found += buffer[..read].iter().filter(|byte| **byte == 0).count();
        text.extend_from_slice(&buffer[..read]);
        if found >= MOST {
            break;
        }
    }
    let paths = text.split(|byte| *byte == 0).take(MOST);
    describe(paths.filter(|path| !path.is_empty()), stop)
}

fn describe<'a>(
    paths: impl Iterator<Item = &'a [u8]>,
    stop: &mut impl FnMut() -> bool,
) -> io::Result<Option<Vec<Hit>>> {
    let mut hits = Vec::new();
    for (i, path) in paths.enumerate() {
        if i % 256 == 0 && stop() {
            return Ok(None);
        }
        hits.extend(hit(path));
    }
    Ok(Some(hits))
}

/// Names that start with the text come first, and then the newest.
fn rank(hits: &mut [Hit], query: &Query, wanted: &Wanted) {
    let start = ferrum::matching::loose(&wanted.text);
    hits.sort_by_cached_key(|hit| {
        let name = hit.path.file_name().unwrap_or_default();
        let name = ferrum::matching::loose(&name.to_string_lossy());
        let date = match query.since.map(|_| query.dated) {
            Some(Dated::Created) => hit.created,
            Some(Dated::Added) => hit.added,
            _ => hit.modified,
        };
        (!name.starts_with(&start), Reverse(date))
    });
}

/// Search the disk and ask Spotlight, which also knows the folders of macOS and
/// of apps. `show` gets everything that is known so far, up to three times. It
/// ends early once `stop` says that the answer is not wanted any more.
pub(super) fn find(
    query: &Query,
    mut stop: impl FnMut() -> bool,
    mut show: impl FnMut(Results),
) -> io::Result<()> {
    let wanted = Wanted::new(query);
    let start = Instant::now();
    while start.elapsed() < PAUSE {
        if stop() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut known = HashSet::new();
    let mut hits: Vec<Hit> = Vec::new();
    let mut cut = false;
    let mut searched = 0;
    let mut skipped = 0;
    let mut add = |new: Vec<Hit>, hits: &mut Vec<Hit>| {
        let new = new.into_iter();
        hits.extend(new.filter(|hit| known.insert(hit.path.clone())));
    };
    let on_disk = |disk: &Disk, stop: &mut dyn FnMut() -> bool| {
        let mut stop = || stop();
        let (found, more) = disk.find(&wanted, MOST, &mut stop)?;
        let paths = found.iter().map(|path| path.as_os_str().as_bytes());
        let hits = describe(paths, &mut stop).ok()??;
        Some((hits, more))
    };
    // What was read last answers at once, even if some of it is out of date.
    let (last, mut reading) = disk::now();
    if let Some(disk) = &last {
        let Some((found, more)) = on_disk(disk, &mut stop) else {
            return Ok(());
        };
        (cut, searched, skipped) = (more, disk.len(), disk.skipped);
        add(found, &mut hits);
        rank(&mut hits, query, &wanted);
        show(results(&hits, searched, skipped, cut, true));
    }
    // Without Spotlight there is still the disk.
    match spotlight(&wanted, &mut stop) {
        Ok(Some(found)) => {
            cut |= found.len() >= MOST;
            add(found, &mut hits);
        }
        Ok(None) => return Ok(()),
        Err(_) => {}
    }
    rank(&mut hits, query, &wanted);
    if reading || last.is_none() {
        show(results(&hits, searched, skipped, cut, true));
        while reading {
            if stop() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
            (_, reading) = disk::now();
        }
        if let (Some(disk), _) = disk::now() {
            let Some((found, more)) = on_disk(&disk, &mut stop) else {
                return Ok(());
            };
            cut |= more;
            (searched, skipped) = (disk.len(), disk.skipped);
            // Files that are gone since the last reading are not described again.
            hits.retain(|hit| hit.path.symlink_metadata().is_ok());
            add(found, &mut hits);
            rank(&mut hits, query, &wanted);
        }
    }
    show(results(&hits, searched, skipped, cut, false));
    Ok(())
}

fn results(hits: &[Hit], searched: usize, skipped: usize, cut: bool, reading: bool) -> Results {
    Results {
        hits: hits.iter().take(MOST).cloned().collect(),
        indexed: searched.max(hits.len()),
        skipped,
        cut: cut || hits.len() > MOST,
        reading,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Since;
    use ferrum::kinds::Group;

    fn asked(query: Query) -> String {
        question(&Wanted::new(&query))
    }

    #[test]
    fn questions_say_what_was_typed_and_nothing_else() {
        assert_eq!(asked("Plan b".into()), r#"kMDItemFSName == "*Plan b*"cd"#);
        assert_eq!(
            asked("plan .pdf".into()),
            r#"kMDItemFSName == "*plan*"cd && (kMDItemFSName == "*.pdf"cd)"#
        );
        // Quotes and stars in a name cannot change the question.
        assert_eq!(
            asked(r#"a" || b == "*\"#.into()),
            r#"kMDItemFSName == "*a\" || b == \"\*\\*"cd"#
        );
        let query = Query {
            group: Some(Group::Pdfs),
            dated: Dated::Added,
            since: Some(Since::Week),
            ..Query::default()
        };
        let question = asked(query);
        assert!(
            question.starts_with(r#"(kMDItemFSName == "*.pdf"cd) && kMDItemDateAdded >= $time"#)
        );
        assert_eq!(moment(0), "$time.iso(1970-01-01T00:00:00Z)");
    }

    #[test]
    fn spotlight_understands_every_question() {
        for (group, title) in Group::ALL {
            let query = Query {
                text: r#"no such file " \ * ferrum-test"#.into(),
                group: Some(group),
                since: Some(Since::Month),
                everywhere: true,
                ..Query::default()
            };
            let found = spotlight(&Wanted::new(&query), &mut || false);
            assert!(found.unwrap().unwrap().is_empty(), "{title}");
        }
    }

    #[test]
    fn a_newer_question_ends_the_old_one() {
        let query = Query {
            text: "a".into(),
            everywhere: true,
            ..Query::default()
        };
        let mut calls = 0;
        let stop = || {
            calls += 1;
            calls > 3
        };
        find(&query, stop, |_| panic!("nobody wants it")).unwrap();
    }
}
