//! Files on the clipboard. Finder and other apps read and write them the same way.
use super::{
    drag_drop::{Destination, Incoming},
    *,
};
use objc2::{rc::Retained, runtime::ProtocolObject, ClassType};
use objc2_app_kit::{NSPasteboard, NSPasteboardURLReadingFileURLsOnlyKey, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSURL};

/// The clipboard. Tests have their own, and leave the one people use alone.
fn board() -> Retained<NSPasteboard> {
    #[cfg(not(test))]
    return NSPasteboard::generalPasteboard();
    #[cfg(test)]
    NSPasteboard::pasteboardWithName(&objc2_foundation::NSString::from_str(&format!(
        "ferrum-test-{}",
        std::process::id()
    )))
}

/// Replace what is on the clipboard with these files. False if macOS refused.
fn write(board: &NSPasteboard, paths: impl Iterator<Item = PathBuf>) -> bool {
    let urls: Option<Vec<_>> = paths
        .map(|path| NSURL::from_file_path(path).map(ProtocolObject::from_retained))
        .collect();
    let Some(urls) = urls.filter(|urls| !urls.is_empty()) else {
        return false;
    };
    let urls: Retained<NSArray<ProtocolObject<dyn NSPasteboardWriting>>> =
        NSArray::from_retained_slice(&urls);
    board.clearContents();
    board.writeObjects(&urls)
}

/// The files on the clipboard. Empty if it has something else.
fn read(board: &NSPasteboard) -> Vec<PathBuf> {
    let classes = NSArray::from_slice(&[NSURL::class()]);
    let yes = NSNumber::new_bool(true);
    // SAFETY: This is an immutable AppKit constant.
    let only_files = unsafe { NSPasteboardURLReadingFileURLsOnlyKey };
    let options = NSDictionary::from_slices(&[only_files], &[yes.as_ref()]);
    // SAFETY: NSURL can be read from a pasteboard, and this option takes a number.
    let found = unsafe { board.readObjectsForClasses_options(&classes, Some(&options)) };
    let found = found.iter().flat_map(|found| found.iter());
    let urls = found.filter_map(|item| item.downcast::<NSURL>().ok());
    // Finder may give a reference that stays valid when the file moves. The path
    // for the file system would have its accents taken apart, and so would the
    // name of the copy.
    let paths = urls.filter_map(|url| url.filePathURL()?.path());
    paths.map(|path| path.to_string().into()).collect()
}

impl Explorer {
    /// Put the selected items on the clipboard. Nothing is copied until somebody
    /// pastes them.
    pub(super) fn copy_files(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.selected_entry().is_none() {
            return;
        }
        let paths = self.sources().into_iter().map(|source| source.path);
        let name = match self.several.count() {
            0 => self.selected_entry().map(|entry| display(&entry.name)),
            count => Some(bar::items(count)),
        };
        self.error = None;
        if write(&board(), paths) {
            let name = name.unwrap_or_default();
            self.notice = Some(format!("Ready to paste {name}").into());
        } else {
            self.error = Some("macOS did not take the files. Try again.".into());
        }
        cx.notify();
    }

    /// Paste files into this folder, after the second step of a copy. Text goes
    /// into the filter.
    pub(super) fn paste(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let paths = read(&board());
        if paths.is_empty() {
            if !self.paste_into_filter(cx) {
                let text = "There are no files to paste. Copy some with ⌘C first.";
                self.notice = Some(Notice::note(text));
                cx.notify();
            }
            return;
        }
        let Some(folder) = self
            .browser
            .current()
            .filter(|_| !self.mutations_disabled())
        else {
            // The bar already says that the folder is loading or unavailable.
            return;
        };
        let to = Destination {
            path: folder.path().to_owned(),
            id: folder.directory_id,
        };
        self.clear_letters(cx);
        self.receive("Paste", Incoming::External(paths), to, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_on_the_clipboard_keep_their_exact_paths() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        assert!(read(&board).is_empty());
        let paths = ["/tmp/-a & 'b'.txt", "/tmp/東京 é%20.md", "/tmp/folder"];
        let paths = paths.map(PathBuf::from);
        assert!(write(&board, paths.iter().cloned()));
        assert_eq!(read(&board), paths);
        // Nothing to write leaves what is there.
        assert!(!write(&board, std::iter::empty()));
        assert_eq!(read(&board), paths);
        // Text and links to websites are no files.
        board.clearContents();
        let text = objc2_foundation::NSString::from_str("/tmp/a.txt");
        let site = NSURL::URLWithString(&objc2_foundation::NSString::from_str("https://a.b/c"));
        let others = NSArray::from_retained_slice(&[
            ProtocolObject::from_retained(text),
            ProtocolObject::from_retained(site.unwrap()),
        ]);
        assert!(board.writeObjects(&others));
        assert!(read(&board).is_empty());
    }
}
