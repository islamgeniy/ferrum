//! The macOS menu bar. Items replay their shortcut through the window's own key
//! handlers, so menus and keys share the same checks.
use super::workspace::Workspace;
use gpui::{actions, Action, App, KeyBinding, KeyDownEvent, Keystroke, Menu, MenuItem, OsAction};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEventType};
use objc2_foundation::NSString;

/// A tab or window command. Available in every view.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = ferrum, no_json)]
pub(super) struct WindowKey(&'static str);

/// A folder command. The listing handles it, so it is dimmed in search,
/// previews and the command palette, and while a file operation runs.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = ferrum, no_json)]
pub(super) struct FolderKey(&'static str);

actions!(
    ferrum,
    [About, Hide, HideOthers, ShowAll, Quit, Minimize, Zoom, Cut, Copy, Paste, SelectAll]
);

// No view uses this context. Bindings in it only supply the shortcut shown in a
// menu. The key itself still reaches the key handlers first.
const MENU_ONLY: Option<&str> = Some("MenuOnly");

const RENAME: &str = "Rename…";
const TRASH: &str = "Move to Trash";

const WINDOW: [(&str, &str); 3] = [
    ("New Tab", "cmd-t"),
    ("Close Tab", "cmd-w"),
    ("Toggle Split View", "cmd-\\"),
];

const CREATE: [(&str, &str); 2] = [("New File", "cmd-n"), ("New Folder", "cmd-shift-n")];

const OPEN: [(&str, &str); 3] = [
    ("Open", "cmd-o"),
    ("Show Package Contents", "cmd-shift-o"),
    ("Quick Look", "cmd-y"),
];

const CHANGE: [(&str, &str); 4] = [
    (RENAME, "cmd-enter"),
    ("Copy to…", "cmd-d"),
    ("Move to…", "cmd-shift-m"),
    (TRASH, "cmd-backspace"),
];

const VIEW: [(&str, &str); 4] = [
    ("Toggle Hidden Files", "cmd-."),
    ("Toggle Git Status", "cmd-g"),
    ("Reload Folder", "cmd-r"),
    ("Commands…", "cmd-k"),
];

const GO: [(&str, &str); 5] = [
    ("Back", "cmd-["),
    ("Forward", "cmd-]"),
    ("Enclosing Folder", "cmd-up"),
    ("Nearest Available Parent", "cmd-shift-up"),
    ("Search This Folder", "cmd-f"),
];

fn folder_items() -> impl Iterator<Item = (&'static str, &'static str)> {
    [&CREATE[..], &OPEN, &CHANGE, &VIEW, &GO]
        .into_iter()
        .flatten()
        .copied()
}

fn event(keys: &str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(keys).expect("menu shortcuts are valid"),
        is_held: false,
    }
}

impl WindowKey {
    pub(super) fn event(&self) -> KeyDownEvent {
        event(self.0)
    }
}

impl FolderKey {
    pub(super) fn event(&self) -> KeyDownEvent {
        event(self.0)
    }
}

/// Whether a menu item has this shortcut. macOS offers a key the window did not
/// handle to the menu bar, which would then run the same command again.
pub(super) fn owns(key: &Keystroke) -> bool {
    key.modifiers.platform
        && WINDOW
            .into_iter()
            .chain(folder_items())
            .map(|(_, keys)| event(keys).keystroke)
            .any(|own| own.key == key.key && own.modifiers == key.modifiers)
}

/// GPUI has no menu symbol for Return and shows Backspace as Forward Delete.
/// Give AppKit the right characters directly.
fn correct_shortcuts(mtm: MainThreadMarker) {
    let file = || {
        NSApplication::sharedApplication(mtm)
            .mainMenu()?
            .itemWithTitle(&NSString::from_str("File"))?
            .submenu()
    };
    let Some(file) = file() else {
        return;
    };
    for (name, key) in [(RENAME, "\r"), (TRASH, "\u{8}")] {
        if let Some(item) = file.itemWithTitle(&NSString::from_str(name)) {
            item.setKeyEquivalent(&NSString::from_str(key));
        }
    }
}

/// Whether the current key press is an automatic repeat. GPUI loses this for ⌘
/// keys, which macOS first offers to the text input system.
pub(super) fn repeating() -> bool {
    MainThreadMarker::new()
        .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent())
        .is_some_and(|event| event.r#type() == NSEventType::KeyDown && event.isARepeat())
}

pub(super) fn install(cx: &mut App) {
    cx.on_action(|_: &About, _| {
        if let Some(mtm) = MainThreadMarker::new() {
            NSApplication::sharedApplication(mtm).orderFrontStandardAboutPanel(None);
        }
    });
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    // Global, so Quit also works while the window is minimized.
    cx.on_action(|_: &Quit, cx| {
        cx.defer(|cx| {
            for window in cx.windows() {
                if let Some(window) = window.downcast::<Workspace>() {
                    let _ = window.update(cx, |view, window, cx| view.quit(window, cx));
                }
            }
        })
    });

    cx.bind_keys(
        WINDOW
            .map(|(_, keys)| KeyBinding::new(keys, WindowKey(keys), MENU_ONLY))
            .into_iter()
            .chain(
                folder_items()
                    .filter(|(name, _)| *name != RENAME)
                    .map(|(_, keys)| KeyBinding::new(keys, FolderKey(keys), MENU_ONLY)),
            ),
    );
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-q", Quit, MENU_ONLY),
        // The search field handles its own editing keys. These serve dialogs.
        KeyBinding::new("cmd-x", Cut, MENU_ONLY),
        KeyBinding::new("cmd-c", Copy, MENU_ONLY),
        KeyBinding::new("cmd-v", Paste, MENU_ONLY),
        KeyBinding::new("cmd-a", SelectAll, MENU_ONLY),
    ]);

    let window = |i: usize| MenuItem::action(WINDOW[i].0, WindowKey(WINDOW[i].1));
    let folder = |items: &[(&'static str, &'static str)]| -> Vec<MenuItem> {
        items
            .iter()
            .map(|&(name, keys)| MenuItem::action(name, FolderKey(keys)))
            .collect()
    };
    let menu = |name: &'static str, groups: Vec<Vec<MenuItem>>| {
        let mut items = Vec::new();
        for group in groups {
            if !items.is_empty() {
                items.push(MenuItem::separator());
            }
            items.extend(group);
        }
        Menu {
            name: name.into(),
            items,
        }
    };
    cx.set_menus(vec![
        menu(
            "Ferrum",
            vec![
                vec![MenuItem::action("About Ferrum", About)],
                vec![
                    MenuItem::action("Hide Ferrum", Hide),
                    MenuItem::action("Hide Others", HideOthers),
                    MenuItem::action("Show All", ShowAll),
                ],
                vec![MenuItem::action("Quit Ferrum", Quit)],
            ],
        ),
        menu(
            "File",
            vec![
                vec![window(0)],
                folder(&CREATE),
                folder(&OPEN),
                folder(&CHANGE),
                vec![window(1)],
            ],
        ),
        menu(
            "Edit",
            vec![vec![
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            ]],
        ),
        menu("View", vec![vec![window(2)], folder(&VIEW)]),
        menu("Go", vec![folder(&GO)]),
        menu(
            "Window",
            vec![vec![
                MenuItem::action("Minimize", Minimize),
                MenuItem::action("Zoom", Zoom),
            ]],
        ),
    ]);
    if let Some(mtm) = MainThreadMarker::new() {
        correct_shortcuts(mtm);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_shortcuts_are_unique_and_leave_system_keys_alone() {
        let keys: Vec<_> = WINDOW
            .into_iter()
            .chain(folder_items())
            .map(|(_, keys)| event(keys).keystroke)
            .collect();
        for (i, key) in keys.iter().enumerate() {
            assert!(owns(key), "{key:?}");
            assert!(!keys[..i].contains(key), "{key:?}");
        }
        for other in ["cmd-h", "cmd-m", "cmd-v", "cmd-a", "cmd-`", "o", "enter"] {
            assert!(!owns(&event(other).keystroke), "{other}");
        }
    }
}
