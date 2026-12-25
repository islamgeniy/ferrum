# Ferrum milestone map

Each release builds on the previous one. The first usable graphical build is v0.1.

| Release | Scope | Acceptance test |
| --- | --- | --- |
| v0.1 | Read-only browser | Navigate with arrows, Return and parent shortcut in GPUI. Toggle dotfiles. Recover from unreadable paths. |
| v0.2 | File operations | Create, rename, copy, move and send to Trash. Test conflicts, cancellation, metadata and symlinks in disposable folders. Never silently overwrite. |
| v0.3 | Navigation | Tabs and two panes retain independent selection, scroll position and history. |
| v0.4 | Search | Index an opted-in folder, find paths by partial name and reflect renames and deletes without restarting. |
| v0.5 | Developer tools | Preview text and images, display Git status and launch a terminal from the command palette. |
| v0.6 | macOS integration | Test Quick Look, drag and drop, packages, denied permissions and disconnected volumes. |
| v0.7 | Workbench redesign | One window with a sidebar, two panes and one bar, in light and dark mode. Every command from one table. Filter, Go to Folder, copy in two steps, a preview in its pane and Follow. Tabs, pins and orders return at the next launch. |
| v0.8 | Several items at once | Select several items and copy, move or trash them together. Copy files with ⌘C and ⌘V. Rename in the list. Nothing outside the selection is ever touched. |
| v1.0 | Distribution | Verify signed and notarized installation on a clean Mac. Publish compatibility, recovery guidance and performance results. |

## v0.1 implementation order

1. Read one directory without recursing. Preserve native names and keep the old listing on failure.
2. Exercise navigation through a terminal adapter and run tests on macOS.
3. Move scanning off the UI thread. Discard stale results when the user changes folders.
4. Render visible rows in GPUI, add breadcrumbs and restore selection on return.
5. Benchmark a disposable 100,000-entry folder in release mode. Record Mac model, OS, time to first row, full sort time, peak memory and frame times during scrolling. Compare cold and warm runs separately.

## v0.3 navigation check

1. Open a folder with two subfolders and several screens of files. Enter the first subfolder, scroll down and select a file. Note the first visible row.
2. Press ⌘T, go up and enter the second subfolder. Use Control-Tab to return. Check the selected file and first visible row, then use ⌘[ and ⌘] to go back and forward.
3. Press ⌘\. The focus should stay. Press Tab to go to the new pane, go up and select a different row. Press Tab again and move the selection. Only the pane with the colored line should respond.
4. Press ⌘\ twice. Check both listings and selections. Close a tab with ⌘W and verify the other pane keeps its tabs and history.

## v0.4 search check

1. In a disposable folder, put `Archive/Notes.md`, `Design/Project.md` and `.private/Secret.md` in separate subfolders. Start with dotfiles hidden.
2. Press ⌘F and type `md`. Check that the two visible matches show their respective parent folders.
3. In Finder rename `Project.md` to `Updated.md` and remove `Notes.md`. Keep the query open. After the next refresh, only `Design/Updated.md` should remain.
4. Press Return and verify that Ferrum selects `Updated.md` inside Design. Go back, enable dotfiles and repeat the search. The hidden match should now appear too.

## v0.5 developer tools check

1. Select a UTF-8 file and press Space. Close with Escape and verify the selection remains. Repeat with a PNG. Try a binary file to check the unavailable state.
2. In a trusted disposable repository with staged, modified and untracked items, press ⌘G. Compare the branch, row labels and total with `git status --short --branch --no-renames -- .`. Change a file, press ⌘R and check the new snapshot.
3. In split view, focus a folder whose name contains a space. Press ⌘K, type `term` and press Return. Check that the new Terminal session starts in that folder. Repeat from the other pane. Check that Escape cancels the palette without running a command.

## v0.6 macOS integration check

1. Select a text file or PNG, press ⌘Y and close Quick Look. Check that Space still opens the built-in preview. Press ⌘O, then double-click the file. Check that both open it in its default app.
2. Drop one disposable file from Finder or the other pane onto a folder. Cancel once, then confirm. Verify both copies match and a second drop cannot overwrite the first.
3. Create a disposable `Demo.app/Contents` with a uniquely named text file. Check the package label and that search from outside skips the file. Press ⇧⌘O to browse inside and search again.
4. Deny access to a disposable folder. Check that opening it preserves the last listing and a denied copy leaves the source intact. Restore access and retry.
5. Open a nested folder in a temporary disk image. Eject the image. The warning should appear without a reload, and edits should be off. Remount it at the original path and check that the listing returns. Eject it again, then use **Find parent** to leave the missing subtree.

## v0.7 redesign, in 12 steps

All of them are done.

| Step | What it added |
| --- | --- |
| 1 | One table of commands for the menu bar, ⌘K, keys, buttons and right-click menus |
| 2 | The Workbench look with dark mode, one toolbar, one bar and five text sizes |
| 3 | Size, date and kind columns, sorted as in Finder |
| 4 | Copies and moves that run while the window stays usable |
| 5 | A text field with macOS input methods. Search and Commands open over the list |
| 6 | Typing jumps to a name. ⌥⌘F filters |
| 7 | Saved tabs, orders and folders. ⌘L goes to a folder |
| 8 | A sidebar with pins, volumes and recent folders |
| 9 | Copy and move in two steps |
| 10 | Two panes that keep the focus, with a named copy target |
| 11 | A preview inside its pane, with facts |
| 12 | A second pane that follows the selection |

## v0.7 redesign check

1. Type the first letters of a name, wait two seconds and type others. Press ⌥⌘F and filter. Press ⌘Delete with no match on screen. Nothing should happen.
2. Press ⌘L and paste a path in quotes. Then type part of a folder you opened before. Check that the line under the field always says where Return goes.
3. Pin a folder with ⌃⌘T. Quit and start Ferrum from Finder. The tabs, the pin and the order of each folder should be back.
4. Select a file and press ⌘D. Hold Return in the first step. Nothing should start. Let go, look at both paths and confirm. Repeat it, and check that the second copy is refused because of the name.
5. Press Space on a file and use the arrow keys. Make the window narrow. The list and the selected row should stay on screen.
6. Press ⌥⌘\ and select folders and files. Try ⌘D, which should say that Follow has to end first. Press Tab to go into a folder that the second pane shows.

## v0.8 several items at once

Ferrum works on one item at a time. People expect a file manager to copy, move and trash several files together, so this comes before 1.0. Copying files with ⌘C and ⌘V and renaming in the list were put off during the redesign.

1. **Select several items.** Shift with a click or an arrow key extends the selection, ⌘ with a click adds or removes one item, and ⌘A selects all that the filter shows. A hidden item is never part of the selection. The bar says how many items are selected and how large they are.
2. **Copy, move and trash them together.** Both steps of a copy and the Trash question name the number of items. Every name is checked before anything starts, and one taken name blocks the whole change. Each item keeps the identity it had when it was selected. If one fails halfway, the bar says which items arrived and which did not.
3. **Drag several items** from Finder and between panes.
4. **⌘C and ⌘V for files.** Files copied in Finder can be pasted in Ferrum, and the other way around. Pasting shows the second step of a copy first.
5. **Rename in the list.** The name turns into a text field in its row, with the part before the extension selected. Return renames, Escape or a click elsewhere cancels. It works with macOS input methods.

## v0.8 check

1. In a disposable folder, select three files and a folder with Shift and ⌘. Filter so that one of them is hidden, and press ⌘Delete. The question should name only what is on screen. Cancel it.
2. Copy the selection to the other pane. Put a file with one of the names there first. Nothing should be copied, and the message should name it. Remove it and copy again.
3. Start a large copy of several items and eject the destination. Check that the bar says what arrived, and that every original is still there.
4. Copy two files in Finder and press ⌘V in Ferrum. Then copy two in Ferrum and paste them in Finder.
5. Rename a file in the list, once with a name that is taken and once with a Japanese or accented name. Click away during a third one. The name should stay.
