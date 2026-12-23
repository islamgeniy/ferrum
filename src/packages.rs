//! Ask Foundation for Finder's package classification off the UI thread.
use std::path::Path;

#[cfg(target_os = "macos")]
pub fn is_package(path: &Path) -> bool {
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSNumber, NSURLIsPackageKey, NSURL};
    autoreleasepool(|_| {
        let Some(url) = NSURL::from_file_path(path) else {
            return false;
        };
        let mut value = None;
        // SAFETY: Foundation writes a retained Objective-C object for the
        // system boolean resource key. Check the actual class before use.
        let result = unsafe { url.getResourceValue_forKey_error(&mut value, NSURLIsPackageKey) };
        result.is_ok()
            && value
                .as_deref()
                .and_then(|v| v.downcast_ref::<NSNumber>())
                .is_some_and(|n| n.boolValue())
    })
}

#[cfg(not(target_os = "macos"))]
pub fn is_package(_: &Path) -> bool {
    false
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::{fs, io, os::unix::fs::symlink};
    #[test]
    fn classifies_app_bundles_but_not_similarly_named_files_or_links() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-package-{}", std::process::id()));
        fs::create_dir_all(root.join("Demo.app/Contents/MacOS"))?;
        fs::create_dir(root.join("plain.folder"))?;
        fs::write(root.join("file.app"), "")?;
        symlink("Demo.app", root.join("shortcut.app"))?;
        let browser = crate::Browser::open(root.clone())?;
        let packages = browser
            .entries()
            .iter()
            .filter(|e| e.package)
            .collect::<Vec<_>>();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].name, "Demo.app");
        assert!(is_package(&root.join("Demo.app")));
        fs::remove_dir_all(root)
    }
}
