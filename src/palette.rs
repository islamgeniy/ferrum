use super::{
    commands::{State, ALL},
    field::TextField,
    overlay::{Parts, Strip, Word},
    theme::Look,
    *,
};
use gpui::{Div, Entity, Subscription};
use std::{
    os::unix::fs::MetadataExt,
    process::{self, Stdio},
};

/// Every command that matches, including those that cannot run now. With text,
/// those that can run and start with it come first.
fn matches(query: &str, state: &State) -> Vec<Id> {
    let query = query.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let found = ALL.iter().filter(|c| c.id != Id::Commands);
    let mut found: Vec<_> = found.filter(|c| c.matches(&query)).collect();
    if let Some(first) = words.first() {
        found.sort_by_cached_key(|command| {
            let title = command.title.to_lowercase();
            let in_title = words.iter().all(|word| title.contains(word));
            (
                command.id.blocked(state).is_some(),
                !title.starts_with(first),
                !in_title,
            )
        });
    }
    found.iter().map(|command| command.id).collect()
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
    pub(super) field: Entity<TextField>,
    _watch: [Subscription; 2],
    /// These keep their places until somebody types.
    items: Vec<Id>,
    selected: Option<Id>,
    scroll: UniformListScrollHandle,
}

enum Line {
    Heading(Scope),
    Command(Id),
}

/// What Return does with the selected command.
fn intent(selected: Option<Id>, state: &State) -> Strip<Id> {
    match selected {
        None => Strip::nothing("No command matches. Return does nothing."),
        Some(id) => match id.blocked(state) {
            Some(reason) => Strip::nothing(id.refusal(reason)),
            None => Strip::does(vec![Word::Plain(id.says(state))], id),
        },
    }
}

/// The next command that can run, wrapping at both ends.
fn step(items: &[Id], from: Option<Id>, down: bool, state: &State) -> Option<Id> {
    let at = from.and_then(|from| items.iter().position(|&id| id == from));
    let count = items.len();
    let start = at.unwrap_or(if down { count.wrapping_sub(1) } else { 0 });
    let mut after = (1..=count).map(|i| {
        let i = if down { i } else { count - i };
        items[start.wrapping_add(i) % count]
    });
    after.find(|id| id.blocked(state).is_none()).or(from)
}

impl Explorer {
    pub(super) fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.busy || self.browser.current().is_none() {
            return;
        }
        if self.palette.take().is_none() {
            let (field, watch) = overlay::field(cx, Self::filter_palette);
            self.palette = Some(Palette {
                field,
                _watch: watch,
                items: Vec::new(),
                selected: None,
                scroll: UniformListScrollHandle::new(),
            });
            self.filter_palette(cx);
        }
        cx.notify();
    }

    /// The text changed. Start with the first command that can run.
    fn filter_palette(&mut self, cx: &mut Context<Self>) {
        let state = self.state(cx);
        if let Some(palette) = &mut self.palette {
            palette.items = matches(palette.field.read(cx).text(), &state);
            let ready = |id: &&Id| id.blocked(&state).is_none();
            let first = palette.items.iter().find(ready);
            palette.selected = first.or(palette.items.first()).copied();
            palette.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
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

    /// Close ⌘K and run the selected command. One that cannot run leaves it open,
    /// where the strip gives the reason.
    pub(super) fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.palette.as_ref().and_then(|palette| palette.selected);
        if let Some(id) = intent(selected, &self.state(cx)).action {
            self.palette = None;
            self.run(id, window, cx);
        }
        cx.notify();
    }

    pub(super) fn step_palette(&mut self, down: bool, cx: &mut Context<Self>) {
        let state = self.state(cx);
        if let Some(palette) = &mut self.palette {
            palette.selected = step(&palette.items, palette.selected, down, &state);
            let grouped = palette.grouped(cx);
            let lines = lines(&palette.items, grouped);
            let at = lines.iter().position(
                |line| matches!(line, Line::Command(id) if Some(*id) == palette.selected),
            );
            // Show the heading above the first command too.
            let at = at.map(|at| if grouped && at == 1 { 0 } else { at });
            palette
                .scroll
                .scroll_to_item(at.unwrap_or(0), ScrollStrategy::Center);
            cx.notify();
        }
    }
}

/// All commands come in groups. Matches are one list, with the best first.
fn lines(items: &[Id], grouped: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut group = None;
    for &id in items {
        let scope = id.command().scope;
        if grouped && group != Some(scope) {
            group = Some(scope);
            lines.push(Line::Heading(scope));
        }
        lines.push(Line::Command(id));
    }
    lines
}

impl Palette {
    fn grouped(&self, cx: &App) -> bool {
        self.field.read(cx).text().trim().is_empty()
    }

    pub(super) fn parts(&self, view: &Explorer, cx: &mut Context<Explorer>) -> Parts<Id> {
        let state = view.state(cx);
        let strip = intent(self.selected, &state);
        let look = look(cx);
        let lines = lines(&self.items, self.grouped(cx));
        let selected = self.selected;
        let list = if lines.is_empty() {
            toolbar::empty("No matching commands", "", look).into_any_element()
        } else {
            uniform_list(
                "commands",
                lines.len(),
                cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                    let lines = range.map(|i| match lines[i] {
                        Line::Heading(scope) => heading(scope, &state, look).into_any_element(),
                        Line::Command(id) => {
                            command_row(id, selected == Some(id), &state, look, cx)
                                .into_any_element()
                        }
                    });
                    lines.collect::<Vec<_>>()
                }),
            )
            .track_scroll(self.scroll.clone())
            .size_full()
            .into_any_element()
        };
        Parts {
            field: self.field.clone(),
            shape: Icon::Prompt,
            hint: "Type a command",
            note: String::new(),
            strip,
            more: None,
            rows: 12,
            list,
        }
    }
}

fn heading(scope: Scope, state: &State, look: Look) -> Div {
    let text = match scope {
        Scope::Item => match state.item_name() {
            Some(name) => format!("Selected: {name}"),
            None => "Selected item".into(),
        },
        Scope::Folder => "This folder".into(),
        Scope::Window => "Tabs, panes and text size".into(),
    };
    div()
        .h(overlay::row_height(look))
        .w_full()
        .flex()
        .items_end()
        .px_2()
        .pb(px(4.))
        .text_size(look.headers())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(look.text2))
        .child(div().min_w_0().truncate().child(text))
}

fn command_row(
    id: Id,
    on: bool,
    state: &State,
    look: Look,
    cx: &mut Context<Explorer>,
) -> impl IntoElement {
    let command = id.command();
    let reason = id.blocked(state);
    let quiet = rgb(if on { look.sel_text2 } else { look.text2 });
    overlay::row(command.title, on, look)
        .child(
            div()
                .flex_none()
                .when(reason.is_some(), |d| d.text_color(quiet))
                .child(command.title),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(look.columns())
                .text_color(quiet)
                .children(reason),
        )
        .child(
            div()
                .flex_none()
                .text_size(look.columns())
                .text_color(quiet)
                .child(command.shortcut()),
        )
        // Only a pointer that moves selects. Scrolling under one does not.
        .on_mouse_move(cx.listener(move |this, _, _, cx| {
            if let Some(palette) = this.palette.as_mut().filter(|p| p.selected != Some(id)) {
                palette.selected = Some(id);
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some(palette) = &mut this.palette {
                palette.selected = Some(id);
            }
            this.choose(window, cx);
        }))
}

/// The area around a list of rows.
pub(super) fn rows() -> Div {
    div()
        .flex_1()
        .min_h_0()
        .px(px(6.))
        .pt(px(2.))
        .overflow_hidden()
}

/// The strip above a preview.
pub(super) fn field_row(look: Look) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .px(px(6.))
        .h(px(36.))
        .bg(rgb(look.chrome))
        .border_b_1()
        .border_color(rgb(look.separator))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn palette_finds_commands_by_any_of_their_words() {
        let state = State::default();
        let ids = |query| matches(query, &state);
        assert_eq!(ids("TeRM"), [Id::Terminal]);
        assert_eq!(ids("stat git"), [Id::Git]);
        assert_eq!(ids("preview"), [Id::Preview]);
        assert_eq!(ids("default app"), [Id::Open]);
        assert_eq!(ids("delete"), [Id::Trash]);
        assert!(ids("no such action").is_empty());
        assert_eq!(ids("").len(), ALL.len() - 1);
        // A Japanese keyboard types a wide space between words.
        assert_eq!(ids("git\u{3000}status"), [Id::Git]);
    }

    #[test]
    fn commands_that_can_run_come_first() {
        let state = State::default();
        let found = matches("t", &state);
        let ready = |id: &&Id| id.blocked(&state).is_none();
        let first = found.iter().take_while(ready).count();
        assert!(first > 0 && first < found.len());
        assert_eq!(found.iter().filter(ready).count(), first);
        // Without text the groups stay together.
        let headings = lines(&matches("", &state), true);
        let headings = headings.iter().filter(|l| matches!(l, Line::Heading(_)));
        assert_eq!(headings.count(), 3);
    }

    #[test]
    fn the_strip_says_what_return_does_for_every_command() {
        for state in commands::samples() {
            for id in matches("", &state) {
                let strip = intent(Some(id), &state);
                match id.blocked(&state) {
                    None => {
                        assert_eq!(strip.action, Some(id));
                        assert_eq!(strip.text(), id.says(&state));
                    }
                    Some(reason) => {
                        assert_eq!(strip.action, None, "{id:?}");
                        assert_eq!(strip.text(), id.refusal(reason));
                    }
                }
            }
        }
        let nothing = intent(None, &State::default());
        assert_eq!(nothing.action, None);
    }

    #[test]
    fn arrows_skip_commands_that_cannot_run() {
        for state in commands::samples() {
            let items = matches("", &state);
            let ready = |id: &Id| id.blocked(&state).is_none();
            let expected: Vec<_> = items.iter().copied().filter(ready).collect();
            for down in [true, false] {
                let mut walked = Vec::new();
                let mut at = None;
                for _ in 0..expected.len() {
                    at = step(&items, at, down, &state);
                    walked.extend(at);
                }
                if !down {
                    walked.reverse();
                }
                assert_eq!(walked, expected);
                // One more step starts over.
                let again = step(&items, at, down, &state);
                assert_eq!(
                    again.as_ref(),
                    if down {
                        expected.first()
                    } else {
                        expected.last()
                    }
                );
            }
        }
        assert_eq!(step(&[], None, true, &State::default()), None);
        let blocked = [Id::Rename];
        let state = State::default();
        assert_eq!(
            step(&blocked, Some(Id::Rename), true, &state),
            Some(Id::Rename)
        );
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
