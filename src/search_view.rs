use super::{
    search::{self, Hit, Results},
    *,
};
use gpui::{Keystroke, Task};
use rustix::fs::FileType;
use std::sync::mpsc::Sender;

pub(super) struct Search {
    query: String,
    select_all: bool,
    requests: Sender<String>,
    // Dropping the tab or leaving search disconnects both worker channels.
    _listener: Task<()>,
    results: Results,
    pending: bool,
    selected: usize,
    scroll: UniformListScrollHandle,
}

impl Search {
    /// A line about the results for the bar.
    pub(super) fn status(&self, revealing: bool) -> String {
        let results = &self.results;
        if revealing {
            return "Opening the folder…".into();
        }
        if self.query.is_empty() {
            return "Type part of a name".into();
        }
        if self.pending {
            return "Searching…".into();
        }
        let mut text = format!(
            "{} found  ·  {} searched",
            results.hits.len(),
            results.indexed
        );
        if results.skipped > 0 {
            text += &format!("  ·  {} folders could not be read", results.skipped);
        }
        text
    }

    fn accept(&mut self, results: Results) {
        let old = self.results.hits.get(self.selected);
        let index = old
            .and_then(|hit| results.hits.iter().position(|new| new.path == hit.path))
            .unwrap_or_else(|| self.selected.min(results.hits.len().saturating_sub(1)));
        if !results.hits.is_empty() && (index != self.selected || self.pending) {
            self.scroll.scroll_to_item(index, ScrollStrategy::Center);
        }
        self.results = results;
        self.selected = index;
        self.pending = false;
    }
}

impl Explorer {
    pub(super) fn start_search(&mut self, cx: &mut Context<Self>) {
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
                        if search.query != query {
                            return;
                        }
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
        self.error = None;
        self.notice = None;
        self.search = Some(Search {
            query: String::new(),
            select_all: false,
            requests,
            _listener: listener,
            results: Results::default(),
            pending: false,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
        });
        cx.notify();
    }

    fn end_search(&mut self, cx: &mut Context<Self>) {
        if !self.loading {
            self.search = None;
            self.error = None;
            cx.notify();
        }
    }

    fn reveal_result(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &self.search else {
            return;
        };
        let Some(hit) = search.results.hits.get(search.selected) else {
            return;
        };
        if self.loading {
            return;
        }
        match self.browser.reveal(&hit.path, hit.inode) {
            Ok(()) => {
                self.error = None;
                self.reveal = Some(self.path().join(&hit.path));
                self.start_loading(cx);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    pub(super) fn search_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        if self.loading || key.modifiers.control {
            return;
        }
        let command = key.modifiers.platform;
        let old = search.query.clone();
        match (command, key.key.as_str()) {
            (false, "escape") => return self.end_search(cx),
            (false, "enter") => return self.reveal_result(cx),
            (false, "up" | "down") => {
                let count = search.results.hits.len();
                if count == 0 {
                    return;
                }
                search.selected = if key.key == "down" {
                    (search.selected + 1).min(count - 1)
                } else {
                    search.selected.saturating_sub(1)
                };
                search
                    .scroll
                    .scroll_to_item(search.selected, ScrollStrategy::Center);
            }
            (true, "a" | "f") => search.select_all = true,
            (_, "backspace") => {
                if command || search.select_all {
                    search.query.clear();
                } else {
                    search.query.pop();
                }
                search.select_all = false;
            }
            _ => {
                let text = if command && key.key == "v" {
                    cx.read_from_clipboard().and_then(|clip| clip.text())
                } else if !command {
                    key.key_char.clone()
                } else {
                    None
                };
                let Some(text) = text else {
                    return;
                };
                if text.is_empty() || text.chars().any(char::is_control) {
                    return;
                }
                if search.select_all {
                    search.query.clear();
                }
                search.select_all = false;
                search.query.push_str(&text);
            }
        }
        if search.query != old {
            self.error = None;
            search.results = Results::default();
            search.selected = 0;
            search.pending = !search.query.is_empty();
            if search.requests.send(search.query.clone()).is_err() {
                search.pending = false;
                self.error = Some("Search stopped. Close and reopen search.".into());
            }
        }
        cx.notify();
    }

    fn hit_row(
        &self,
        hit: &Hit,
        i: usize,
        selected: bool,
        focused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        // The name and the folder share what the margins and the icon leave.
        let taken = px(6. * 2. + 8. * 2. + look.icon() + 7. * 2. + 2.);
        let room = (self.list_width(window) - taken) / 2.;
        let active = selected && focused;
        let kind = match hit.kind {
            FileType::Directory if hit.package => commands::Kind::Package,
            FileType::Directory => commands::Kind::Folder,
            FileType::Symlink => commands::Kind::Link,
            _ => commands::Kind::File,
        };
        let file_name = hit.path.file_name().unwrap();
        let parent = hit.path.parent().unwrap();
        let location = if parent.as_os_str().is_empty() {
            "This folder".into()
        } else {
            display(parent.as_os_str())
        };
        let shape = icons::for_entry(kind, file_name);
        let color = if active {
            look.sel_text
        } else if shape == Icon::Folder {
            look.folder
        } else {
            look.text2
        };
        let columns = if active { look.sel_text2 } else { look.text2 };
        let target = hit.path.clone();
        div()
            .id(("hit", i))
            .h(px(look.row()))
            .w_full()
            .flex()
            .items_center()
            .gap(px(7.))
            .px_2()
            .rounded(px(5.))
            .when(active, |d| {
                d.bg(rgb(look.sel)).text_color(rgb(look.sel_text))
            })
            .when(selected && !focused, |d| d.bg(rgb(look.off)))
            .child(icon(shape, look.icon(), color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(toolbar::fit(
                        &display(file_name),
                        room,
                        look.names(),
                        FontWeight::NORMAL,
                        window,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(look.columns())
                    .text_color(rgb(columns))
                    .child(location),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                let Some(search) = &mut this.search else {
                    return;
                };
                if !search.results.hits.get(i).is_some_and(|h| h.path == target) {
                    return;
                }
                search.selected = i;
                if event.click_count() == 2 {
                    this.reveal_result(cx);
                }
                cx.notify();
            }))
    }

    pub(super) fn search_view(
        &self,
        search: &Search,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        let count = search.results.hits.len();
        let focused = self.focus.is_focused(window);
        let empty = search.query.is_empty();
        let title = commands::folder_name(self.path());
        let scope = if self.browser.current().unwrap().hidden() {
            "Hidden files included"
        } else {
            "Hidden files left out"
        };
        let all = search.select_all && !empty;
        let field = palette::field_row(look)
            .child(
                palette::field(
                    &search.query,
                    "Search files and folders…",
                    Icon::Search,
                    focused && !all,
                    look,
                )
                .when(all, |d| d.bg(rgb(look.tint)).border_color(rgb(look.accent))),
            )
            .child(
                button("exit-search", "Done  Esc", look)
                    .on_click(cx.listener(|this, _, _, cx| this.end_search(cx))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .id(("search-view", cx.entity_id()))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .bg(rgb(look.list))
            .text_color(rgb(look.text))
            .text_size(look.names())
            .child(field)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px(px(14.))
                    .h(px(look.row()))
                    .flex_none()
                    .bg(rgb(look.chrome))
                    .border_b_1()
                    .border_color(rgb(look.separator))
                    .text_size(look.headers())
                    .text_color(rgb(look.text2))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("In {title} and its subfolders")),
                    )
                    .child(scope),
            )
            .when(count == 0, |d| {
                let title = if empty {
                    "Search by name"
                } else if search.pending || self.error.is_some() {
                    ""
                } else {
                    "No matching names"
                };
                d.child(toolbar::empty(title, "", look))
            })
            .when(count > 0, |d| {
                d.child(
                    palette::rows().child(
                        uniform_list(
                            "search-hits",
                            count,
                            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                                let search = this.search.as_ref().unwrap();
                                let focused = this.focus.is_focused(window);
                                range
                                    .map(|i| {
                                        this.hit_row(
                                            &search.results.hits[i],
                                            i,
                                            i == search.selected,
                                            focused,
                                            window,
                                            cx,
                                        )
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(search.scroll.clone())
                        .size_full(),
                    ),
                )
            })
    }
}
