//! Go to Folder: a path, or a few letters of a folder that was opened before.
use super::{
    field::TextField,
    overlay::{self, Parts, Strip, Word},
    places::{self, Place},
    theme::Look,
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
}

/// What the strip needs to know besides the places.
#[derive(Clone, Copy, Default)]
struct About<'a> {
    text: &'a str,
    pending: bool,
    problem: Option<&'a str>,
    home: Option<&'a Path>,
}

fn intent(place: Option<&Place>, about: About) -> Strip<Visit> {
    if about.pending {
        return Strip::nothing("Still looking…");
    }
    let Some(place) = place else {
        return Strip::nothing(match about.problem {
            Some(problem) => problem,
            None if about.text.trim().is_empty() => "Type a path, such as ~/Projects.",
            None => "No folder you have opened matches. Type a path.",
        });
    };
    let short = |path: &Path| places::short(path, about.home);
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
        let home = std::env::home_dir();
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
            .spawn(async move { places::look_up(&typed, false, home.as_deref()) });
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

    fn show_places(&mut self, places: Vec<Place>, problem: Option<String>, cx: &mut Context<Self>) {
        if let Some(go) = &mut self.go {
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
            },
        )
    }

    pub(super) fn accept_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let action = self
            .go
            .as_ref()
            .and_then(|go| self.go_intent(go, cx).action);
        if let Some(visit) = action {
            self.close_overlay(cx);
            self.visit(visit, true, window, cx);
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
        let shape = if place.item {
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
        let end = match (place.opened.filter(|_| twin), number) {
            (Some(opened), _) => {
                let date = clock.say(opened.saturating_mul(1_000_000_000), true);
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
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(go) = this.go.as_mut().filter(|go| same(go, &path)) {
                        go.selected = Some(i);
                        this.accept_place(window, cx);
                    }
                })),
        )
    }

    pub(super) fn go_parts(&self, go: &Go, cx: &mut Context<Self>) -> Parts<Visit> {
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
        Parts {
            field: go.field.clone(),
            shape: Icon::Go,
            hint: "Folder name or path",
            note: String::new(),
            strip: self.go_intent(go, cx),
            more: None,
            rows: 10,
            list,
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
