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

Run `cargo run --release --features gui --bin ferrum-gui -- .` with stable Rust and the macOS Command Line Tools. The first build downloads GPUI and compiles its dependencies. Without a path, Ferrum opens the current folder. If that is `/`, as when started from Finder, it opens the tabs you had when you quit, or your home folder. The terminal build remains the default.

Use ↑, ↓, Page Up, Page Down, Home and End to select, Return or → to enter a folder, and ⌘↑, ← or Backspace to go up. Click an ancestor in the path to jump there. Ferrum selects the folder you came from. Click a row to select it or double-click to open it. Press ⌘. to toggle dotfiles and ⌘R to reload. If the initial folder is unavailable, go up or retry.

The menu bar lists every command with its shortcut. A command is dimmed when it cannot run, for example **Show Package Contents** on a plain file. Folder commands are also dimmed in search and Commands, and while a question is open. In search, Commands and name dialogs, use the Edit menu or its shortcuts to cut, copy, paste and select all. In the list, Copy, Paste and Select All are about files.

## The window

The toolbar shows or hides the sidebar, goes back and forward, shows the path, searches, opens a second pane and lists commands. Rest the pointer on a button for its name and shortcut. A dimmed button says why it cannot run. The title bar shows the folder in the focused pane.

The bar at the bottom shows one thing at a time, the most important first: an error, a folder that is loading or unavailable, the last result, then the number of items. Hold ⌘ for the main shortcuts.

Colors follow the light or dark setting of macOS. ⌘+ and ⌘− change the text size in five steps, and ⌘0 returns to the default. In a narrow list, a long name is shortened in the middle so that its extension stays visible.

## Columns and order

A list shows the size, date and kind of each item as far as there is room. Narrow lists drop the kind first, then the time of day, then the size. Folders have no size.

Click a column title to sort by it, and click again to turn the order around. ⌃⌘1, ⌃⌘2, ⌃⌘5 and ⌃⌘6 sort by name, kind, date and size, as in Finder. The selected item stays selected.

- By name and by kind, folders come first. Names compare as in Finder, so `file 2` comes before `file 10`.
- By date and by size, folders and files mix, with the newest or largest at the top. Downloads starts with the newest.

Each folder keeps its order. A folder with more than about 2,000 items shows names at once and fills in sizes and dates a moment later. Sorting it by size or date waits for them.

Wide lists also show when an item was created and when it came into its folder. Right-click the column titles to choose columns. ⌃⌘7 sorts by date created and ⌃⌘4 by date added.

Drag the edge of the sidebar to change its width. A double-click on the edge puts it back.

## Search by name, type and date

⌘F searches the folder on screen and everything in it. ⇧⌘F searches the whole Mac. The buttons below the field switch between them.

- Type part of a name. An ending finds one type of file: `.pdf`, or `report .pdf` for PDFs with a name. `.png .jpg` finds both.
- **Any kind** narrows the results to folders, images, documents, spreadsheets and so on.
- **Any date** asks for items that were modified, created or added today or in the last 7 days, 30 days or 12 months.

The search on the whole Mac reads the names on its disks when it opens, which takes a few seconds, and asks Spotlight meanwhile. New files are found even if Spotlight is off or behind. A file that is made while the search is open shows up when you open it again. Hidden files, the inside of apps and network drives are left out. Folders of macOS and of apps, such as `~/Library`, are only searched as far as Spotlight knows them. It shows at most 5,000 results.

macOS may ask whether Ferrum can read Desktop, Documents, Downloads and other disks. Without access they are missing from the results.

## Previews

Space shows the selected file beside the list.

| File | Preview |
| --- | --- |
| Excel (`xlsx`), CSV | The values of each visible sheet in a table, up to 2,000 rows. No charts or colors |
| Word, PowerPoint, old Excel (`xls`) | All pages or slides in one scroll, as Quick Look lays them out |
| MP4, MOV, M4V, MP3, M4A, WAV, AIFF, FLAC | The player of macOS. Nothing plays until you press play |
| PDF | The first 10 pages |
| RTF, OpenDocument text | The text without its layout |
| PNG, JPEG, GIF, WebP | The image |
| HEIC, TIFF, SVG, fonts, Pages, Numbers, Keynote | One picture that macOS makes of the first page |
| Text and code | The first 64 KB |

Drag the edge of the preview to change its size. macOS cannot play MKV, AVI and WebM, so they have no preview.

A document in a preview cannot run scripts or load anything from the internet, and its links do nothing.

## Settings

⌘, opens Settings. Choose how large the window is when Ferrum opens: as you left it, one of three sizes, or the size it has now.

## Let the second pane follow

Press ⌥⌘\ and the second pane shows whatever you select in the first: what is in a folder, or the preview of a file, with the facts below. The toolbar has a **Follow** button while both panes are on screen. Press ⌥⌘\ again to stop. A second pane that Follow opened then closes.

The second pane only shows. It keeps its own folder underneath, and nothing can be copied or moved to it until Follow ends. Tab or a click goes into the folder it shows, which then opens there for good. ⌥Return opens the selected folder there without moving the focus.

Follow reads a folder 120 milliseconds after the last key, with a worker of its own, so a very large folder does not slow the first pane down. It needs a window at least 600 points wide. On a network drive it is off.

## Select several items

- Hold Shift with an arrow key, Page Up, Page Down, Home or End to select everything on the way. Going back takes items out again. Shift with a click selects everything up to that row.
- ⌘ with a click adds one item or takes it out. The last selected item stays.
- ⌘A selects everything in the list. With a filter, that is only what the filter shows.
- An arrow key, a letter, a click or Escape goes back to one item. A right-click on a selected row keeps the selection.

The bar says how many items are selected and how large the files among them are. The size of a folder is not known, so it is left out. An outline marks the row that the keys move from. The preview and Follow show that item.

An item that the filter hides leaves the selection and does not come back when the filter goes. Neither does one that was renamed, replaced or removed in the meantime, and no other item takes its place. Opening another folder starts with one item.

Copy, Move and Trash act on all selected items. Rename, Open and the other commands for an item work on one at a time. With several selected they do nothing and say so. A drag that starts on a selected row takes all of them along.

## Find a name in the list

Type the first letters of a name to jump to it. If nothing starts with them, Ferrum looks for them inside names. ↑ and ↓ then go through the matches. The letters clear 1.5 seconds after the last one.

Press ⌥⌘F to filter. The list then shows only names that have the text in them. The filter stays until you press Escape or leave the folder. A hidden item is never selected, so no command can change something you do not see. Press ⌥⌘F again to select the text and type another one. Typing letters takes them as the keyboard sends them. The filter also takes composed text, such as Japanese.

Case and accents make no difference, so `resume` finds `Résumé`.

Escape takes back one thing at a time: letters, the filter, the preview, then a message.

## Go to a folder

Press ⌘L or ⇧⌘G, or click beside the path in the toolbar.

- Type or paste a path. It can start with `~`, be in quotes, have backslashes or be a `file://` address. The list shows what is there and what starts like it. Tab completes. If the path does not exist, Ferrum offers the nearest folder that does. A path to a file shows the file in its folder.
- Or type a few letters of a folder you have opened before. Those you open most often and most recently come first.

## Sidebar

The sidebar has your pinned folders, the mounted volumes, and the last five folders where you changed or opened something or that you went to by name. Walking through folders does not change that list. Press ⌃⌘S to show or hide it.

- Click a place to open it, or press ⌘1 to ⌘9 for the first nine pins.
- ⌃⌘T pins the selected folder, or the open one, and takes a pin out again. Right-click a place for more.
- ⇧Tab moves the focus there. Use ↑, ↓ or a letter, then Return. Escape goes back to the same row. Commands that change items wait until then.

In a narrow window the sidebar opens over the list while it has the focus. A place on a volume that is not connected says **Offline**. Ferrum never reads a folder to draw the sidebar, so macOS does not ask for access until you open one.

## Tabs and split view

| Shortcut | Action |
| --- | --- |
| ⌘T / ⌘W | Open a fresh tab in the current folder / close the active tab |
| Control-Tab / Control-Shift-Tab | Next / previous tab in this pane |
| ⌘\\ | Show both panes or keep just the focused pane visible. The focus stays. The toolbar has a button for it |
| Tab | Switch focus between visible panes |
| ⌥Return | Open the selected folder in the other pane. The focus stays |
| ⌘[ / ⌘] or ⌘← / ⌘→ | Go back / forward in this tab |

Option means the other pane in other places too: with Return or a click in the sidebar, in search and in Go to Folder. It only navigates.

The first split opens the same folder in a new pane. Click a pane to focus it. The focused pane has a colored line above its path and a solid selection. It receives keyboard commands. Each tab keeps its own selection, scroll position, dotfile setting and history for this window. The next launch opens the same tabs. Press ⌘\ again to hide the other pane with its tabs intact. In a window narrower than 600 points, both headers stay and only the focused list is on screen. Tabs appear once a pane has two. Closing the last tab in one pane reveals the remaining pane. Closing the last tab in the window quits Ferrum.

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

⌘L, ⌘F and ⌘K switch between Go to Folder, search and Commands. The first two keep the words you typed. A command for tabs or panes closes them first.

## Typing

The text fields use the input methods of macOS. Accents, Japanese and other composed text work as in other apps. Search and Commands wait until a word is accepted, and Return and Escape belong to the input method until then. ⌥ with an arrow key or Delete works on words, and ⌘ on the whole line. Add Shift to select.

For example, type `term` and press Return to open macOS Terminal in the active pane’s current folder. Ferrum passes the folder path directly to macOS Launch Services. It sends no shell input.

## Right-click menus

Right-click or Control-click a row for commands on that item. Right-click the empty part of a list for commands on the folder. ⌃Return opens the menu for the selected row. Use ↑ and ↓, then Return, or Escape to close it.

**Copy Path** (⌥⌘C) puts the full path of the selected item on the clipboard.

## Open in the default app

Double-click a file or macOS package, or select it and press ⌘O. **Open** in Commands does the same. Ferrum checks the selected item again, then asks macOS to open it as Finder would. Opening an app or script runs it. On a folder, double-click or ⌘O enters it. Links are not opened. If no app handles that kind of file, set one in Finder with Open With.

Return and Space show the built-in preview of a file instead.

## Preview

Press Space to open the preview of the selected item, and Space or Escape to close it. Return does the same for a file. The preview stays in the pane: beside a wide list, below a narrow one. The list keeps the keys, and the preview shows whatever you select next. The other pane is never covered.

- Ferrum shows the first 64 KB of UTF-8 text, or a still picture of a PNG, JPEG, GIF or WebP file. Pictures can have up to 16 MB, 16 megapixels and 8192 pixels per side.
- Below that are the whole name, however long it is, the size and kind, and when the item was changed and created. For a folder it says how many items are inside.
- Moving through a list quickly reads only the item where you stop. Links are never followed, and the selected file is checked again before it is read.
- A file that is in iCloud and not on this Mac is not read, because that would download it. Items in folders on network drives are not counted.

Press ⌘Y or choose **Quick Look** from Commands to open a separate macOS Quick Look window for a file or folder. Ferrum uses the system `qlmanage -p` command and allows one Quick Look session per tab. Close the system window before previewing another item in that tab. Space still uses Ferrum’s built-in preview.

## Git status

In a trusted working tree, press ⌘G to show the branch and changes under the current folder. The bar has the branch and the total. Rows show staged edits, unstaged edits, untracked paths and conflicts. Folders summarize changes beneath them. The total includes deleted paths, hidden items and both sides of renames. Submodule changes are excluded.

Press ⌘R to refresh the snapshot or ⌘G to hide it. Changing folders turns it off. Ferrum runs the system Git in the background with optional locks and filesystem monitors disabled. It skips global and system Git configuration, so global ignore rules may differ from your shell. Local repository settings can still apply.

## macOS packages

The graphical browser labels macOS packages such as applications as Package. Select one and use **Show Package Contents** (⇧⌘O) to browse inside. Ordinary folder navigation and drops onto the package row leave its contents alone. Search matches the package name and skips its contents unless you start the search inside. File operations act on the entire package.

## Drag and drop

Drag files, links and folders from Finder or from Ferrum rows onto a folder row, or onto the background of another pane. A drag from a selected row takes the whole selection, and from another row only that item. Ferrum then shows both paths. Press Return or choose Copy to keep the original, or Cancel to do nothing. An existing name blocks the copy. A dropped symlink stays a link. For moves, use ⇧⌘M. Dragging out to Finder is unsupported.

## File actions on macOS

Select one or more items and use a shortcut, the right-click menu or ⌘K.

| Shortcut | Action |
| --- | --- |
| ⌘N / ⇧⌘N | Create a file / folder in the current directory |
| ⌘Return | Rename the selected item in its row |
| ⌘D / ⇧⌘M | Copy / move to another folder, in two steps |
| ⌘C / ⌘V | Put files on the clipboard / paste them into this folder |
| ⌘Delete | Confirm sending the selection to the macOS Trash |

A copy or move first asks for the folder. The list starts with the folder in the other pane, which its header marks as **Copy target**, then has your pinned and recent folders. Type to find another one, or choose **Browse…** for the macOS panel. ⌥Return only looks at the folder in the other pane.

The second step shows both full paths and checks whether the name is free. Press Return to start, or ⌘D to choose another folder. Holding Return in the first step never starts anything, and neither does a double-click. The destination is checked again when you confirm. With several items it shows the folders, the names and the size. One name that is taken blocks all of them, and the message says which. If the other pane is still loading or its folder is unavailable, the command says so instead.

Once you confirm a copy or move, you can go on working in any tab. The bar shows what is running and for how long, and then the result. A finished change never moves your selection, scrolls the list or closes a search. New items are marked **Arrived** or **New** in the date column until you move the selection there. Press ⌘J or **Show** to go to the last result. If its folder is not open, it opens in the other pane.

⌘Return turns the name into a text field in its row, with the part before the extension selected. Return renames the item. Escape or a click elsewhere keeps the old name. If the name is taken or not possible, the field stays open and the bar says why. While you type, all keys belong to the field. If the item is renamed, replaced or removed in the meantime, the field closes and nothing is renamed.

⌘C puts the selected items on the clipboard, where Finder can paste them too. ⌘V pastes files that were copied in Ferrum, Finder or another app. It shows the second step of a copy first, so nothing is written before you confirm. If the clipboard has text and a filter is open, ⌘V puts the text into the filter. Files are not cut. Use ⇧⌘M to move them.

Before several items are changed, each one is checked again. If one of them was replaced in the meantime, nothing happens to any of them. The items are then changed one after another. If one fails, the rest are not started, and the bar lists what was copied, moved or trashed and what was not.

Several changes can run at once, but never on the same item, on items inside it or on a folder around it. Such a command says what it is waiting for. An item that is still being copied does not appear in lists or in search. If you close the window or quit while something is running, Ferrum closes once it is done. A key press or click keeps it open, and so does a failure.

Cancel or press Escape to leave the filesystem unchanged. A copy or move keeps the original name, with its accents stored the same way, and rejects a destination that already exists. To resolve a conflict, rename the source or choose another destination. Rename can change only the capitalization of a name. After items are moved away or sent to Trash, the next item is selected. A symlink is handled as a link. Trash has no permanent deletion fallback.

The Trash question names the items, or the first ten of them and how many more there are. It starts on Cancel. Return, Escape and Space cancel, and holding a key does nothing. To confirm from the keyboard, press Tab or an arrow key. The button then reads **Move to Trash (Space)**. Press Space.

The app checks the selected item and its parent again before acting. Concurrent changes can still race path-based macOS calls. Avoid changing the same item in another app during an operation. If a large transfer fails, inspect both folders before retrying.

## Access errors

If a folder cannot be read, the last successful listing stays on screen. Check the item’s permissions and macOS Privacy & Security settings. Retry opening the folder, or press ⌘R if the displayed folder needs to be read again. For a read-only destination, choose a writable folder. Ferrum does not change permissions or automatically repeat a failed file operation.

## Disconnected volumes

Press ⌘R to check the current folder. If the scan fails, Ferrum keeps the last listing visible and disables file edits and drops in that tab. Reconnect the volume at its original path and reload, or choose **Find parent** (⇧⌘↑) to open the nearest readable parent. This also works if the starting folder is missing. After leaving the folder, reconnect and press ⌘[ to return through history. Check the new listing before resuming work.

When macOS reports that a volume was ejected or connected, Ferrum reads the folders that are open on it again. A volume that disappears without such a report is noticed at the next scan.

## What Ferrum remembers

Ferrum saves your pinned folders, up to 500 folders you opened with their order and selected item, the recent folders, the open tabs, and the size of the window and the text. Follow, filters and running copies are not saved. The rest is in `~/Library/Application Support/Ferrum/state.json`, which only your account can read. Nothing is sent anywhere.

**Clear Remembered Folders…** in the View menu forgets the opened and recent folders. Pinned folders stay. To reset everything, quit Ferrum and delete the file. A file that Ferrum cannot understand is set aside as `state.json.unreadable`.

## Development

```sh
cargo fmt --check
cargo clippy --features gui --all-targets -- -D warnings
cargo test --features gui
```

Keep filesystem logic in `src/lib.rs`, reading in `src/read.rs`, sorting in `src/order.rs` and background scheduling in `src/scan.rs`. Search, Go to Folder, Commands and both steps of a copy share `src/overlay.rs` and the text field in `src/field.rs`. The preview and Follow show items with `src/preview.rs`. A selection of several items is in `src/several.rs`, files on the clipboard in `src/clipboard.rs` and renaming in the list in `src/naming.rs`. The rules for the width of panes, the preview and the sidebar are in `src/arrange.rs`, and what is saved is in `src/state.rs`. One function per overlay returns both the words above the list and what Return does. Commands for the graphical browser are defined once, in `src/commands.rs`. The menu bar, ⌘K, shortcuts, right-click menus and buttons read that table. The terminal adapter in `src/main.rs` shares the scanner with the GPUI window in `src/bin/ferrum-gui.rs`. A background worker reads and sorts directories. In an interactive terminal, you can select another folder from the displayed list while a scan is running. Only the latest accepted request can update the listing or show a scan error. The worker finishes its current scan before starting the latest queued request. Piped commands run in order. See the [100,000-entry release benchmark](BENCHMARK.md) for measurements and reproduction steps.

See the [milestone map](MILESTONES.md) for acceptance criteria and [GitHub milestones](https://github.com/islamgeniy/ferrum/milestones) for tracking.

## Testing terminal navigation

Run `cargo test --locked --test terminal` on macOS. The tests launch the compiled browser in temporary folders. They check navigation, recovery after a bad command, hidden files, refresh, and exit via both `q` and end of input.

To try a case by hand, run `cargo run -- .`, open a numbered folder, then enter `..`. Try `h` twice to show and hide dotfiles. If anything looks wrong, [open an issue](https://github.com/islamgeniy/ferrum/issues/new) with your macOS version, a sample folder layout, the commands, and the expected and actual results. Replace private filenames and paths with examples.
