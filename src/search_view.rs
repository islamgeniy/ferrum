//! Search over the list. The worker in `search` finds names. This keeps the rows
//! steady while files change, and shows them.
use super::{
    field::TextField,
    overlay::{self, Parts, Strip, Word},
    search::{self, Dated, Hit, Query, Results, Since},
    *,
};
use ferrum::{kinds::Group, FileKind};
use gpui::{anchored, deferred, AnyElement, Entity, Point, Subscription, Task};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::Sender,
};

/// The rows and the highlighted one.
#[derive(Default)]
struct Found {
    hits: Vec<Hit>,
    selected: Option<usize>,
    /// The highlighted item disappeared from this row. Nothing is highlighted
    /// until somebody picks another one.
    gone: Option<usize>,
}

impl Found {
    /// Results for new text start at the top.
    fn new(hits: Vec<Hit>) -> Self {
        Self {
            selected: (!hits.is_empty()).then_some(0),
            hits,
            gone: None,
        }
    }

    /// The files changed. Rows that are still there keep their order, and new
    /// ones go below them. The highlight stays on its item.
    fn update(&mut self, hits: Vec<Hit>) {
        if self.hits.is_empty() && self.gone.is_none() {
            *self = Self::new(hits);
            return;
        }
        let known: HashSet<&Path> = self.hits.iter().map(|hit| hit.path.as_path()).collect();
        let (kept, new): (Vec<_>, Vec<_>) = hits
            .into_iter()
            .partition(|hit| known.contains(hit.path.as_path()));
        let mut kept: HashMap<_, _> = kept.into_iter().map(|h| (h.path.clone(), h)).collect();
        let old = std::mem::take(&mut self.hits);
        let was = self.selected.take();
        for (row, hit) in old.into_iter().enumerate() {
            let hit = kept.remove(&hit.path);
            if was == Some(row) {
                match hit {
                    Some(_) => self.selected = Some(self.hits.len()),
                    None => self.gone = Some(self.hits.len()),
                }
            }
            self.hits.extend(hit);
        }
        self.hits.extend(new);
    }

    fn step(&mut self, down: bool) {
        let Some(last) = self.hits.len().checked_sub(1) else {
            return;
        };
        let next = match (self.selected, self.gone) {
            (Some(row), _) if down => row + 1,
            (Some(row), _) => row.saturating_sub(1),
            // The row below took the place of the one that is gone.
            (None, Some(row)) if down => row,
            (None, Some(row)) => row.saturating_sub(1),
            (None, None) => 0,
        };
        self.select(next.min(last));
    }

    fn select(&mut self, row: usize) {
        self.selected = Some(row);
        self.gone = None;
    }

    fn highlighted(&self) -> Option<&Hit> {
        self.hits.get(self.selected?)
    }
}

/// The item that Return shows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    path: PathBuf,
    inode: u64,
}

/// What the strip needs to know besides the rows.
#[derive(Clone, Copy, Default)]
struct About<'a> {
    query: &'a str,
    /// The folder that is searched.
    folder: &'a str,
    pending: bool,
    failed: bool,
    /// The folder of a result is being opened.
    opening: bool,
    hidden: bool,
    everywhere: bool,
    /// Only one kind or recent items are wanted, so there is an answer without a
    /// name too.
    filtered: bool,
}

/// Where an item is, seen from the folder that is searched.
fn location(path: &Path) -> Option<String> {
    let parent = path.parent()?;
    if path.is_absolute() {
        return Some(places::short(parent, std::env::home_dir().as_deref()));
    }
    (!parent.as_os_str().is_empty()).then(|| display(parent.as_os_str()))
}

/// What Return does with the highlighted row.
fn intent(found: &Found, about: About) -> Strip<Target> {
    if about.opening {
        return Strip::nothing("Opening the folder…");
    }
    if about.query.is_empty() && !about.filtered {
        return Strip::nothing("Type part of a name, or an ending like .pdf");
    }
    if about.failed {
        return Strip::nothing("Search is not available. Return does nothing.");
    }
    if about.pending {
        return Strip::nothing("Still looking…");
    }
    if let Some(hit) = found.highlighted() {
        let name = hit.path.file_name().unwrap_or_default();
        let folder = location(&hit.path).unwrap_or_else(|| about.folder.into());
        return Strip::does(
            vec![
                Word::Plain("Show ".into()),
                Word::Name(display(name)),
                Word::Plain(format!(" in {folder}")),
            ],
            Target {
                path: hit.path.clone(),
                inode: hit.inode,
            },
        );
    }
    Strip::nothing(match found.gone {
        Some(_) if found.hits.is_empty() => "That result is gone. Nothing else matches.",
        Some(_) => "That result is gone. Press ↓ to pick another.",
        None if about.everywhere => {
            "Nothing matches. Hidden files and folders of apps were not searched."
        }
        None if about.hidden => "No name matches.",
        None => "No name matches. Hidden files were not searched.",
    })
}

pub(super) struct Search {
    pub(super) field: Entity<TextField>,
    _watch: [Subscription; 2],
    /// Everything that is asked for besides the text.
    query: Query,
    menu: Option<(Menu, Point<Pixels>)>,
    cut: bool,
    /// The disk is still being read, so more may follow.
    reading: bool,
    requests: Sender<Query>,
    // Dropping the tab or leaving search disconnects both worker channels.
    _listener: Task<()>,
    found: Found,
    indexed: usize,
    skipped: usize,
    pending: bool,
    failed: bool,
    scroll: UniformListScrollHandle,
}

/// The menus below the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Kind,
    Date,
}

const DATES: [(Dated, &str); 3] = [
    (Dated::Modified, "Date modified"),
    (Dated::Created, "Date created"),
    (Dated::Added, "Date added"),
];
const TIMES: [(Option<Since>, &str); 5] = [
    (None, "Any time"),
    (Some(Since::Today), "Today"),
    (Some(Since::Week), "Last 7 days"),
    (Some(Since::Month), "Last 30 days"),
    (Some(Since::Year), "Last 12 months"),
];

impl Search {
    /// All of it, with the text as it is now.
    fn asks(&self, cx: &App) -> Query {
        Query {
            text: self.field.read(cx).text().trim().to_owned(),
            ..self.query.clone()
        }
    }

    /// Something about the results that the strip does not say.
    pub(super) fn status(&self) -> Option<String> {
        if self.pending || self.indexed == 0 {
            return None;
        }
        if self.query.everywhere {
            if self.reading {
                return Some("Reading the disk. More results may follow.".into());
            }
            return Some(if self.cut {
                format!("The first {} matches", bar::grouped(self.indexed))
            } else {
                format!("{} searched on this Mac", bar::items(self.indexed))
            });
        }
        let mut text = format!("{} searched", bar::items(self.indexed));
        match self.skipped {
            0 => {}
            1 => text += "  ·  1 folder could not be read",
            n => text += &format!("  ·  {n} folders could not be read"),
        }
        Some(text)
    }

    fn accept(&mut self, results: Results) {
        self.indexed = results.indexed;
        self.skipped = results.skipped;
        self.cut = results.cut;
        self.reading = results.reading;
        if std::mem::take(&mut self.pending) {
            self.found = Found::new(results.hits);
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        } else {
            self.found.update(results.hits);
        }
    }
}

fn kind(hit: &Hit) -> commands::Kind {
    match hit.kind {
        FileKind::Directory if hit.package => commands::Kind::Package,
        FileKind::Directory => commands::Kind::Folder,
        FileKind::Symlink => commands::Kind::Link,
        FileKind::File => commands::Kind::File,
        FileKind::Other => commands::Kind::Other,
    }
}

impl Explorer {
    pub(super) fn start_search(&mut self, everywhere: bool, cx: &mut Context<Self>) {
        if self.loading || self.busy || self.search.is_some() {
            return;
        }
        let Some(folder) = self.browser.current() else {
            return;
        };
        let (updates, inbox) = async_channel::bounded(1);
        let requests = match search::start(
            folder.path().into(),
            folder.directory_id,
            folder.hidden(),
            search::INTERVAL,
            updates,
        ) {
            Ok(send) => send,
            Err(error) => {
                self.error = Some(format!("Could not start search · {error}"));
                cx.notify();
                return;
            }
        };
        let listener = cx.spawn(async move |view, cx| {
            while let Ok((query, result)) = inbox.recv().await {
                if view
                    .update(cx, |this, cx| {
                        let Some(search) = &mut this.search else {
                            return;
                        };
                        if search.asks(cx) != query {
                            return;
                        }
                        search.failed = result.is_err();
                        match result {
                            Ok(results) => {
                                search.accept(results);
                                this.error = None;
                            }
                            Err(error) => {
                                search.accept(Results::default());
                                this.error = Some(recovery::describe("Search unavailable", &error));
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let (field, watch) = overlay::field(cx, Self::search_for);
        self.error = None;
        self.notice = None;
        self.search = Some(Search {
            field,
            _watch: watch,
            query: Query {
                everywhere,
                ..Query::default()
            },
            menu: None,
            cut: false,
            reading: false,
            requests,
            _listener: listener,
            found: Found::default(),
            indexed: 0,
            skipped: 0,
            pending: false,
            failed: false,
            scroll: UniformListScrollHandle::new(),
        });
        cx.notify();
    }

    /// The text changed.
    fn search_for(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let query = search.asks(cx);
        self.error = None;
        search.found = Found::default();
        search.failed = false;
        search.pending = !query.is_empty();
        if search.requests.send(query).is_err() {
            search.pending = false;
            search.failed = true;
            self.error = Some("Search stopped. Close and reopen search.".into());
        }
    }

    /// Search the whole Mac, or only the folder on screen.
    pub(super) fn search_everywhere(&mut self, everywhere: bool, cx: &mut Context<Self>) {
        self.narrow_search(cx, |query| query.everywhere = everywhere);
    }

    /// Change what is asked for besides the text.
    fn narrow_search(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Query)) {
        if let Some(search) = &mut self.search {
            let before = search.query.clone();
            change(&mut search.query);
            if search.query != before {
                self.search_for(cx);
            }
            cx.notify();
        }
    }

    /// Close the menu below the field. False if there was none.
    pub(super) fn close_search_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let menu = self.search.as_mut().and_then(|search| search.menu.take());
        if menu.is_some() {
            cx.notify();
        }
        menu.is_some()
    }

    fn search_intent(&self, search: &Search, cx: &App) -> Strip<Target> {
        let folder = commands::folder_name(self.path());
        intent(
            &search.found,
            About {
                query: search.field.read(cx).text().trim(),
                everywhere: search.query.everywhere,
                filtered: search.query.group.is_some() || search.query.since.is_some(),
                folder: &folder,
                pending: search.pending,
                failed: search.failed,
                opening: self.loading,
                hidden: self.browser.current().is_some_and(Browser::hidden),
            },
        )
    }

    pub(super) fn reveal_result(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &self.search else {
            return;
        };
        let Some(target) = self.search_intent(search, cx).action else {
            return;
        };
        if target.path.is_absolute() {
            return self.visit(go::Visit::Show(target.path), false, cx);
        }
        match self.browser.reveal(&target.path, target.inode) {
            Ok(()) => {
                self.error = None;
                self.reveal = Some(self.path().join(&target.path));
                self.start_loading(cx);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Show the highlighted item in the other pane.
    pub(super) fn show_result_beside(&mut self, cx: &mut Context<Self>) {
        let target = self.search.as_ref();
        let target = target.and_then(|search| self.search_intent(search, cx).action);
        if let Some(target) = target {
            let path = self.path().join(target.path);
            self.close_overlay(cx);
            cx.emit(Ask::Beside(go::Visit::Show(path)));
        }
    }

    /// Open the highlighted file in its default app.
    pub(super) fn open_result(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &self.search else {
            return;
        };
        let opens = self.search_intent(search, cx).action.is_some();
        let Some(hit) = search.found.highlighted().filter(|_| opens) else {
            return;
        };
        if hit.kind.is_file() || hit.package {
            let (path, inode) = (self.path().join(&hit.path), hit.inode);
            self.close_overlay(cx);
            self.open_item(path, None, inode, cx);
        }
    }

    pub(super) fn step_search(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(search) = &mut self.search {
            search.found.step(down);
            if let Some(row) = search.found.selected {
                search.scroll.scroll_to_item(row, ScrollStrategy::Center);
            }
            cx.notify();
        }
    }

    fn hit_row(
        hit: &Hit,
        i: usize,
        on: bool,
        dated: Dated,
        clock: &Clock,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const DATE: f32 = 72.;
        const SIZE: f32 = 66.;
        const KIND: f32 = 96.;
        let look = look(cx);
        let width = overlay::wide(look, window);
        // In a narrow window the name and the folder need all of the room.
        let more = width >= look.wide(620.);
        let file_name = hit.path.file_name().unwrap_or_default();
        let shape = icons::for_entry(kind(hit), file_name);
        let quiet = if on { look.sel_text2 } else { look.text2 };
        // Margins, the icon, the date and the space between them.
        let facts = DATE + if more { SIZE + KIND } else { 0. };
        let gaps = if more { 5. } else { 3. };
        let taken = px(2. + 12. + 16. + look.icon() + gaps * 8.) + look.wide(facts);
        let room = width - taken;
        let normal = FontWeight::NORMAL;
        let name = toolbar::fit(
            &display(file_name),
            room * 0.62,
            look.names(),
            normal,
            window,
        );
        let left = room - toolbar::width(&name, look.names(), normal, window) - px(1.);
        let folder = location(&hit.path).unwrap_or_else(|| "This folder".into());
        let folder = toolbar::fit(&folder, left, look.columns(), normal, window);
        let date = match dated {
            Dated::Modified => hit.modified,
            Dated::Created => hit.created,
            Dated::Added => hit.added,
        };
        let date = date.map(|time| clock.say(time, true));
        let label = ferrum::kinds::describe(hit.kind, hit.package, file_name).into_owned();
        let size = hit.size.map(columns::bytes).unwrap_or_default();
        let fact = |width: f32| {
            div()
                .flex_none()
                .w(look.wide(width))
                .truncate()
                .text_size(look.columns())
                .text_color(rgb(quiet))
        };
        let target = hit.path.clone();
        let pointed = target.clone();
        // The rows may have moved since they were drawn.
        let row = move |search: &Search, path: &Path| {
            let hit = search.found.hits.get(i);
            hit.is_some_and(|hit| hit.path == path).then_some(i)
        };
        overlay::row(("hit", i), on, look)
            .child(icons::in_row(shape, on, look))
            .child(div().flex_none().child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(look.columns())
                    .text_color(rgb(quiet))
                    .child(folder),
            )
            .when(more, |d| {
                d.child(fact(KIND).child(label))
                    .child(fact(SIZE).text_right().child(size))
            })
            .child(fact(DATE).text_right().children(date))
            // Only a pointer that moves selects. Scrolling under one does not.
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if let Some(search) = &mut this.search {
                    if let Some(row) = row(search, &pointed) {
                        if search.found.selected != Some(row) {
                            search.found.select(row);
                            cx.notify();
                        }
                    }
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if let Some(search) = &mut this.search {
                    if let Some(row) = row(search, &target) {
                        search.found.select(row);
                        if event.modifiers().alt {
                            return this.show_result_beside(cx);
                        }
                        this.reveal_result(cx);
                    }
                }
            }))
    }

    pub(super) fn search_parts(
        &self,
        search: &Search,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Parts<impl Sized + use<>> {
        let look = look(cx);
        let count = search.found.hits.len();
        let strip = self.search_intent(search, cx);
        let folder = commands::folder_name(self.path());
        let empty = search.asks(cx).is_empty();
        let filters = self.search_filters(search, window, cx);
        let everywhere = search.query.everywhere;
        let opens = |hit: &Hit| hit.kind.is_file() || hit.package;
        let more = search.found.highlighted().filter(|hit| opens(hit));
        let list = if count == 0 {
            let (title, note) = if empty {
                let note = "Type part of a name, or .pdf to see only PDFs. You can also pick a kind or a date.";
                ("Search by name, type or date", note)
            } else if search.pending || search.failed {
                ("", "")
            } else {
                ("Nothing matches", "")
            };
            toolbar::empty(title, note, look).into_any_element()
        } else {
            uniform_list(
                "search-hits",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                    let Some(search) = &this.search else {
                        return Vec::new();
                    };
                    let clock = Clock::now();
                    let rows = range.filter_map(|i| Some((i, search.found.hits.get(i)?)));
                    rows.map(|(i, hit)| {
                        let on = search.found.selected == Some(i);
                        let dated = search.query.dated;
                        Self::hit_row(hit, i, on, dated, &clock, window, cx)
                    })
                    .collect::<Vec<_>>()
                }),
            )
            .track_scroll(search.scroll.clone())
            .size_full()
            .into_any_element()
        };
        Parts {
            field: search.field.clone(),
            shape: Icon::Search,
            hint: "Search files and folders",
            note: match (empty || search.pending || search.failed, everywhere) {
                (true, _) if search.pending => "Searching…".into(),
                (true, true) => "On this Mac".into(),
                (true, false) => format!("In {folder}"),
                (false, true) => format!("{} on this Mac", bar::grouped(count)),
                (false, false) => format!("{} in {folder}", bar::grouped(count)),
            },
            strip,
            more: std::iter::once("⌥↩ Other pane")
                .chain(more.map(|_| "⌘O Open"))
                .collect(),
            rows: 10,
            list,
            frame: None,
            filters: Some(filters),
        }
    }
}

impl Explorer {
    /// Where to search, and what kind and how recent the items have to be.
    fn search_filters(
        &self,
        search: &Search,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let query = &search.query;
        let chip = |id: &'static str, text: String, on: bool| {
            div()
                .id(id)
                .flex_none()
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(9.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(if on { look.accent } else { look.border }))
                .bg(rgb(if on { look.tint } else { look.list }))
                .text_color(rgb(if on { look.accent } else { look.text }))
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .hover(|s| s.border_color(rgb(look.accent)))
                .child(text)
        };
        let here = commands::folder_name(self.path());
        let here = toolbar::fit(&here, px(150.), px(12.), FontWeight::SEMIBOLD, window);
        let place = |id, text: String, everywhere: bool, cx: &mut Context<Self>| {
            chip(id, text, query.everywhere == everywhere)
                .on_click(cx.listener(move |this, _, _, cx| this.search_everywhere(everywhere, cx)))
        };
        let opens = |id, text: String, on: bool, menu: Menu, cx: &mut Context<Self>| {
            chip(id, format!("{text} ▾"), on).on_click(cx.listener(
                move |this, event: &ClickEvent, _, cx| {
                    if let Some(search) = &mut this.search {
                        search.menu = Some((menu, event.position()));
                        cx.notify();
                    }
                },
            ))
        };
        let kind = query.group.map_or("Any kind", Group::title);
        let date = match query.since {
            None => "Any date".to_owned(),
            since => {
                let time = TIMES.iter().find(|(other, _)| *other == since);
                let date = DATES.iter().find(|(dated, _)| *dated == query.dated);
                let date = date.map_or("", |(_, title)| title.trim_start_matches("Date "));
                format!("{}, {date}", time.map_or("", |(_, title)| title))
            }
        };
        let filtered = query.group.is_some() || query.since.is_some();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(overlay::FILTERS))
            .px(px(14.))
            .bg(rgb(look.chrome))
            .border_b_1()
            .border_color(rgb(look.separator))
            .text_size(px(12.))
            .whitespace_nowrap()
            .child(place("search-here", here, false, cx))
            .child(place("search-mac", "This Mac".into(), true, cx))
            .child(
                div()
                    .flex_none()
                    .mx(px(4.))
                    .w(px(1.))
                    .h(px(16.))
                    .bg(rgb(look.separator)),
            )
            .child(opens(
                "search-kind",
                kind.into(),
                query.group.is_some(),
                Menu::Kind,
                cx,
            ))
            .child(opens(
                "search-date",
                date,
                query.since.is_some(),
                Menu::Date,
                cx,
            ))
            .when(filtered, |d| {
                d.child(button("search-clear", "Clear", look).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.narrow_search(cx, |query| {
                            (query.group, query.since) = (None, None);
                        })
                    },
                )))
            })
            .children(
                search
                    .menu
                    .map(|(menu, at)| Self::search_menu(menu, at, query, cx)),
            )
            .into_any_element()
    }

    fn search_menu(
        menu: Menu,
        at: Point<Pixels>,
        query: &Query,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        let mut list =
            overlay::menu("search-menu", look).on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_search_menu(cx);
                cx.stop_propagation();
            }));
        match menu {
            Menu::Kind => {
                let any = std::iter::once((None, "Any kind"));
                let kinds = Group::ALL.into_iter().map(|(g, title)| (Some(g), title));
                for (group, title) in any.chain(kinds) {
                    list = list.child(
                        overlay::choice(title, title, query.group == group, look).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.close_search_menu(cx);
                                this.narrow_search(cx, |query| query.group = group);
                            }),
                        ),
                    );
                }
            }
            Menu::Date => {
                for (dated, title) in DATES {
                    list = list.child(
                        overlay::choice(title, title, query.dated == dated, look).on_click(
                            // It stays open, because a time comes next.
                            cx.listener(move |this, _, _, cx| {
                                this.narrow_search(cx, |query| query.dated = dated);
                            }),
                        ),
                    );
                }
                list = list.child(div().my_1().mx_2().h(px(1.)).bg(rgb(look.separator)));
                for (since, title) in TIMES {
                    list = list.child(
                        overlay::choice(title, title, query.since == since, look).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.close_search_menu(cx);
                                this.narrow_search(cx, |query| query.since = since);
                            }),
                        ),
                    );
                }
            }
        }
        deferred(
            anchored()
                .position(at)
                .snap_to_window_with_margin(px(8.))
                .child(list),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(path: &str) -> Hit {
        Hit {
            path: path.into(),
            kind: FileKind::File,
            package: false,
            inode: path.len() as u64,
            modified: None,
            created: None,
            added: None,
            size: None,
        }
    }

    fn hits(paths: &[&str]) -> Vec<Hit> {
        paths.iter().map(|path| hit(path)).collect()
    }

    fn rows(found: &Found) -> Vec<&str> {
        let hits = found.hits.iter();
        hits.map(|hit| hit.path.to_str().unwrap()).collect()
    }

    const ABOUT: About = About {
        query: "note",
        folder: "Work",
        pending: false,
        failed: false,
        opening: false,
        hidden: false,
        everywhere: false,
        filtered: false,
    };

    #[test]
    fn late_results_go_below_and_the_highlight_stays_on_its_item() {
        let mut found = Found::new(hits(&["b/note", "c/note"]));
        assert_eq!(found.selected, Some(0));
        found.step(true);
        // The new order would put them first.
        found.update(hits(&["a-note", "b/note", "c/note", "d/note"]));
        assert_eq!(rows(&found), ["b/note", "c/note", "a-note", "d/note"]);
        assert_eq!(found.highlighted().unwrap().path, Path::new("c/note"));
        // A row above it leaves.
        found.update(hits(&["a-note", "c/note", "d/note"]));
        assert_eq!(rows(&found), ["c/note", "a-note", "d/note"]);
        assert_eq!(found.highlighted().unwrap().path, Path::new("c/note"));
    }

    #[test]
    fn a_deleted_highlight_leaves_return_with_nothing_to_do() {
        let mut found = Found::new(hits(&["one-note", "two-note", "six-note"]));
        found.step(true);
        found.update(hits(&["one-note", "six-note"]));
        assert!(found.highlighted().is_none());
        assert_eq!(intent(&found, ABOUT).action, None);
        assert!(intent(&found, ABOUT).text().contains("gone"));
        // It stays that way while more changes arrive.
        found.update(hits(&["new-note", "one-note", "six-note"]));
        assert_eq!(intent(&found, ABOUT).action, None);
        // The arrows go on from the empty place.
        found.step(true);
        assert_eq!(found.highlighted().unwrap().path, Path::new("six-note"));
        found.update(hits(&["one-note", "new-note"]));
        found.step(false);
        assert_eq!(found.highlighted().unwrap().path, Path::new("one-note"));
        // Even the last result, and one that comes back under its old name.
        found.update(Vec::new());
        found.step(true);
        assert_eq!(intent(&found, ABOUT).action, None);
        found.update(hits(&["one-note"]));
        assert_eq!(intent(&found, ABOUT).action, None);
        found.step(true);
        assert!(intent(&found, ABOUT).action.is_some());
    }

    #[test]
    fn first_results_after_none_are_highlighted() {
        let mut found = Found::new(Vec::new());
        assert_eq!(intent(&found, ABOUT).action, None);
        found.update(hits(&["note"]));
        assert_eq!(found.selected, Some(0));
    }

    #[test]
    fn the_strip_names_the_item_that_return_shows() {
        let mut found = Found::new(hits(&["note", "a/b/note 2", "a/line\nnote"]));
        for (i, text) in [
            "Show note in Work",
            "Show note 2 in a/b",
            "Show line\\nnote in a",
        ]
        .into_iter()
        .enumerate()
        {
            found.select(i);
            let strip = intent(&found, ABOUT);
            let target = strip.action.clone().unwrap();
            assert_eq!(strip.text(), text);
            assert_eq!(target.path, found.hits[i].path);
            assert_eq!(target.inode, found.hits[i].inode);
        }
        // With no answer for the text in the field, old rows must not count.
        for about in [
            About { query: "", ..ABOUT },
            About {
                pending: true,
                ..ABOUT
            },
            About {
                failed: true,
                ..ABOUT
            },
            About {
                opening: true,
                ..ABOUT
            },
        ] {
            let strip = intent(&found, about);
            assert_eq!(strip.action, None, "{}", strip.text());
        }
        let none = |hidden| intent(&Found::default(), About { hidden, ..ABOUT }).text();
        assert!(none(false).contains("Hidden files"));
        assert!(!none(true).contains("Hidden files"));
    }
}
