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
                self.loading = true;
                self.error = None;
                self.reveal = Some(self.path().join(&hit.path));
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
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = selected && focused;
        let muted = if active { 0xe3e7ff } else { MUTED };
        let kind = match hit.kind {
            FileType::Directory if hit.package => "Package",
            FileType::Directory => "Folder",
            FileType::Symlink => "Link",
            _ => "File",
        };
        let name = display(hit.path.file_name().unwrap());
        let parent = hit.path.parent().unwrap();
        let location = if parent.as_os_str().is_empty() {
            "This folder".into()
        } else {
            display(parent.as_os_str())
        };
        let target = hit.path.clone();
        div()
            .id(("hit", i))
            .h(px(54.))
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .rounded_md()
            .when(active, |d| d.bg(rgb(INDIGO)).text_color(rgb(PAPER)))
            .when(selected && !focused, |d| d.bg(rgb(0xe6e8f1)))
            .when(!selected, |d| d.hover(|s| s.bg(rgb(PANEL))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(rgb(muted))
                            .child(location),
                    ),
            )
            .child(div().text_color(rgb(muted)).text_size(px(13.)).child(kind))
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
        let count = search.results.hits.len();
        let focused = self.focus.is_focused(window);
        let empty = search.query.is_empty();
        let root = self.path();
        let title = display(root.file_name().unwrap_or(root.as_os_str()));
        let scope = if self.browser.current().unwrap().hidden() {
            "Including dotfiles"
        } else {
            "Excluding dotfiles"
        };
        let status = if self.loading {
            "Revealing…".into()
        } else if search.pending {
            "Searching…".into()
        } else if empty {
            "Type part of a name".into()
        } else {
            format!("{} found  ·  {} indexed", count, search.results.indexed)
        };
        let placeholder = if empty {
            "Search files and folders…".to_owned()
        } else {
            search.query.clone()
        };
        let field = div()
            .flex()
            .items_center()
            .px_3()
            .gap_2()
            .h(px(54.))
            .flex_none()
            .bg(rgb(PANEL))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(rgb(PAPER))
                    .border_1()
                    .border_color(rgb(if focused { INDIGO } else { 0xd3d7e3 }))
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .truncate()
                            .when(empty, |d| d.text_color(rgb(MUTED)))
                            .when(!empty && search.select_all, |d| {
                                d.bg(rgb(INDIGO)).text_color(rgb(PAPER))
                            })
                            .child(placeholder),
                    )
                    .when(!empty && !search.select_all && focused, |d| {
                        d.child(div().w(px(1.)).h(px(17.)).bg(rgb(INDIGO)))
                    }),
            )
            .child(
                button("exit-search", "Done  Esc")
                    .on_click(cx.listener(|this, _, _, cx| this.end_search(cx))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .id(("search-view", cx.entity_id()))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .bg(rgb(PAPER))
            .text_color(rgb(INK))
            .text_size(px(15.))
            .child(field)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .h(px(32.))
                    .flex_none()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("In {title} and subfolders")),
                    )
                    .child(scope),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(div().px_4().py_2().text_color(rgb(DANGER)).child(e))
            })
            .when(search.results.skipped > 0, |d| {
                d.child(
                    div()
                        .px_4()
                        .text_size(px(13.))
                        .text_color(rgb(DANGER))
                        .child(format!("Folders skipped · {}", search.results.skipped)),
                )
            })
            .when(count == 0, |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(MUTED))
                        .child(if empty {
                            "Search by filename"
                        } else if search.pending {
                            "Searching…"
                        } else if self.error.is_some() {
                            ""
                        } else {
                            "No matching names"
                        }),
                )
            })
            .when(count > 0, |d| {
                d.child(
                    div().px_2().flex_1().min_h(px(0.)).overflow_hidden().child(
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .h(px(34.))
                    .flex_none()
                    .bg(rgb(PANEL))
                    .text_color(rgb(MUTED))
                    .text_size(px(13.))
                    .child(status)
                    .when(count > 0, |d| {
                        d.child(
                            button("reveal", "↩ Show in folder")
                                .on_click(cx.listener(|this, _, _, cx| this.reveal_result(cx))),
                        )
                    }),
            )
    }
}
