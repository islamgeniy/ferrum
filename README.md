# Ferrum

Ferrum is a keyboard-first file manager for macOS written in Rust. It runs alongside Finder. The first goal is to browse a large project directory, enter a folder and return without losing your place.

## Prototype

The terminal and GPUI browsers are read-only. No indexing, file modification or system integration is required to try the core.

With stable Rust and Cargo installed, run from the repository root:

```sh
cargo run -- .
```

Enter a directory number to open it, `..` to go up, `h` to toggle dotfiles, `r` to refresh or `q` to quit. Commands require Return. Directories appear first. Symlinks are labelled and cannot be entered from the list.

## Graphical browser on macOS

Run `cargo run --release --features gui --bin ferrum-gui -- .` with stable Rust and the macOS Command Line Tools. The first build downloads GPUI and compiles its dependencies. The terminal build remains the default.

Use ↑ and ↓ to select, Return or → to enter a folder, and ⌘↑, ← or Backspace to go up. Click an ancestor in the path to jump there. Ferrum selects the folder you came from. Click a row to select it or double-click a folder to open it. Press ⌘. to toggle dotfiles and ⌘R to reload. If the initial folder is unavailable, go up or retry.

## Development

```sh
cargo fmt --check
cargo clippy --features gui --all-targets -- -D warnings
cargo test --features gui
```

Keep filesystem logic in `src/lib.rs` and background scheduling in `src/scan.rs`. The terminal adapter in `src/main.rs` shares the scanner with the GPUI window in `src/bin/ferrum-gui.rs`. A background worker reads and sorts directories. In an interactive terminal, you can select another folder from the displayed list while a scan is running. Only the latest accepted request can update the listing or show a scan error. The worker finishes its current scan before starting the latest queued request. Piped commands run in order. See the [100,000-entry release benchmark](BENCHMARK.md) for measurements and reproduction steps.

See the [milestone map](MILESTONES.md) for acceptance criteria and [GitHub milestones](https://github.com/islamgeniy/ferrum/milestones) for tracking.

## Testing terminal navigation

Run `cargo test --locked --test terminal` on macOS. The tests launch the compiled browser in temporary folders. They check navigation, recovery after a bad command, hidden files, refresh, and exit via both `q` and end of input.

To try a case by hand, run `cargo run -- .`, open a numbered folder, then enter `..`. Try `h` twice to show and hide dotfiles. If anything looks wrong, [open an issue](https://github.com/islamgeniy/ferrum/issues/new) with your macOS version, a sample folder layout, the commands, and the expected and actual results. Replace private filenames and paths with examples.
