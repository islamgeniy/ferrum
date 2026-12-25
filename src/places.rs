//! Finds folders for Go to Folder: by a path, or by words from folders that were
//! opened before.
use super::{state::Known, *};
use ferrum::matching::loose;
use std::{ffi::OsString, fs};

/// More than fit on any screen.
const MOST: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) path: PathBuf,
    /// Something to show in its folder, not a folder to open.
    pub(super) item: bool,
    /// The heading above it.
    pub(super) section: String,
    /// The path that was typed does not exist. This is the nearest folder.
    pub(super) nearest: bool,
    /// When it was opened last.
    pub(super) opened: Option<i64>,
    /// Its volume is not mounted.
    pub(super) offline: bool,
}

impl Place {
    pub(super) fn folder(path: PathBuf, section: impl Into<String>) -> Self {
        Self {
            path,
            item: false,
            section: section.into(),
            nearest: false,
            opened: None,
            offline: false,
        }
    }
}

/// A path as people write it, with `~` for the home folder.
pub(super) fn short(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", display(rest.as_os_str())),
        None => display(path.as_os_str()),
    }
}

/// A path that somebody typed or pasted.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Typed {
    /// What it may mean, best first. A copied path can have backslashes that the
    /// shell needs, or that belong to the name.
    paths: Vec<PathBuf>,
    /// It ends with a slash, so it names a folder and not the start of a name.
    whole: bool,
}

fn from_url(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = tail.get(..2).filter(|_| *first == b'%');
        let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
        if let Some(byte) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            bytes.push(byte);
            rest = &tail[2..];
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn without_backslashes(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' {
            chars.next().unwrap_or(c)
        } else {
            c
        });
    }
    out
}

/// None if the text is not a path but part of a name.
pub(super) fn typed(text: &str, home: Option<&Path>) -> Option<Typed> {
    let mut text = text.trim().to_owned();
    for quote in ['"', '\''] {
        let inner = text.strip_prefix(quote).and_then(|t| t.strip_suffix(quote));
        if let Some(inner) = inner {
            text = inner.to_owned();
        }
    }
    if let Some(url) = text.strip_prefix("file://") {
        text = from_url(url.strip_prefix("localhost").unwrap_or(url));
    }
    let path = |text: &str| -> Option<PathBuf> {
        if text == "~" {
            return home.map(Path::to_owned);
        }
        if let Some(rest) = text.strip_prefix("~/") {
            return Some(home?.join(rest.trim_start_matches('/')));
        }
        text.starts_with('/').then(|| text.into())
    };
    let mut paths = vec![path(&text)?];
    if text.contains('\\') {
        paths.extend(path(&without_backslashes(&text)));
    }
    Some(Typed {
        paths,
        whole: text.ends_with('/') || text == "~",
    })
}

/// The path as the volume writes it, without links and with the right case.
fn real(path: &Path) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let path = path.canonicalize()?;
    if path.is_dir() {
        let folder = fs::File::open(&path)?;
        let name = rustix::fs::getpath(&folder)?;
        return Ok(OsString::from_vec(name.into_bytes()).into());
    }
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    Ok(real(parent)?.join(name))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Found {
    pub(super) places: Vec<Place>,
    /// Why there may be fewer than expected.
    pub(super) problem: Option<String>,
}

/// The place at a path, then what its folder has under that name. This reads
/// folders, so it runs on a worker.
pub(super) fn look_up(typed: &Typed, folders_only: bool, home: Option<&Path>) -> Found {
    let exists = |path: &&PathBuf| path.symlink_metadata().is_ok();
    let Some(path) = typed.paths.iter().find(exists).or(typed.paths.last()) else {
        return Found::default();
    };
    let mut found = Found::default();
    let is_item = |path: &Path| !path.is_dir() || ferrum::packages::is_package(path);
    let exact = path
        .exists()
        .then(|| real(path).unwrap_or_else(|_| path.clone()));
    if let Some(exact) = &exact {
        let item = is_item(exact);
        if !(item && folders_only) {
            found.places.push(Place {
                item,
                ..Place::folder(exact.clone(), "Exact path")
            });
        }
    }
    let (base, start) = if typed.whole {
        (path.as_path(), String::new())
    } else {
        let name = path.file_name().map(|name| name.to_string_lossy());
        let base = path.parent().unwrap_or(path);
        (base, name.unwrap_or_default().into_owned())
    };
    let base = real(base).unwrap_or_else(|_| base.to_owned());
    match inside(&base, &start, folders_only) {
        Ok(names) => {
            let section = format!("In {}", short(&base, home));
            let places = names.into_iter().map(|(name, item)| Place {
                item,
                ..Place::folder(base.join(name), section.clone())
            });
            let new = places.filter(|place| Some(&place.path) != exact.as_ref());
            found.places.extend(new);
        }
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            found.problem = Some(format!("No access to {}.", short(&base, home)));
        }
        Err(_) => {}
    }
    if found.places.is_empty() && found.problem.is_none() {
        let nearest = path.ancestors().skip(1).find(|folder| folder.is_dir());
        found.places.extend(nearest.map(|folder| Place {
            nearest: true,
            ..Place::folder(
                real(folder).unwrap_or_else(|_| folder.to_owned()),
                "Not found. The nearest folder that exists",
            )
        }));
    }
    found
}

/// Names in a folder that start with some text. Folders come first.
fn inside(folder: &Path, start: &str, folders_only: bool) -> io::Result<Vec<(OsString, bool)>> {
    let text = loose(start);
    let mut names = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let shown = start.starts_with('.') || !name.as_encoded_bytes().starts_with(b".");
        if !shown || !loose(&name.to_string_lossy()).starts_with(&text) {
            continue;
        }
        let is_folder =
            entry.file_type()?.is_dir() && !ferrum::packages::is_package(&folder.join(&name));
        if is_folder || !folders_only {
            names.push((name, !is_folder));
        }
    }
    let order = order::places(
        &names
            .iter()
            .map(|(name, _)| name.as_os_str())
            .collect::<Vec<_>>(),
    );
    let mut rows: Vec<_> = names.into_iter().zip(order).collect();
    rows.sort_by_key(|((_, item), place)| (*item, *place));
    rows.truncate(MOST);
    Ok(rows.into_iter().map(|(name, _)| name).collect())
}

/// Folders that were opened or pinned, by words of their paths. The last word
/// has to be in the name. Those that people open most and latest come first.
pub(super) fn known(
    text: &str,
    folders: &[Known],
    pins: &[PathBuf],
    here: &Path,
    home: Option<&Path>,
) -> Vec<Place> {
    let text = loose(text);
    let words: Vec<_> = text.split_whitespace().collect();
    let last = words.last().copied().unwrap_or_default();
    let mut dates: Vec<_> = folders.iter().map(|known| known.opened).collect();
    dates.sort_unstable();
    let new = pins
        .iter()
        .filter(|pin| !folders.iter().any(|known| known.path == **pin));
    let new = new.map(|pin| (pin, 0, None));
    let all = folders
        .iter()
        .map(|known| (&known.path, known.visits, Some(known.opened)));
    let mut found = Vec::new();
    for (path, visits, opened) in all.chain(new) {
        let name = loose(&commands::folder_name(path));
        let full = loose(&short(path, home));
        if path == here || !words.iter().all(|word| full.contains(word)) || !name.contains(last) {
            continue;
        }
        let newer = opened.map_or(0, |opened| dates.partition_point(|date| *date < opened) + 1);
        let score = f64::from(visits) * 3. + 8. * newer as f64 / dates.len().max(1) as f64;
        let place = Place {
            opened,
            ..Place::folder(path.clone(), "Folders you have opened")
        };
        found.push((!name.starts_with(last), score, place));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
    found.truncate(MOST);
    found.into_iter().map(|(.., place)| place).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    static HOME_PATH: std::sync::LazyLock<PathBuf> =
        std::sync::LazyLock::new(|| "/Users/me".into());

    fn home() -> Option<&'static Path> {
        Some(&HOME_PATH)
    }

    fn paths(text: &str) -> Option<(Vec<String>, bool)> {
        typed(text, home()).map(|typed| {
            let paths = typed.paths.iter().map(|path| path.to_str().unwrap().into());
            (paths.collect(), typed.whole)
        })
    }

    #[test]
    fn pasted_paths_are_understood() {
        let one = |text: &str, path: &str, whole| {
            assert_eq!(paths(text), Some((vec![path.into()], whole)), "{text}");
        };
        one("/tmp", "/tmp", false);
        one("  /tmp/a b/  ", "/tmp/a b/", true);
        one("~", "/Users/me", true);
        one("~/Work", "/Users/me/Work", false);
        one("\"/tmp/a b\"", "/tmp/a b", false);
        one("'~/a b'", "/Users/me/a b", false);
        one("file:///tmp/a%20b/%D0%AF", "/tmp/a b/Я", false);
        one("file://localhost/tmp/100%", "/tmp/100%", false);
        // The backslash may be part of the name.
        let both = vec!["/tmp/a\\ b".to_owned(), "/tmp/a b".to_owned()];
        assert_eq!(paths("/tmp/a\\ b"), Some((both, false)));
        for words in ["work", "a/b", "~work", "", "\"work\""] {
            assert_eq!(paths(words), None, "{words}");
        }
        assert_eq!(typed("~/x", None), None);
    }

    #[test]
    fn a_path_finds_itself_and_what_starts_like_it() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-places-{}", std::process::id()));
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        for folder in ["Work", "Workshop", "a b", "Tool.app", ".hidden"] {
            fs::create_dir(root.join(folder))?;
        }
        fs::write(root.join("Work notes.txt"), "")?;
        symlink("Workshop", root.join("shortcut"))?;
        let find = |text: &str, folders_only| {
            let typed = typed(&format!("{}/{text}", root.display()), None).unwrap();
            let found = look_up(&typed, folders_only, None);
            assert_eq!(found.problem, None);
            let places = found.places.into_iter();
            let name = |path: &Path| commands::folder_name(path);
            places
                .map(|p| (name(&p.path), p.item, p.nearest))
                .collect::<Vec<_>>()
        };
        let folder = |name: &str| (name.to_owned(), false, false);
        let item = |name: &str| (name.to_owned(), true, false);
        // The case is that of the folder, not of what was typed.
        assert_eq!(
            find("work", false),
            [folder("Work"), folder("Workshop"), item("Work notes.txt")]
        );
        assert_eq!(find("work", true), [folder("Work"), folder("Workshop")]);
        assert_eq!(find("a\\ b", false), [folder("a b")]);
        assert_eq!(find("Tool.app", false), [item("Tool.app")]);
        assert_eq!(find("shortcut", false)[0], folder("Workshop"));
        assert_eq!(find(".hid", false), [folder(".hidden")]);
        assert!(!find("", false).contains(&folder(".hidden")));
        // A slash at the end means the folder itself. Then comes what it has.
        let inside = find("Work/", false);
        assert_eq!(inside, [folder("Work")]);
        let missing = find("Work/gone/file", false);
        assert_eq!(missing, [("Work".to_owned(), false, true)]);
        fs::remove_dir_all(root)
    }

    #[test]
    fn words_find_folders_people_use() {
        let known_folder = |path: &str, visits, opened| {
            let text = format!(r#"{{"path": "{path}", "visits": {visits}, "opened": {opened}}}"#);
            serde_json::from_str::<Known>(&text).unwrap()
        };
        let folders = [
            known_folder("/Users/me/Work/api", 1, 10),
            known_folder("/Users/me/Old/api", 9, 20),
            known_folder("/Users/me/Work/my-api", 50, 30),
            known_folder("/Users/me/Work/api/src", 2, 40),
            known_folder("/Users/me/Work", 5, 50),
        ];
        let pins = [PathBuf::from("/Users/me/Apiary")];
        let find = |text: &str, here: &str| {
            let places = known(text, &folders, &pins, Path::new(here), home()).into_iter();
            places.map(|p| short(&p.path, home())).collect::<Vec<_>>()
        };
        // Names that start with it win. The folder on screen is left out.
        assert_eq!(
            find("API", "/"),
            ["~/Old/api", "~/Work/api", "~/Apiary", "~/Work/my-api"]
        );
        assert_eq!(find("api", "/Users/me/Old/api").len(), 3);
        assert_eq!(find("work api", "/"), ["~/Work/api", "~/Work/my-api"]);
        assert_eq!(find("api src", "/"), ["~/Work/api/src"]);
        assert!(find("nowhere", "/").is_empty());
        assert_eq!(find("", "/").len(), 6);
    }
}
