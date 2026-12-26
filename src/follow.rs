//! The second pane follows: it shows whatever is selected in the first one. It
//! only looks. The pane keeps its own folder underneath.
use super::{
    arrange::Arrangement,
    commands::Kind,
    preview::{self, Glance, Subject, PAUSE},
    theme::Look,
    workspace::{Pane, Workspace},
    *,
};
use gpui::{AnyElement, Div, SharedString, Task};
use std::{ffi::OsString, time::Duration};

pub(super) const WAITS: &str = "Turn Follow off first";

pub(super) struct Follow {
    glance: Glance,
    /// Reads folders apart from the tabs, so a large one never delays them.
    listing: BackgroundBrowser,
    /// Why the selected folder cannot be listed.
    problem: Option<SharedString>,
    /// Items in the listing, in words.
    inside: String,
    ask: Option<Task<()>>,
    /// The selected item is on a network volume and is not read.
    remote: bool,
    /// The second pane was closed before, and closes again.
    opened: bool,
    scroll: UniformListScrollHandle,
}

impl Follow {
    /// The listing of the item on screen.
    fn listed(&self, subject: &Subject) -> Option<&Browser> {
        let listing = self.listing.current()?;
        (listing.path() == subject.path() && listing.hidden() == subject.hidden).then_some(listing)
    }

    /// Show the next item once all of it is there. Until then the last one stays.
    fn settle(&mut self, cx: &mut App) {
        let Some(next) = self.glance.next() else {
            return;
        };
        if self.problem.is_some() || self.listed(next).is_some() {
            self.glance.promote(cx);
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }
}

fn glance(workspace: &mut Workspace) -> Option<&mut Glance> {
    Some(&mut workspace.follow.as_mut()?.glance)
}

impl Workspace {
    pub(super) fn toggle_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.follow.is_some() {
            return self.end_follow(true, cx);
        }
        let (wake, listed) = async_channel::bounded(1);
        let listing = BackgroundBrowser::waiting(move || {
            let _ = wake.try_send(());
        });
        let tab = self.panes[self.active].current().clone();
        let listing = match listing {
            Ok(listing) => listing,
            Err(error) => {
                return tab.update(cx, |tab, cx| {
                    tab.error = Some(recovery::describe("Follow", &error));
                    cx.notify();
                })
            }
        };
        cx.spawn(async move |this, cx| {
            // The channel closes with the worker when Follow ends.
            while listed.recv().await.is_ok() {
                if this.update(cx, Self::follow_listed).is_err() {
                    break;
                }
            }
        })
        .detach();
        if self.panes.len() == 1 {
            let second = self.duplicate(self.active, window, cx);
            self.panes.push(Pane::new(second));
        }
        self.follow = Some(Follow {
            glance: Glance::default(),
            listing,
            problem: None,
            inside: String::new(),
            ask: None,
            remote: false,
            opened: !self.split,
            scroll: UniformListScrollHandle::new(),
        });
        self.split = true;
        // The preview would show the same item.
        tab.update(cx, |tab, cx| tab.close_preview(cx));
        self.focus(self.active, window, cx);
    }

    /// `close` also closes the second pane, if Follow had opened it.
    pub(super) fn end_follow(&mut self, close: bool, cx: &mut Context<Self>) {
        let Some(mut follow) = self.follow.take() else {
            return;
        };
        follow.glance.clear(cx);
        self.split &= !(close && follow.opened);
        self.tell_tabs(cx);
        cx.notify();
    }

    /// Look at the selected item, if it is another one now. A walk through the
    /// list reads only the folder where it ends.
    pub(super) fn follow_selection(&mut self, cx: &mut Context<Self>) {
        let Some(follow) = &mut self.follow else {
            return;
        };
        let subject = Subject::of(self.panes[self.active].current().read(cx));
        let remote = |subject: &Subject| volumes::remote(&subject.path(), cx);
        follow.remote = subject.as_ref().is_some_and(remote);
        let subject = subject.filter(|_| !follow.remote);
        let folder = subject
            .clone()
            .filter(|subject| subject.kind == Kind::Folder);
        let first = follow.glance.wanted().is_none();
        let hold = folder.is_some();
        if !follow.glance.look(subject, false, hold, glance, cx) {
            return follow.settle(cx);
        }
        follow.ask = folder.map(|folder| {
            cx.spawn(async move |this, cx| {
                let pause = if first { Duration::ZERO } else { PAUSE };
                cx.background_executor().timer(pause).await;
                let _ = this.update(cx, |this, _| {
                    if let Some(follow) = &mut this.follow {
                        follow.problem = None;
                        follow.listing.list(folder.path(), folder.hidden);
                    }
                });
            })
        });
    }

    fn follow_listed(&mut self, cx: &mut Context<Self>) {
        let Some(follow) = &mut self.follow else {
            return;
        };
        match follow.listing.poll() {
            Some(Ok(())) => {
                let entries = follow.listing.current().map_or(&[][..], Browser::entries);
                let folders = entries.iter().filter(|e| e.kind.is_dir()).count();
                follow.inside = preview::inside(entries.len(), folders);
            }
            Some(Err(error)) => {
                follow.problem = Some(recovery::describe("Not listed", &error).into());
            }
            None => {}
        }
        follow.listing.poll_details();
        cx.notify();
    }

    /// Go into the folder that the second pane shows. It opens there for good, so
    /// that every command acts on a pane that is really there.
    pub(super) fn enter_followed(
        &mut self,
        item: Option<OsString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(follow) = &self.follow else {
            return;
        };
        let subject = follow.glance.subject();
        let folder = subject.filter(|s| s.kind == Kind::Folder && follow.listed(s).is_some());
        let Some(folder) = folder.map(Subject::path) else {
            let why = match subject {
                _ if follow.remote => "Follow is off on network drives.",
                Some(subject) if subject.kind == Kind::Folder => "This folder cannot be listed.",
                Some(_) => "The second pane shows a file.",
                None => "The second pane shows nothing yet.",
            };
            let tab = self.panes[self.active].current().clone();
            return tab.update(cx, |tab, cx| {
                tab.notice = Some(Notice::note(format!(
                    "{why} Select a folder, or turn Follow off with ⌥⌘\\."
                )));
                cx.notify();
            });
        };
        self.end_follow(false, cx);
        let side = 1 - self.active;
        self.focus(side, window, cx);
        let visit = match item {
            Some(name) => go::Visit::Show(folder.join(name)),
            None => go::Visit::Open(folder),
        };
        let tab = self.panes[side].current().clone();
        tab.update(cx, |tab, cx| tab.visit(visit, false, cx));
    }

    fn follow_header(&self, follow: &Follow, width: Pixels, look: Look, window: &Window) -> Div {
        let name = follow.glance.wanted().map(|subject| display(&subject.name));
        let name = name.unwrap_or_else(|| "Second pane".into());
        let medium = FontWeight::MEDIUM;
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .px(px(10.))
            .bg(rgb(look.chrome))
            .border_b_1()
            .border_color(rgb(look.separator))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(13.))
                    .font_weight(medium)
                    .text_color(rgb(look.text2))
                    .child(toolbar::fit(
                        &name,
                        width - px(100.),
                        px(13.),
                        medium,
                        window,
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(look.accent))
                    .child("Following"),
            )
    }

    /// What lies over the second pane. A click opens the folder there.
    pub(super) fn follow_view(
        &self,
        follow: &Follow,
        arrangement: Arrangement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        let width = px(arrangement.pane);
        let subject = follow.glance.subject().filter(|_| !follow.remote);
        let listing = subject.filter(|subject| subject.kind == Kind::Folder);
        let empty = |title: SharedString, note: &'static str| toolbar::empty(title, note, look);
        let body = if follow.remote {
            let note = "Press Return to open the folder.";
            empty("Follow is off on network drives".into(), note).into_any_element()
        } else if let Some(problem) = follow.problem.clone().filter(|_| listing.is_some()) {
            empty(problem, "").into_any_element()
        } else if let Some(folder) = listing.and_then(|subject| follow.listed(subject)) {
            self.follow_list(follow, folder, width, cx)
        } else {
            follow.glance.body(look).into_any_element()
        };
        let inside = listing.map(|_| follow.inside.clone());
        div()
            .id("follow")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(look.list))
            .text_color(rgb(look.text))
            .text_size(look.names())
            .on_click(cx.listener(|this, _, window, cx| this.enter_followed(None, window, cx)))
            .child(self.follow_header(follow, width, look, window))
            .child(body)
            .children(
                follow
                    .glance
                    .facts(inside, false, look)
                    .filter(|_| !follow.remote),
            )
    }

    fn follow_list(
        &self,
        follow: &Follow,
        folder: &Browser,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let room = width / look.wide(1.);
        let columns = Columns::fit(room, false, folder.order().column, state::get(cx).columns);
        let count = folder.entries().len();
        if count == 0 {
            let title = if folder.hidden() {
                "Empty folder"
            } else {
                "No visible items"
            };
            return toolbar::empty(title, "", look).into_any_element();
        }
        let rows = uniform_list(
            "followed",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let folder = this.follow.as_ref().and_then(|f| f.listing.current());
                let entries = folder.map_or(&[][..], Browser::entries);
                let beside = Beside {
                    columns,
                    clock: Clock::now(),
                    marks: Default::default(),
                };
                let rows = range.filter_map(|row| Some((row, entries.get(row)?)));
                rows.map(|(row, entry)| {
                    let name = entry.name.clone();
                    div()
                        .id(("followed", row))
                        .w_full()
                        .h(px(look.row()))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .child(columns::name_cell(
                            entry, width, columns, false, look, window,
                        ))
                        .children(beside.cells(entry, None, look.text2, false, look))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.enter_followed(Some(name.clone()), window, cx)
                        }))
                })
                .collect::<Vec<_>>()
            }),
        );
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(columns::plain_headers(columns, look))
            .child(
                palette::rows().child(rows.track_scroll(follow.scroll.clone()).flex_1().min_h_0()),
            )
            .into_any_element()
    }
}
