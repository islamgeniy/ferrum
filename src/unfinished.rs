//! Items that a copy or move is still writing. Listings and searches leave them
//! out, so nobody opens or changes half a file.
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::Mutex,
};

static HIDDEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Shows the item again when dropped.
#[derive(Debug)]
pub struct Unfinished(PathBuf);

/// Leave `target` out of every listing. Its folder must be a canonical path.
pub fn hide(target: &Path) -> Unfinished {
    let target = fold(target);
    let mut hidden = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
    hidden.push(target.clone());
    Unfinished(target)
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        let mut hidden = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = hidden.iter().position(|path| *path == self.0) {
            hidden.swap_remove(index);
        }
    }
}

/// The unfinished items in one folder at this moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names(Vec<PathBuf>);

impl Names {
    pub fn within(folder: &Path) -> Self {
        let hidden = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
        if hidden.is_empty() {
            return Self::default();
        }
        let folder = fold(folder);
        let names = hidden
            .iter()
            .filter(|path| path.parent() == Some(&folder))
            .filter_map(|path| path.file_name().map(PathBuf::from));
        Self(names.collect())
    }

    pub fn contain(&self, name: &OsStr) -> bool {
        !self.0.is_empty() && self.0.contains(&fold(Path::new(name)))
    }
}

/// Most Mac volumes ignore case and how accents are stored. Two paths that fold
/// to the same one may name the same item. On volumes that do tell them apart,
/// this is only too careful.
pub fn fold(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    #[cfg(target_os = "macos")]
    if !text.is_ascii() {
        use objc2::rc::autoreleasepool;
        use objc2_foundation::NSString;
        return autoreleasepool(|_| {
            let text = NSString::from_str(&text).precomposedStringWithCanonicalMapping();
            text.to_string().to_lowercase().into()
        });
    }
    text.to_lowercase().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Browser;
    use std::{fs, io};

    #[test]
    fn case_and_accents_do_not_make_another_item() {
        let same = |a: &str, b: &str| fold(Path::new(a)) == fold(Path::new(b));
        assert!(same("/Work/Report.TXT", "/work/report.txt"));
        assert!(same("/Отчёт", "/отче\u{308}т"));
        assert!(!same("/a", "/a b"));
    }

    #[test]
    fn a_listing_never_shows_an_unfinished_item() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-unfinished-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::write(root.join("ready"), "")?;
        fs::write(root.join("Half"), "part")?;
        let names = |browser: &Browser| -> Vec<_> {
            let entries = browser.entries().iter();
            entries.map(|e| e.name.clone()).collect()
        };
        let copy = hide(&root.join("half"));
        let twice = hide(&root.join("half"));
        let mut browser = Browser::open(root.clone())?;
        assert_eq!(names(&browser), ["ready"]);
        browser.navigate("r")?;
        assert_eq!(names(&browser), ["ready"]);
        // Only this folder is affected.
        assert_eq!(Names::within(root.parent().unwrap()), Names::default());

        drop(twice);
        browser.navigate("r")?;
        assert_eq!(names(&browser), ["ready"]);
        drop(copy);
        browser.navigate("r")?;
        assert_eq!(names(&browser), ["Half", "ready"]);
        fs::remove_dir_all(root)
    }
}
