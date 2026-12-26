//! The question before items go to the Trash. Return, Escape and Space
//! cancel. Confirming from the keyboard takes two keys: Tab, then Space.
use super::bar;
use block2::RcBlock;
use objc2::{rc::Retained, MainThreadMarker};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAlertStyle, NSApplication, NSButton, NSEvent,
    NSEventMask, NSEventModifierFlags, NSModalResponse, NSWindow,
};
use objc2_foundation::NSString;
use std::{io, ptr::NonNull};

const TRASH: &str = "Move to Trash";
/// Says what Space does, because the focus ring is easy to miss.
const TRASH_FOCUSED: &str = "Move to Trash (Space)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reply {
    Cancel,
    /// Move the focus to the other button.
    Switch,
    /// Press the button that has the focus.
    Press,
    Ignore,
    /// Leave the key to macOS.
    Pass,
}

/// AppKit gives Cancel either Return or Escape, and Tab reaches buttons only
/// with keyboard navigation turned on. Decide here, so that every Mac behaves
/// the same and a held key never answers.
fn reply(key_code: u16, command: bool, held: bool) -> Reply {
    const RETURN: u16 = 36;
    const TAB: u16 = 48;
    const SPACE: u16 = 49;
    const ESCAPE: u16 = 53;
    const PERIOD: u16 = 47;
    const ENTER: u16 = 76;
    const LEFT: u16 = 123;
    const RIGHT: u16 = 124;
    const DOWN: u16 = 125;
    const UP: u16 = 126;
    match (key_code, command) {
        _ if held => Reply::Ignore,
        (RETURN | ENTER | ESCAPE, _) | (PERIOD, true) => Reply::Cancel,
        (TAB | LEFT | RIGHT | DOWN | UP, false) => Reply::Switch,
        (SPACE, false) => Reply::Press,
        _ => Reply::Pass,
    }
}

/// Only the second button confirms. Any other way of closing the sheet, such as
/// macOS ending it, counts as Cancel.
fn confirmed(response: NSModalResponse) -> bool {
    response == NSAlertSecondButtonReturn
}

fn focused(window: &NSWindow, button: &NSButton) -> bool {
    window
        .firstResponder()
        .is_some_and(|view| std::ptr::eq(Retained::as_ptr(&view).cast(), button))
}

fn press(button: &NSButton) {
    // SAFETY: A click may have no sender.
    unsafe { button.performClick(None) }
}

/// The question and the names below it.
fn words(names: &[String]) -> (String, String) {
    /// More than this make the sheet too tall.
    const MOST: usize = 10;
    let title = match names.len() {
        1 => "Move this item to Trash?".into(),
        count => format!("Move {} to Trash?", bar::items(count)),
    };
    let mut lines = names[..names.len().min(MOST)].join("\n");
    if let Some(more) = names.len().checked_sub(MOST).filter(|more| *more > 0) {
        lines += &format!("\nand {} more", bar::grouped(more));
    }
    (title, lines)
}

/// Show the question on Ferrum's window. The answer arrives once it closes.
/// Call this outside a GPUI update, because the sheet sends window events.
pub(super) fn ask(names: &[String]) -> io::Result<async_channel::Receiver<bool>> {
    let mtm = MainThreadMarker::new().expect("AppKit dialog on the main thread");
    let parent = NSApplication::sharedApplication(mtm)
        .mainWindow()
        .ok_or_else(|| io::Error::other("Bring the Ferrum window to the front and try again."))?;
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    let (title, lines) = words(names);
    alert.setMessageText(&NSString::from_str(&title));
    alert.setInformativeText(&NSString::from_str(&lines));
    let cancel = alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    cancel.setKeyEquivalent(&NSString::from_str("\r"));
    let trash = alert.addButtonWithTitle(&NSString::from_str(TRASH));
    trash.setKeyEquivalent(&NSString::new());
    trash.setHasDestructiveAction(true);
    let sheet = alert.window();
    sheet.setInitialFirstResponder(Some(&cancel));

    let keys = RcBlock::new({
        let (sheet, cancel) = (sheet.clone(), cancel.clone());
        move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit passes a valid event for the duration of the call.
            let key = unsafe { event.as_ref() };
            if key.windowNumber() != sheet.windowNumber() {
                return event.as_ptr();
            }
            let command = key.modifierFlags().contains(NSEventModifierFlags::Command);
            let on_trash = focused(&sheet, &trash);
            match reply(key.keyCode(), command, key.isARepeat()) {
                Reply::Pass => return event.as_ptr(),
                Reply::Ignore => {}
                Reply::Switch => {
                    let (next, title) = if on_trash {
                        (&cancel, TRASH)
                    } else {
                        (&trash, TRASH_FOCUSED)
                    };
                    sheet.makeFirstResponder(Some(next));
                    trash.setTitle(&NSString::from_str(title));
                }
                Reply::Press if on_trash => press(&trash),
                Reply::Press | Reply::Cancel => press(&cancel),
            }
            std::ptr::null_mut()
        }
    });
    // SAFETY: The block returns the event it was given, or null to consume it.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &keys)
    };
    let (send, answer) = async_channel::bounded(1);
    let done = RcBlock::new(move |response: NSModalResponse| {
        if let Some(monitor) = &monitor {
            // SAFETY: This is the monitor added above, and the sheet closes once.
            unsafe { NSEvent::removeMonitor(monitor) };
        }
        let _ = send.try_send(confirmed(response));
    });
    alert.beginSheetModalForWindow_completionHandler(&parent, Some(&done));
    sheet.makeFirstResponder(Some(&cancel));
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_app_kit::{NSAlertFirstButtonReturn, NSModalResponseCancel, NSModalResponseOK};

    #[test]
    fn one_key_never_moves_an_item_to_the_trash() {
        for key_code in 0..=127 {
            for command in [false, true] {
                assert_eq!(reply(key_code, command, true), Reply::Ignore);
            }
        }
        for (key_code, command, expected) in [
            (36, false, Reply::Cancel),
            (36, true, Reply::Cancel),
            (76, false, Reply::Cancel),
            (53, false, Reply::Cancel),
            (47, true, Reply::Cancel),
            (48, false, Reply::Switch),
            (125, false, Reply::Switch),
            (49, false, Reply::Press),
            // ⌘⌫ again, and ⌘Q.
            (51, true, Reply::Pass),
            (12, true, Reply::Pass),
        ] {
            assert_eq!(reply(key_code, command, false), expected, "{key_code}");
        }
    }

    #[test]
    fn the_question_names_the_items() {
        let names = |count: usize| -> Vec<_> { (1..=count).map(|i| format!("{i}.txt")).collect() };
        let (title, lines) = words(&names(1));
        assert_eq!(
            (title.as_str(), lines.as_str()),
            ("Move this item to Trash?", "1.txt")
        );
        let (title, lines) = words(&names(10));
        assert_eq!(title, "Move 10 items to Trash?");
        assert!(lines.starts_with("1.txt\n2.txt\n") && lines.ends_with("\n10.txt"));
        assert!(words(&names(1_012)).1.ends_with("\n10.txt\nand 1,002 more"));
    }

    #[test]
    fn only_the_trash_button_confirms() {
        assert!(confirmed(NSAlertSecondButtonReturn));
        for other in [
            NSAlertFirstButtonReturn,
            NSModalResponseOK,
            NSModalResponseCancel,
            -1000,
            -1001,
        ] {
            assert!(!confirmed(other), "{other}");
        }
    }
}
