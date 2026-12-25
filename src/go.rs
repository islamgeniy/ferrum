//! Go to Folder: a path, or a few letters of a folder that was opened before.
use super::{
    field::TextField,
    overlay::{self, Parts, Strip, Word},
    places::{self, Place},
    theme::Look,
    transfer::Transfer,
    *,
};
use gpui::{Div, Entity, Subscription, Task};

/// What Return does with a place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Visit {
    Open(PathBuf),
    /// Open the folder of an item and select it.
    Show(PathBuf),
}

pub(super) struct Go {
    pub(super) field: Entity<TextField>,
    _watch: [Subscription; 2],
    places: Vec<Place>,
    selected: Option<usize>,
    problem: Option<String>,
    /// A path is being looked up.
    find: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    /// The folder is for a copy or a move, and not to be opened.
    transfer: Option<Transfer>,
    /// Return went down on the highlighted place and is not up yet.
    pub(super) armed: bool,
}

/// What the strip needs to know besides the places.
#[derive(Clone, Copy, Default)]
struct About<'a> {
    text: &'a str,
    pending: bool,
    problem: Option<&'a str>,
    home: Option<&'a Path>,
    /// "copy" or "move", if that is what the folder is for.
    transfer: Option<&'a str>,
    /// There are places to pick from.
    any: bool,
}

fn intent(place: Option<&Place>, about: About) -> Strip<Visit> {
    if about.pending {
        return Strip::nothing("Still looking…");
    }
    let Some(place) = place else {
        return Strip::nothing(match about.problem {
            Some(problem) => problem,
            None if about.any => "Pick a folder below, or type one.",
            None if about.text.trim().is_empty() => "Type a path, such as ~/Projects.",
            None => "No folder you have opened matches. Type a path.",
        });
    };
    let short = |path: &Path| places::short(path, about.home);
    if place.offline {
        let name = commands::folder_name(&place.path);
        return Strip::nothing(format!("{name} is not connected."));
    }
    if let Some(verb) = about.transfer {
        return Strip::does(
            vec![
                Word::Plain(format!("Review the {verb} to ")),
                Word::Name(short(&place.path)),
            ],
            Visit::Open(place.path.clone()),
        );
    }
    if place.item {
        let folder = place.path.parent().map(short).unwrap_or_default();
        return Strip::does(
            vec![
                Word::Plain("Show ".into()),
                Word::Name(commands::folder_name(&place.path)),
                Word::Plain(format!(" in {folder}")),
            ],
            Visit::Show(place.path.clone()),
        );
    }
    let to = if place.nearest {
        "Not found. Go to "
    } else {
        "Go to "
    };
    Strip::does(
        vec![Word::Plain(to.into()), Word::Name(short(&place.path))],
        Visit::Open(place.path.clone()),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Line {
    Heading(String),
    Place(usize),
}

fn lines(places: &[Place]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut section = None;
    for (i, place) in places.iter().enumerate() {
        if section != Some(&place.section) {
            section = Some(&place.section);
            lines.push(Line::Heading(place.section.clone()));
        }
        lines.push(Line::Place(i));
    }
    lines
}

pub(super) fn heading(text: String, look: Look) -> Div {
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

impl Explorer {
    pub(super) fn open_go(&mut self, cx: &mut Context<Self>) {
        self.open_places(None, cx);
    }

    /// The first step of a copy or a move.
    pub(super) fn open_chooser(&mut self, transfer: Transfer, text: &str, cx: &mut Context<Self>) {
        self.close_overlay(cx);
        self.open_places(Some(transfer), cx);
        if let Some(go) = self.go.as_ref().filter(|_| !text.is_empty()) {
            let field = go.field.clone();
            field.update(cx, |field, cx| field.set_text(text, cx));
        }
    }

    /// What the chosen folder is for, in the first step of a copy or a move.
    pub(super) fn choosing(&self) -> Option<&Transfer> {
        self.go.as_ref()?.transfer.as_ref()
    }

    fn open_places(&mut self, transfer: Option<Transfer>, cx: &mut Context<Self>) {
        let (field, watch) = overlay::field(cx, Self::find_places);
        self.error = None;
        self.notice = None;
        self.go = Some(Go {
            field,
            _watch: watch,
            places: Vec::new(),
            selected: None,
            problem: None,
            find: None,
            scroll: UniformListScrollHandle::new(),
            transfer,
            armed: false,
        });
        self.find_places(cx);
        cx.notify();
    }

    /// The text changed.
    fn find_places(&mut self, cx: &mut Context<Self>) {
        let Some(go) = &self.go else {
            return;
        };
        let text = go.field.read(cx).text().to_owned();
        let choosing = go.transfer.is_some();
        let home = std::env::home_dir();
        if choosing && text.trim().is_empty() {
            let places = self.destinations(cx);
            // Only the other pane is a guess good enough to start with.
            let first = self.beside.is_some() && !places.is_empty();
            self.show_places(places, None, cx);
            if let Some(go) = self.go.as_mut().filter(|_| !first) {
                go.selected = None;
            }
            return;
        }
        let Some(typed) = places::typed(&text, home.as_deref()) else {
            let saved = state::get(cx);
            let here = self.path().to_owned();
            let found = places::known(
                &text,
                &saved.folders,
                saved.pinned(),
                &here,
                home.as_deref(),
            );
            return self.show_places(found, None, cx);
        };
        // The folder may be on a slow volume.
        let worker = cx
            .background_executor()
            .spawn(async move { places::look_up(&typed, choosing, home.as_deref()) });
        let find = cx.spawn(async move |view, cx| {
            let found = worker.await;
            let _ = view.update(cx, |this, cx| {
                this.show_places(found.places, found.problem, cx)
            });
        });
        if let Some(go) = &mut self.go {
            go.find = Some(find);
        }
    }

    /// Where people usually copy to: the other pane, pinned folders, and those
    /// that were used last.
    fn destinations(&self, cx: &App) -> Vec<Place> {
        let saved = state::get(cx);
        let groups = [
            ("Other pane", self.beside.as_slice()),
            ("Pinned", saved.pinned()),
            ("Recent", saved.recent.as_slice()),
        ];
        let mut found: Vec<Place> = Vec::new();
        for (section, folders) in groups {
            for folder in folders {
                let known = found.iter().any(|place| place.path == *folder);
                if folder != self.path() && !known {
                    found.push(Place::folder(folder.clone(), section));
                }
            }
        }
        found
    }

    fn show_places(
        &mut self,
        mut places: Vec<Place>,
        problem: Option<String>,
        cx: &mut Context<Self>,
    ) {
        for place in &mut places {
            place.offline = volumes::offline(&place.path, cx);
        }
        if let Some(go) = &mut self.go {
            go.armed = false;
            go.selected = (!places.is_empty()).then_some(0);
            go.places = places;
            go.problem = problem;
            go.find = None;
            go.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    fn go_intent(&self, go: &Go, cx: &App) -> Strip<Visit> {
        let home = std::env::home_dir();
        let place = go.selected.and_then(|row| go.places.get(row));
        intent(
            place,
            About {
                text: go.field.read(cx).text(),
                pending: go.find.is_some(),
                problem: go.problem.as_deref(),
                home: home.as_deref(),
                transfer: go.transfer.as_ref().map(
                    |transfer| {
                        if transfer.moves {
                            "move"
                        } else {
                            "copy"
                        }
                    },
                ),
                any: !go.places.is_empty(),
            },
        )
    }

    /// Return went down in the first step.
    pub(super) fn arm_place(&mut self, cx: &mut Context<Self>) {
        let ready = self
            .go
            .as_ref()
            .map(|go| self.go_intent(go, cx).action.is_some());
        if let Some(go) = &mut self.go {
            go.armed = ready == Some(true);
        }
    }

    /// Return is up again. Show the second step.
    pub(super) fn review_armed(&mut self, cx: &mut Context<Self>) {
        if self.go.as_ref().is_some_and(|go| go.armed) {
            self.review_place(cx);
        }
    }

    fn review_place(&mut self, cx: &mut Context<Self>) {
        let Some(go) = &self.go else {
            return;
        };
        let folder = match self.go_intent(go, cx).action {
            Some(Visit::Open(folder)) => folder,
            _ => return,
        };
        let text = go.field.read(cx).text().to_owned();
        if let Some(transfer) = go.transfer.clone() {
            self.confirm(transfer, folder, text, cx);
        }
    }

    /// Choose the folder with the panel of macOS.
    fn browse(&mut self, cx: &mut Context<Self>) {
        let Some(transfer) = self.choosing().cloned() else {
            return;
        };
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = picker.await else {
                return;
            };
            let _ = view.update(cx, |this, cx| {
                // The first step may have been closed in the meantime.
                let same = this.choosing() == Some(&transfer);
                if let Some(folder) = paths.into_iter().next().filter(|_| same) {
                    this.confirm(transfer, folder, String::new(), cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn accept_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing().is_some() {
            return self.review_place(cx);
        }
        let action = self
            .go
            .as_ref()
            .and_then(|go| self.go_intent(go, cx).action);
        if let Some(visit) = action {
            self.close_overlay(cx);
            self.visit(visit, true, window, cx);
        }
    }

    /// Open the highlighted place in the other pane. In the first step of a copy
    /// this only looks there. Nothing is copied.
    pub(super) fn open_place_beside(&mut self, cx: &mut Context<Self>) {
        let action = self
            .go
            .as_ref()
            .and_then(|go| self.go_intent(go, cx).action);
        if let Some(visit) = action {
            self.close_overlay(cx);
            cx.emit(Ask::Beside(visit));
        }
    }

    /// Put the whole path of the highlighted place into the field.
    pub(super) fn complete_place(&mut self, cx: &mut Context<Self>) {
        let Some(go) = &self.go else {
            return;
        };
        let place = go.selected.and_then(|row| go.places.get(row));
        let Some(place) = place.filter(|_| go.find.is_none()) else {
            return;
        };
        let home = std::env::home_dir();
        let mut text = places::short(&place.path, home.as_deref());
        if !place.item && !text.ends_with('/') {
            text.push('/');
        }
        let field = go.field.clone();
        field.update(cx, |field, cx| field.set_text(&text, cx));
    }

    pub(super) fn step_place(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(go) = &mut self.go else {
            return;
        };
        let Some(last) = go.places.len().checked_sub(1) else {
            return;
        };
        let row = match go.selected {
            None => 0,
            Some(row) if down => (row + 1).min(last),
            Some(row) => row.saturating_sub(1),
        };
        go.selected = Some(row);
        let line = lines(&go.places)
            .iter()
            .position(|line| *line == Line::Place(row));
        // The first place brings its heading along.
        let line = line.filter(|_| row > 0).unwrap_or(0);
        go.scroll.scroll_to_item(line, ScrollStrategy::Center);
        cx.notify();
    }

    fn place_row(
        &self,
        go: &Go,
        i: usize,
        clock: &Clock,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let look = look(cx);
        let place = go.places.get(i)?;
        let on = go.selected == Some(i);
        let home = std::env::home_dir();
        let name = commands::folder_name(&place.path);
        let shape = if place.offline {
            Icon::DiskOff
        } else if place.item {
            let name = place.path.file_name().unwrap_or_default();
            icons::for_entry(commands::Kind::File, name)
        } else {
            Icon::Folder
        };
        let color = match (on, shape) {
            (true, _) => look.sel_text,
            (_, Icon::Folder) => look.folder,
            _ => look.text2,
        };
        let quiet = if on { look.sel_text2 } else { look.text2 };
        // Two folders with the same name are easier to tell apart by their dates.
        let twin = go
            .places
            .iter()
            .enumerate()
            .any(|(other, place)| other != i && commands::folder_name(&place.path) == name);
        let pins = state::get(cx).pinned();
        let number = pins.iter().take(9).position(|pin| *pin == place.path);
        let number = number.filter(|_| go.transfer.is_none());
        let end = match (place.opened.filter(|_| twin), number) {
            _ if place.offline => "Offline".into(),
            (Some(opened), _) => {
                let date = clock.mention(opened.saturating_mul(1_000_000_000), true);
                format!("Opened {date}")
            }
            (None, Some(number)) => format!("⌘{}", number + 1),
            _ => String::new(),
        };
        let normal = FontWeight::NORMAL;
        let end_width = toolbar::width(&end, look.columns(), normal, window);
        let taken = px(2. + 12. + 16. + look.icon() + 3. * 8.) + end_width;
        let room = overlay::width(look, window) - taken;
        let name = toolbar::fit(&name, room * 0.62, look.names(), normal, window);
        let left = room - toolbar::width(&name, look.names(), normal, window) - px(1.);
        let parent = place.path.parent();
        let parent = parent.map(|parent| places::short(parent, home.as_deref()));
        let parent = toolbar::fit(
            &parent.unwrap_or_default(),
            left,
            look.columns(),
            normal,
            window,
        );
        let path = place.path.clone();
        let pointed = path.clone();
        // The rows may have changed since they were drawn.
        let same = move |go: &Go, path: &Path| {
            go.find.is_none() && go.places.get(i).is_some_and(|place| place.path == path)
        };
        Some(
            overlay::row(("place", i), on, look)
                .child(icon(shape, look.icon(), color))
                .child(div().flex_none().child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_size(look.columns())
                        .text_color(rgb(quiet))
                        .child(parent),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(look.columns())
                        .text_color(rgb(quiet))
                        .child(end),
                )
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    let go = this.go.as_mut().filter(|go| same(go, &pointed));
                    if let Some(go) = go.filter(|go| go.selected != Some(i)) {
                        go.selected = Some(i);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    let go = this.go.as_mut().filter(|go| same(go, &path));
                    if let Some(go) = go.filter(|_| event.click_count() == 1) {
                        go.selected = Some(i);
                        if event.modifiers().alt {
                            return this.open_place_beside(cx);
                        }
                        this.accept_place(window, cx);
                    }
                })),
        )
    }

    pub(super) fn go_parts(
        &self,
        go: &Go,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Parts<Visit> {
        let look = look(cx);
        let lines = lines(&go.places);
        let list = if lines.is_empty() {
            let (title, note) = if go.find.is_some() || go.problem.is_some() {
                ("", "")
            } else {
                (
                    "Folders you open are remembered on this Mac",
                    "Paste or type a path to go anywhere.",
                )
            };
            toolbar::empty(title, note, look).into_any_element()
        } else {
            uniform_list(
                "places",
                lines.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                    let Some(go) = &this.go else {
                        return Vec::new();
                    };
                    let clock = Clock::now();
                    let rows = range.filter_map(|line| match lines.get(line)? {
                        Line::Heading(text) => Some(heading(text.clone(), look).into_any_element()),
                        Line::Place(i) => {
                            let row = this.place_row(go, *i, &clock, window, cx)?;
                            Some(row.into_any_element())
                        }
                    });
                    rows.collect()
                }),
            )
            .track_scroll(go.scroll.clone())
            .size_full()
            .into_any_element()
        };
        let strip = self.go_intent(go, cx);
        let frame = go.transfer.as_ref().map(|transfer| {
            let words = [
                Word::Plain(format!("{} ", transfer.verb())),
                Word::Name(transfer.name()),
                Word::Plain(" to…".into()),
            ];
            let width = overlay::width(look, window);
            let review = if transfer.moves {
                "Review Move ↩"
            } else {
                "Review Copy ↩"
            };
            let ready = strip.action.is_some();
            let footer = overlay::footer(look)
                .child(
                    button("browse", "Browse…", look)
                        .on_click(cx.listener(|this, _, _, cx| this.browse(cx))),
                )
                .child(div().flex_1())
                .child(
                    overlay::primary("review", review, ready, look)
                        .on_click(cx.listener(|this, _, _, cx| this.review_place(cx))),
                );
            (
                overlay::title(&words, "Step 1 of 2", width, look, window).into_any_element(),
                footer.into_any_element(),
            )
        });
        Parts {
            field: go.field.clone(),
            shape: Icon::Go,
            hint: "Folder name or path",
            note: String::new(),
            strip,
            more: vec![match &go.transfer {
                None => "⌥↩ Other pane",
                Some(transfer) if transfer.moves => "⌥↩ Open, don’t move",
                Some(_) => "⌥↩ Open, don’t copy",
            }],
            rows: if frame.is_some() { 7 } else { 10 },
            list,
            frame,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_says_where_return_goes() {
        let home = Path::new("/Users/me");
        let about = About {
            text: "work",
            home: Some(home),
            ..About::default()
        };
        let folder = Place::folder("/Users/me/Work".into(), "x");
        let item = Place {
            item: true,
            ..Place::folder("/Users/me/Work/a.txt".into(), "x")
        };
        let nearest = Place {
            nearest: true,
            ..Place::folder("/".into(), "x")
        };
        for (place, text, visit) in [
            (&folder, "Go to ~/Work", Visit::Open(folder.path.clone())),
            (
                &item,
                "Show a.txt in ~/Work",
                Visit::Show(item.path.clone()),
            ),
            (&nearest, "Not found. Go to /", Visit::Open("/".into())),
        ] {
            let strip = intent(Some(place), about);
            assert_eq!((strip.text().as_str(), strip.action), (text, Some(visit)));
        }
        // The same place, when it is for a copy.
        let copy = About {
            transfer: Some("copy"),
            ..about
        };
        assert_eq!(
            intent(Some(&folder), copy).text(),
            "Review the copy to ~/Work"
        );
        let any = About {
            text: "",
            any: true,
            ..copy
        };
        assert!(intent(None, any).text().contains("Pick a folder"));
        let offline = Place {
            offline: true,
            ..folder.clone()
        };
        for about in [about, copy] {
            assert_eq!(intent(Some(&offline), about).action, None);
        }
        // Old places must not count while a new path is looked up.
        let pending = About {
            pending: true,
            ..about
        };
        assert_eq!(intent(Some(&folder), pending).action, None);
        let denied = About {
            problem: Some("No access to ~/Work."),
            ..about
        };
        assert_eq!(intent(None, denied).text(), "No access to ~/Work.");
        assert!(intent(None, about).text().contains("Type a path"));
    }

    #[test]
    fn each_section_has_one_heading() {
        let place = |path: &str, section: &str| Place::folder(path.into(), section);
        let places = [place("/a", "One"), place("/b", "Two"), place("/c", "Two")];
        assert_eq!(
            lines(&places),
            [
                Line::Heading("One".into()),
                Line::Place(0),
                Line::Heading("Two".into()),
                Line::Place(1),
                Line::Place(2),
            ]
        );
        assert!(lines(&[]).is_empty());
    }
}
