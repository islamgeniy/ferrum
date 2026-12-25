# Ferrum

Ferrum is a keyboard-first file manager for macOS written in Rust. It runs alongside Finder. The first goal is to browse a large project directory, enter a folder and return without losing your place.

See [compatibility, recovery and distribution](docs/DISTRIBUTION.md) for tested Macs, troubleshooting and release checks.

## Prototype

The terminal browser is read-only. The graphical browser can change files. No indexing, file modification or system integration is required to try the core.

With stable Rust and Cargo installed, run from the repository root:

```sh
cargo run -- .
```

Enter a directory number to open it, `..` to go up, `h` to toggle dotfiles, `r` to refresh or `q` to quit. Commands require Return. Directories appear first. Symlinks are labelled and cannot be entered from the list.

## Graphical browser on macOS

Run `cargo run --release --features gui --bin ferrum-gui -- .` with stable Rust and the macOS Command Line Tools. The first build downloads GPUI and compiles its dependencies. Without a path, Ferrum opens the current folder. If that is `/`, as when started from Finder, it opens your home folder. The terminal build remains the default.

Use ↑ and ↓ to select, Return or → to enter a folder, and ⌘↑, ← or Backspace to go up. Click an ancestor in the path to jump there. Ferrum selects the folder you came from. Click a row to select it or double-click to open it. Press ⌘. to toggle dotfiles and ⌘R to reload. If the initial folder is unavailable, go up or retry.

The menu bar lists every command with its shortcut. A command is dimmed when it cannot run, for example **Show Package Contents** on a plain file. Folder commands are also dimmed in search, previews and Commands, and while a question is open. In search, Commands and name dialogs, use the Edit menu or its shortcuts to cut, copy, paste and select all.

## The window

The toolbar goes back and forward, shows the path, searches, opens a second pane and lists commands. Rest the pointer on a button for its name and shortcut. A dimmed button says why it cannot run. The title bar shows the folder in the focused pane.

The bar at the bottom shows one thing at a time, the most important first: an error, a folder that is loading or unavailable, the last result, then the number of items. Hold ⌘ for the main shortcuts.

Colors follow the light or dark setting of macOS. ⌘+ and ⌘− change the text size in five steps, and ⌘0 returns to the default. The size applies until you quit. In a narrow list, a long name is shortened in the middle so that its extension stays visible.

## Columns and order

A list shows the size, date and kind of each item as far as there is room. Narrow lists drop the kind first, then the time of day, then the size. Folders have no size.

Click a column title to sort by it, and click again to turn the order around. ⌃⌘1, ⌃⌘2, ⌃⌘5 and ⌃⌘6 sort by name, kind, date and size, as in Finder. The selected item stays selected.

- By name and by kind, folders come first. Names compare as in Finder, so `file 2` comes before `file 10`.
- By date and by size, folders and files mix, with the newest or largest at the top. Downloads starts with the newest.

Each folder keeps its order until you quit Ferrum. A folder with more than about 2,000 items shows names at once and fills in sizes and dates a moment later. Sorting it by size or date waits for them.

## Tabs and split view

| Shortcut | Action |
| --- | --- |
| ⌘T / ⌘W | Open a fresh tab in the current folder / close the active tab |
| Control-Tab / Control-Shift-Tab | Next / previous tab in this pane |
| ⌘\\ | Show both panes or keep just the focused pane visible. The toolbar has a button for it |
| Tab | Switch focus between visible panes |
| ⌘[ / ⌘] or ⌘← / ⌘→ | Go back / forward in this tab |

The first split opens the same folder in a new pane. Click a pane to focus it. The focused pane has a colored line above its path and a solid selection. It receives keyboard commands. Each tab keeps its own selection, scroll position, dotfile setting and history for this window. Press ⌘\ again to hide the other pane with its tabs intact. Tabs appear once a pane has two. Closing the last tab in one pane reveals the remaining pane. Closing the last tab in the window quits Ferrum.

Back and Forward rescan the folder before restoring your place. A failed scan leaves you on the current listing so you can retry. If the selected name has disappeared, Ferrum selects the item at the saved row or the last remaining item. Every tab that shows a folder is read again after Ferrum changes something in it. Use ⌘R after changes in other apps.

## Search the current folder

Press ⌘F or click the magnifying glass in the toolbar. Search opens over the list. Type part of a file or folder name. For example, `proj` finds `Project-Plan.pdf` and `my-project`. Each match shows its folder, seen from the one you search, and its date.

Names that start with the text come first, then those in the nearest folder. Items with the same name start with the newest. The line under the text field always says what Return will do.

- Use ↑ and ↓ to select a result. Return or a click shows the item selected in its containing folder. ⌘O opens a file or package in its default app.
- Press ⌘A to replace the query, ⌘V to paste or ⌘Delete to clear it. Escape or a click beside the results returns to the listing and selection behind them.
- To search dotfiles and hidden subfolders, turn on ⌘. before starting search.

The first nonempty query starts a background index for that folder and its subfolders. Upper and lower case make no difference, nor does the way a file name stores its accents. Ferrum reads directory entries and metadata, skips symlink traversal and reports folders it cannot read. The index stays in memory for this search only. Closing search discards it, and so does switching tabs or panes.

While a query is active, Ferrum checks directory metadata about every 1.5 seconds and rescans changed folders. New matches go below the ones you see. If the highlighted item disappears, nothing is highlighted and Return does nothing until you pick another. Large trees and slow disks can take longer. Clearing the query pauses updates. Regular folder listings still use ⌘R to refresh.

## Commands

While browsing a folder, press ⌘K or ⇧⌘P, or click Commands in the toolbar. Type part of a command, use ↑ and ↓ to choose, then press Return, or click a command. Escape or a click beside the list cancels.

The list has every command. The line under the text field says what Return will do with the current selection. A command that cannot run stays in the list with the reason. ↑ and ↓ skip it, and a click on it leaves the list open.

⌘F and ⌘K switch between search and Commands. A command for tabs or panes closes them first.

## Typing

The text fields use the input methods of macOS. Accents, Japanese and other composed text work as in other apps. Search and Commands wait until a word is accepted, and Return and Escape belong to the input method until then. ⌥ with an arrow key or Delete works on words, and ⌘ on the whole line. Add Shift to select.

For example, type `term` and press Return to open macOS Terminal in the active pane’s current folder. Ferrum passes the folder path directly to macOS Launch Services. It sends no shell input.

## Right-click menus

Right-click or Control-click a row for commands on that item. Right-click the empty part of a list for commands on the folder. ⌃Return opens the menu for the selected row. Use ↑ and ↓, then Return, or Escape to close it.

**Copy Path** (⌥⌘C) puts the full path of the selected item on the clipboard.

## Open in the default app

Double-click a file or macOS package, or select it and press ⌘O. **Open** in Commands does the same. Ferrum checks the selected item again, then asks macOS to open it as Finder would. Opening an app or script runs it. On a folder, double-click or ⌘O enters it. Links are not opened. If no app handles that kind of file, set one in Finder with Open With.

Return and Space show the built-in preview for files instead.

## File previews

Select a regular file and press Space or Return. Space or Escape closes the preview and keeps your place. Ferrum shows the first 64 KiB of UTF-8 text or a still preview of PNG, JPEG, GIF and WebP images. Image limits are 16 MiB, 16 megapixels and 8192 pixels per side. Ferrum skips symlinks and checks the selected file again before loading.

Press ⌘Y or choose **Quick Look** from Commands to open a separate macOS Quick Look window for a file or folder. Ferrum uses the system `qlmanage -p` command and allows one Quick Look session per tab. Close the system window before previewing another item in that tab. Space still uses Ferrum’s built-in preview.

## Git status

In a trusted working tree, press ⌘G to show the branch and changes under the current folder. The bar has the branch and the total. Rows show staged edits, unstaged edits, untracked paths and conflicts. Folders summarize changes beneath them. The total includes deleted paths, hidden items and both sides of renames. Submodule changes are excluded.

Press ⌘R to refresh the snapshot or ⌘G to hide it. Changing folders turns it off. Ferrum runs the system Git in the background with optional locks and filesystem monitors disabled. It skips global and system Git configuration, so global ignore rules may differ from your shell. Local repository settings can still apply.

## macOS packages

The graphical browser labels macOS packages such as applications as Package. Select one and use **Show Package Contents** (⇧⌘O) to browse inside. Ordinary folder navigation and drops onto the package row leave its contents alone. Search matches the package name and skips its contents unless you start the search inside. File operations act on the entire package.

## Drag and drop

Drag one file, link or folder from Finder or a Ferrum row onto a folder row, or onto the background of another pane. Check the source and destination in the confirmation dialog. Choose Copy to keep the original or Cancel to do nothing. Existing names block the copy. A dropped symlink stays a link. For moves, use ⇧⌘M. Dragging out to Finder and multi-item drops are unsupported.

## File actions on macOS

Select one item and use a shortcut, the right-click menu or ⌘K.

| Shortcut | Action |
| --- | --- |
| ⌘N / ⇧⌘N | Create a file / folder in the current directory |
| ⌘Return | Rename the selected item in place |
| ⌘D / ⇧⌘M | Choose a destination folder for a copy / move |
| ⌘Delete | Confirm sending the selection to the macOS Trash |

Once you confirm a copy or move, you can go on working in any tab. The bar shows what is running and for how long, and then the result. A finished change never moves your selection, scrolls the list or closes a search. New items are marked **Arrived** or **New** in the date column until you move the selection there. Press ⌘J or **Show** to go to the last result. If its folder is not open, it opens in the other pane.

Several changes can run at once, but never on the same item, on items inside it or on a folder around it. Such a command says what it is waiting for. An item that is still being copied does not appear in lists or in search. If you close the window or quit while something is running, Ferrum closes once it is done. A key press or click keeps it open, and so does a failure.

Cancel the dialog or press Escape to leave the filesystem unchanged. A copy or move keeps the original name and rejects a destination that already exists. To resolve a conflict, rename the source or choose another destination. Rename can change only the capitalization of a name. After an item is moved away or sent to Trash, the selection stays at the same row. A symlink is handled as a link. Trash has no permanent deletion fallback.

The Trash question starts on Cancel. Return, Escape and Space cancel, and holding a key does nothing. To confirm from the keyboard, press Tab or an arrow key. The button then reads **Move to Trash (Space)**. Press Space.

The app checks the selected item and its parent again before acting. Concurrent changes can still race path-based macOS calls. Avoid changing the same item in another app during an operation. If a large transfer fails, inspect both folders before retrying.

## Access errors

If a folder cannot be read, the last successful listing stays on screen. Check the item’s permissions and macOS Privacy & Security settings. Retry opening the folder, or press ⌘R if the displayed folder needs to be read again. For a read-only destination, choose a writable folder. Ferrum does not change permissions or automatically repeat a failed file operation.

## Disconnected volumes

Press ⌘R to check the current folder. If the scan fails, Ferrum keeps the last listing visible and disables file edits and drops in that tab. Reconnect the volume at its original path and reload, or choose **Find parent** (⇧⌘↑) to open the nearest readable parent. This also works if the starting folder is missing. After leaving the folder, reconnect and press ⌘[ to return through history. Check the new listing before resuming work. Ferrum detects an unavailable folder when it scans and does not watch for ejection events.

## Development

```sh
cargo fmt --check
cargo clippy --features gui --all-targets -- -D warnings
cargo test --features gui
```

Keep filesystem logic in `src/lib.rs`, reading in `src/read.rs`, sorting in `src/order.rs` and background scheduling in `src/scan.rs`. Search and Commands share `src/overlay.rs` and the text field in `src/field.rs`. One function per overlay returns both the words above the list and what Return does. Commands for the graphical browser are defined once, in `src/commands.rs`. The menu bar, ⌘K, shortcuts, right-click menus and buttons read that table. The terminal adapter in `src/main.rs` shares the scanner with the GPUI window in `src/bin/ferrum-gui.rs`. A background worker reads and sorts directories. In an interactive terminal, you can select another folder from the displayed list while a scan is running. Only the latest accepted request can update the listing or show a scan error. The worker finishes its current scan before starting the latest queued request. Piped commands run in order. See the [100,000-entry release benchmark](BENCHMARK.md) for measurements and reproduction steps.

See the [milestone map](MILESTONES.md) for acceptance criteria and [GitHub milestones](https://github.com/islamgeniy/ferrum/milestones) for tracking.

## Testing terminal navigation

Run `cargo test --locked --test terminal` on macOS. The tests launch the compiled browser in temporary folders. They check navigation, recovery after a bad command, hidden files, refresh, and exit via both `q` and end of input.

To try a case by hand, run `cargo run -- .`, open a numbered folder, then enter `..`. Try `h` twice to show and hide dotfiles. If anything looks wrong, [open an issue](https://github.com/islamgeniy/ferrum/issues/new) with your macOS version, a sample folder layout, the commands, and the expected and actual results. Replace private filenames and paths with examples.
