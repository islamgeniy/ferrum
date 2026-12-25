//! Context for failures that need different recovery steps on a Mac.
use std::io;

pub(super) fn describe(action: &str, error: &io::Error) -> String {
    // Error numbers help nobody who reads the bar.
    let text = error.to_string();
    let error_text = text.split(" (os error").next().unwrap_or(&text);
    let detail = match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
            "There is not enough space. Free some space, or choose another place."
        }
        io::ErrorKind::PermissionDenied => {
            "Access denied. Check the item’s permissions or macOS Privacy & Security, then retry."
        }
        io::ErrorKind::ReadOnlyFilesystem => {
            "This volume is read-only. Choose a writable location."
        }
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory | io::ErrorKind::NotConnected => {
            return format!(
                "{action} · {error_text}. Check the path or reconnect the volume and retry."
            );
        }
        _ if matches!(
            error.raw_os_error(),
            Some(libc::ENODEV | libc::ENXIO | libc::ESTALE | libc::EIO)
        ) =>
        {
            return format!("{action} · {error_text}. Check the volume connection and retry.");
        }
        _ => return format!("{action} · {error_text}"),
    };
    format!("{action} · {detail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum::{operations::Operation, BackgroundBrowser};
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, sync::mpsc, time::Duration};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ =
                fs::set_permissions(self.0.join("restricted"), fs::Permissions::from_mode(0o700));
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn fixture(label: &str) -> io::Result<Fixture> {
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-access-{label}-{}", std::process::id()));
        fs::create_dir(&path)?;
        let root = Fixture(path);
        fs::create_dir(root.0.join("restricted"))?;
        Ok(root)
    }

    #[test]
    fn denied_folder_keeps_listing_and_allows_retry() -> io::Result<()> {
        let root = fixture("read")?;
        let restricted = root.0.join("restricted");
        fs::write(restricted.join("visible"), "text")?;
        let (tx, rx) = mpsc::channel();
        let mut browser = BackgroundBrowser::open_with_notify(root.0.clone(), move || {
            let _ = tx.send(());
        })?;
        let wait = |browser: &mut BackgroundBrowser| {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            browser.poll().unwrap()
        };
        wait(&mut browser)?;
        fs::set_permissions(&restricted, fs::Permissions::from_mode(0o000))?;
        browser.request("1")?;
        let denied = wait(&mut browser).unwrap_err();
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
        assert!(describe("Open", &denied).contains("Access denied"));
        assert!(!browser.stale());
        assert_eq!(browser.current().unwrap().path(), root.0);
        assert_eq!(browser.current().unwrap().entries()[0].name, "restricted");
        fs::set_permissions(&restricted, fs::Permissions::from_mode(0o700))?;
        browser.request("1")?;
        wait(&mut browser)?;
        assert_eq!(browser.current().unwrap().entries()[0].name, "visible");
        Ok(())
    }

    #[test]
    fn denied_foundation_copy_preserves_source_and_can_be_retried() -> io::Result<()> {
        let root = fixture("write")?;
        let folder = root.0.join("restricted");
        let from = root.0.join("original");
        let to = folder.join("original");
        fs::write(&from, "keep")?;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500))?;
        let copy = || Operation::Copy(from.clone(), to.clone()).run();
        let error = copy().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        assert!(!to.exists());
        assert_eq!(fs::read_to_string(&from)?, "keep");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
        copy()?;
        assert_eq!(fs::read_to_string(&to)?, "keep");
        Ok(())
    }

    #[test]
    fn device_errors_offer_reconnection_without_claiming_data_loss() {
        for code in [
            libc::ENODEV,
            libc::ENXIO,
            libc::ESTALE,
            libc::EIO,
            libc::ENOTCONN,
            libc::ENOENT,
        ] {
            let error = io::Error::from_raw_os_error(code);
            assert!(describe("Reload", &error).contains("volume"), "{error}");
        }
    }

    #[test]
    fn read_only_guidance_is_distinct_from_access_denied() {
        let error = io::Error::from_raw_os_error(libc::EROFS);
        assert!(describe("Copy", &error).contains("read-only"));
    }

    #[test]
    fn messages_say_what_to_do_without_error_numbers() {
        for code in [
            libc::ENOSPC,
            libc::EDQUOT,
            libc::ENOENT,
            libc::EIO,
            libc::EACCES,
            libc::EBUSY,
        ] {
            let text = describe("Copy", &io::Error::from_raw_os_error(code));
            assert!(text.starts_with("Copy · "), "{text}");
            assert!(!text.contains("os error"), "{text}");
        }
        let full = describe("Copy", &io::Error::from_raw_os_error(libc::ENOSPC));
        assert!(full.contains("not enough space"), "{full}");
    }
}
