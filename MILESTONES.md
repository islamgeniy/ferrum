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
3. Choose Split. In the new pane, go up and select a different row. Press Tab and move the selection. Only the pane with the blue highlight should respond.
4. Choose Single, then Split. Check both listings and selections. Close a tab with ⌘W and verify the other pane keeps its tabs and history.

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
5. Open a nested folder in a temporary disk image. Eject the image and reload. Check the warning and disabled edits. Remount at the original path and reload. Repeat the eject and reload, then use **Find parent** to leave the missing subtree.
