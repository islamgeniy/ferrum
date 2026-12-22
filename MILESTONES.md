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
