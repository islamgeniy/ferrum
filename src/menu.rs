//! The macOS menu bar, built from the command table.
use super::{
    commands::{self, Id},
    workspace::Workspace,
};
use gpui::{actions, App, KeyBinding, KeyDownEvent, Keystroke, Menu, MenuItem, OsAction};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEventType};
use objc2_foundation::NSString;

actions!(
    ferrum,
    [About, Hide, HideOthers, ShowAll, Quit, Minimize, Zoom, Cut, Copy, Paste, SelectAll]
);

// No view uses this context. Bindings in it only supply the shortcut shown in a
// menu. The key itself still reaches the key handlers first.
const MENU_ONLY: &str = "MenuOnly";

type Groups = &'static [&'static [Id]];

const APP: Groups = &[&[Id::Settings]];
const FILE: Groups = &[
    &[Id::NewTab],
    &[Id::NewFile, Id::NewFolder],
    &[
        Id::Open,
        Id::OpenBeside,
        Id::Contents,
        Id::Preview,
        Id::QuickLook,
    ],
    &[
        Id::Rename,
        Id::CopyTo,
        Id::MoveTo,
        Id::CopyPath,
        Id::Pin,
        Id::Trash,
    ],
    &[Id::CloseTab],
];
const VIEW: Groups = &[
    &[Id::Split, Id::Follow, Id::Sidebar],
    &[Id::Filter, Id::Hidden, Id::Git, Id::Reload],
    &[
        Id::SortName,
        Id::SortKind,
        Id::SortModified,
        Id::SortCreated,
        Id::SortAdded,
        Id::SortSize,
    ],
    &[Id::Larger, Id::Smaller, Id::NormalSize],
    &[Id::Commands],
    &[Id::Forget],
];
const GO: Groups = &[
    &[Id::GoTo, Id::GoSidebar],
    &[Id::Back, Id::Forward, Id::Up, Id::Recover],
    &[Id::Search, Id::SearchMac, Id::ShowResult, Id::Terminal],
];
const WINDOW: Groups = &[&[Id::SwitchPane, Id::NextTab, Id::PreviousTab]];

/// Whether a menu item has this shortcut. macOS offers a key the window did not
/// handle to the menu bar, which would then run the same command again.
pub(super) fn owns(key: &Keystroke) -> bool {
    key.modifiers.platform && commands::for_key(key).is_some()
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
    for (id, key) in [(Id::Rename, "\r"), (Id::Trash, "\u{8}")] {
        if let Some(item) = file.itemWithTitle(&NSString::from_str(id.command().title)) {
            item.setKeyEquivalent(&NSString::from_str(key));
        }
    }
}

/// Whether this key press is an automatic repeat. GPUI loses this for ⌘ keys,
/// which macOS first offers to the text input system, so ask AppKit too.
pub(super) fn held(event: &KeyDownEvent) -> bool {
    event.is_held
        || MainThreadMarker::new()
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

    // Bare keys such as Space stay out of the menu bar, where they would also
    // act while someone types in a dialog. Return is added below.
    cx.bind_keys(commands::ALL.iter().filter_map(|command| {
        let key = command.keys.first()?;
        (commands::parse(key).modifiers.platform && command.id != Id::Rename)
            .then(|| command.id.binding(key, MENU_ONLY))
    }));
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-q", Quit, Some(MENU_ONLY)),
        // Text fields handle these keys themselves. The menu serves dialogs too.
        KeyBinding::new("cmd-x", Cut, Some(MENU_ONLY)),
        KeyBinding::new("cmd-c", Copy, Some(MENU_ONLY)),
        KeyBinding::new("cmd-v", Paste, Some(MENU_ONLY)),
        KeyBinding::new("cmd-a", SelectAll, Some(MENU_ONLY)),
    ]);

    let table = |groups: Groups| -> Vec<Vec<MenuItem>> {
        groups
            .iter()
            .map(|group| {
                group
                    .iter()
                    .map(|id| MenuItem::Action {
                        name: id.command().title.into(),
                        action: id.action(),
                        os_action: None,
                    })
                    .collect()
            })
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
                table(APP).remove(0),
                vec![
                    MenuItem::action("Hide Ferrum", Hide),
                    MenuItem::action("Hide Others", HideOthers),
                    MenuItem::action("Show All", ShowAll),
                ],
                vec![MenuItem::action("Quit Ferrum", Quit)],
            ],
        ),
        menu("File", table(FILE)),
        menu(
            "Edit",
            vec![vec![
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            ]],
        ),
        menu("View", table(VIEW)),
        menu("Go", table(GO)),
        menu("Window", {
            let mut groups = vec![vec![
                MenuItem::action("Minimize", Minimize),
                MenuItem::action("Zoom", Zoom),
            ]];
            groups.extend(table(WINDOW));
            groups
        }),
    ]);
    if let Some(mtm) = MainThreadMarker::new() {
        correct_shortcuts(mtm);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_bar_lists_every_command_once() {
        let ids = [APP, FILE, VIEW, GO, WINDOW].map(<[_]>::concat).concat();
        for command in commands::ALL {
            let count = ids.iter().filter(|&&id| id == command.id).count();
            assert_eq!(count, 1, "{}", command.title);
        }
    }

    #[test]
    fn owned_shortcuts_leave_system_keys_alone() {
        for own in [
            "cmd-o",
            "cmd-alt-c",
            "cmd-backspace",
            "cmd-shift-p",
            "cmd-t",
        ] {
            assert!(owns(&commands::parse(own)), "{own}");
        }
        for other in [
            "cmd-h", "cmd-m", "cmd-v", "cmd-a", "cmd-`", "space", "tab", "o",
        ] {
            assert!(!owns(&commands::parse(other)), "{other}");
        }
    }
}
