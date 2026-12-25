use super::{
    commands::{Command, ALL},
    *,
};
use std::{
    os::unix::fs::MetadataExt,
    process::{self, Stdio},
};

/// Every command that matches, including those that cannot run now.
fn matches(query: &str) -> Vec<&'static Command> {
    ALL.iter()
        .filter(|command| command.id != Id::Commands && command.matches(query))
        .collect()
}

// Give Launch Services a directory URL via an absolute path argument. Never
// interpolate a path into a shell command or send text to a running shell.
fn terminal_command(path: &Path, id: (u64, u64)) -> io::Result<process::Command> {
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
    let mut command = process::Command::new("/usr/bin/open");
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

    pub(super) fn open_terminal(&mut self, cx: &mut Context<Self>) {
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

    /// Close ⌘K and run the command. One that cannot run leaves it open, where
    /// the last line gives the reason.
    fn choose(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        if id.blocked(&self.state()).is_none() {
            self.palette = None;
            self.run(id, window, cx);
        }
    }

    pub(super) fn palette_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let Some(palette) = &mut self.palette else {
            return;
        };
        let items = matches(&palette.query);
        match key.key.as_str() {
            "escape" => return self.toggle_palette(cx),
            "enter" => {
                if let Some(command) = items.get(palette.selected).filter(|_| !menu::held(event)) {
                    self.choose(command.id, window, cx);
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
        let items = matches(&self.query);
        let state = view.state();
        let selected = self.selected;
        let words = items.get(selected).map_or_else(
            || "Try another word".into(),
            |command| match command.id.blocked(&state) {
                Some(reason) => command.id.refusal(reason),
                None => format!("↩  {}", command.id.says(&state)),
            },
        );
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
                                        let command = items[i];
                                        let id = command.id;
                                        let reason = id.blocked(&state);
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
                                            .when(reason.is_some(), |d| d.text_color(rgb(MUTED)))
                                            .when(selected == i && focused, |d| {
                                                d.bg(rgb(INDIGO)).text_color(rgb(PAPER))
                                            })
                                            .when(selected == i && !focused, |d| {
                                                d.bg(rgb(0xe6e8f1))
                                            })
                                            .when(selected != i, |d| d.hover(|s| s.bg(rgb(PANEL))))
                                            .child(command.title)
                                            .child(
                                                div().text_size(px(13.)).child(reason.map_or_else(
                                                    || command.shortcut(),
                                                    Into::into,
                                                )),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.choose(id, window, cx)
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
                    .truncate()
                    .child(words),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};
    #[test]
    fn palette_finds_commands_by_any_of_their_words() {
        let ids = |query| matches(query).iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids("TeRM"), [Id::Terminal]);
        assert_eq!(ids("stat git"), [Id::Git]);
        assert_eq!(ids("preview"), [Id::Preview]);
        assert_eq!(ids("default app"), [Id::Open]);
        assert_eq!(ids("delete"), [Id::Trash]);
        assert!(ids("no such action").is_empty());
        assert_eq!(ids("").len(), ALL.len() - 1);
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
