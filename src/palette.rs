use super::*;
use gpui::Keystroke;
use std::{
    os::unix::fs::MetadataExt,
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Terminal,
    Open,
    Preview,
    QuickLook,
    Git,
    Search,
    Hidden,
    Reload,
}

impl Item {
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Terminal => ("Open Terminal here", ""),
            Self::Open => ("Open in default app", "⌘O"),
            Self::QuickLook => ("Quick Look selection", "⌘Y"),
            Self::Preview => ("Preview selected file", "Space"),
            Self::Git => ("Toggle Git status", "⌘G"),
            Self::Search => ("Search this folder", "⌘F"),
            Self::Hidden => ("Toggle hidden files", "⌘."),
            Self::Reload => ("Reload folder", "⌘R"),
        }
    }
}

fn matches(query: &str, preview: bool, open: bool) -> Vec<Item> {
    use Item::*;
    let query = query.to_lowercase();
    [
        Terminal, Open, Preview, QuickLook, Git, Search, Hidden, Reload,
    ]
    .into_iter()
    .filter(|&item| preview || item != Preview)
    .filter(|&item| open || item != Open)
    .filter(|item| {
        let label = item.label().0.to_lowercase();
        query.split_whitespace().all(|word| label.contains(word))
    })
    .collect()
}

// Give Launch Services a directory URL via an absolute path argument. Never
// interpolate a path into a shell command or send text to a running shell.
fn terminal_command(path: &Path, id: (u64, u64)) -> io::Result<Command> {
    let meta = path.metadata()?;
    if !path.is_absolute()
        || !meta.is_dir()
        || (meta.dev(), meta.ino()) != id
        || path.canonicalize()? != path
    {
        return Err(io::Error::other(
            "Folder changed. Reload before opening Terminal.",
        ));
    }
    let mut command = Command::new("/usr/bin/open");
    command
        .args(["-b", "com.apple.Terminal"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

fn launch(path: &Path, id: (u64, u64)) -> io::Result<()> {
    if !terminal_command(path, id)?.status()?.success() {
        return Err(io::Error::other("macOS could not open Terminal"));
    }
    Ok(())
}

pub(super) struct Palette {
    query: String,
    selected: usize,
    scroll: UniformListScrollHandle,
}

impl Explorer {
    pub(super) fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.busy || self.browser.current().is_none() {
            return;
        }
        if self.palette.take().is_none() {
            self.palette = Some(Palette {
                query: String::new(),
                selected: 0,
                scroll: UniformListScrollHandle::new(),
            });
        }
        cx.notify();
    }

    fn run_command(&mut self, command: Item, cx: &mut Context<Self>) {
        self.palette = None;
        self.error = None;
        self.notice = None;
        match command {
            Item::Terminal => {
                let Some(folder) = self.browser.current() else {
                    return;
                };
                let path = folder.path().to_owned();
                let id = folder.directory_id;
                self.busy = true;
                let worker = cx
                    .background_executor()
                    .spawn(async move { launch(&path, id) });
                cx.spawn(async move |view, cx| {
                    let result = worker.await;
                    let _ = view.update(cx, |this, cx| {
                        this.busy = false;
                        match result {
                            Ok(()) => this.notice = Some("Opened Terminal".into()),
                            Err(error) => this.error = Some(recovery::describe("Terminal", &error)),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Item::Open => self.open_selected(cx),
            Item::QuickLook => self.quick_look(cx),
            Item::Preview => self.open_preview(cx),
            Item::Git => self.toggle_git(cx),
            Item::Search => self.start_search(cx),
            Item::Hidden => self.act(Action::Hidden, cx),
            Item::Reload => self.act(Action::Refresh, cx),
        }
        cx.notify();
    }

    pub(super) fn palette_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let (preview, open) = (self.can_preview(), self.can_open());
        let Some(palette) = &mut self.palette else {
            return;
        };
        let items = matches(&palette.query, preview, open);
        match key.key.as_str() {
            "escape" => return self.toggle_palette(cx),
            "enter" => {
                if let Some(&item) = items.get(palette.selected) {
                    self.run_command(item, cx);
                }
                return;
            }
            "down" | "up" => {
                let n = items.len();
                if n == 0 {
                    return;
                }
                palette.selected =
                    (palette.selected + if key.key == "down" { 1 } else { n - 1 }) % n;
            }
            _ => {
                if key.key == "backspace" {
                    if key.modifiers.platform {
                        palette.query.clear();
                    } else {
                        palette.query.pop();
                    }
                } else {
                    let input = if key.modifiers.platform && key.key == "v" {
                        cx.read_from_clipboard().and_then(|clip| clip.text())
                    } else if !key.modifiers.platform && !key.modifiers.control {
                        key.key_char.clone()
                    } else {
                        None
                    };
                    let Some(input) = input else {
                        return;
                    };
                    if input.chars().any(char::is_control) {
                        return;
                    }
                    palette.query.push_str(&input);
                }
                palette.selected = 0;
            }
        }
        palette
            .scroll
            .scroll_to_item(palette.selected, ScrollStrategy::Center);
        cx.notify();
    }
}

impl Palette {
    pub(super) fn render(&self, view: &Explorer, cx: &mut Context<Explorer>) -> impl IntoElement {
        let items = matches(&self.query, view.can_preview(), view.can_open());
        let selected = self.selected;
        let name = display(view.path().as_os_str());
        let field = if self.query.is_empty() {
            "Type a command…".into()
        } else {
            self.query.clone()
        };
        div()
            .size_full()
            .id(("palette", cx.entity_id()))
            .track_focus(&view.focus)
            .on_key_down(cx.listener(Explorer::key_down))
            .flex()
            .flex_col()
            .bg(rgb(PAPER))
            .text_color(rgb(INK))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(54.))
                    .bg(rgb(PANEL))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_1()
                            .flex_1()
                            .min_w_0()
                            .rounded_md()
                            .bg(rgb(PAPER))
                            .border_1()
                            .border_color(rgb(INDIGO))
                            .text_size(px(15.))
                            .child(div().text_color(rgb(INDIGO)).child("›"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(self.query.is_empty(), |d| d.text_color(rgb(MUTED)))
                                    .child(field),
                            ),
                    )
                    .child(
                        button("close-commands", "Cancel  Esc")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_palette(cx))),
                    ),
            )
            .child(
                div()
                    .px_4()
                    .py_2()
                    .text_color(rgb(MUTED))
                    .truncate()
                    .child(name),
            )
            .when(items.is_empty(), |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(MUTED))
                        .child("No matching commands"),
                )
            })
            .when(!items.is_empty(), |d| {
                d.child(
                    div().flex_1().min_h_0().px_2().overflow_hidden().child(
                        uniform_list(
                            "commands",
                            items.len(),
                            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                                let focused = this.focus.is_focused(window);
                                range
                                    .map(|i| {
                                        let item = items[i];
                                        let (label, shortcut) = item.label();
                                        div()
                                            .id(("command", i))
                                            .h(px(42.))
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .px_3()
                                            .text_size(px(15.))
                                            .cursor_pointer()
                                            .rounded_md()
                                            .when(selected == i && focused, |d| {
                                                d.bg(rgb(INDIGO)).text_color(rgb(PAPER))
                                            })
                                            .when(selected == i && !focused, |d| {
                                                d.bg(rgb(0xe6e8f1))
                                            })
                                            .when(selected != i, |d| d.hover(|s| s.bg(rgb(PANEL))))
                                            .child(label)
                                            .child(div().text_size(px(13.)).child(shortcut))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_command(item, cx)
                                            }))
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(self.scroll.clone())
                        .size_full(),
                    ),
                )
            })
            .child(
                div()
                    .flex_none()
                    .bg(rgb(PANEL))
                    .px_4()
                    .py_2()
                    .text_color(rgb(MUTED))
                    .child("↑↓ Select     ↩ Run     Esc Cancel"),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};
    #[test]
    fn palette_filters_commands_by_context_and_words() {
        assert_eq!(matches("TeRM", false, false), [Item::Terminal]);
        assert_eq!(matches("stat git", false, false), [Item::Git]);
        assert!(matches("preview", false, true).is_empty());
        assert_eq!(matches("preview", true, false), [Item::Preview]);
        assert!(matches("default app", true, false).is_empty());
        assert_eq!(matches("default app", false, true), [Item::Open]);
        assert!(matches("no such action", true, true).is_empty());
    }
    #[test]
    fn terminal_uses_one_literal_directory_argument_and_rejects_stale_paths() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-terminal-{}", std::process::id()));
        let folder = root.join("O'Brien $HOME & notes");
        fs::create_dir_all(&folder)?;
        let meta = folder.metadata()?;
        let id = (meta.dev(), meta.ino());
        let command = terminal_command(&folder, id)?;
        assert_eq!(command.get_program(), "/usr/bin/open");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                OsStr::new("-b"),
                OsStr::new("com.apple.Terminal"),
                folder.as_os_str()
            ]
        );
        let saved = root.join("saved");
        fs::rename(&folder, &saved)?;
        symlink(&saved, &folder)?;
        assert!(terminal_command(&folder, id).is_err());
        fs::remove_file(&folder)?;
        fs::create_dir(&folder)?;
        assert!(terminal_command(&folder, id).is_err());
        fs::remove_dir_all(root)
    }
}
