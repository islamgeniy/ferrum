//! The right-click menu. ⌃Return opens it for the selected row.
use super::{
    commands::{Id, State},
    *,
};
use gpui::{anchored, deferred, point, Div, MouseButton, MouseDownEvent, Pixels, Point};

type Groups = &'static [&'static [Id]];

pub(super) const ITEM: Groups = &[
    &[Id::Open, Id::OpenBeside],
    &[Id::CopyTo, Id::MoveTo, Id::Rename],
    &[Id::Preview, Id::QuickLook, Id::Contents],
    &[Id::CopyPath, Id::Pin],
    &[Id::Trash],
];

pub(super) const FOLDER: Groups = &[
    &[
        Id::Filter,
        Id::Search,
        Id::NewFile,
        Id::NewFolder,
        Id::Reload,
        Id::Terminal,
    ],
    &[Id::Up, Id::Pin, Id::Hidden, Id::Git],
];

pub(super) struct ItemMenu {
    at: Point<Pixels>,
    groups: Groups,
    selected: Option<Id>,
}

/// The next command that can run, wrapping at both ends.
fn step(groups: Groups, from: Option<Id>, down: bool, state: &State) -> Option<Id> {
    let mut ids: Vec<Id> = groups
        .iter()
        .flat_map(|group| group.iter().copied())
        .filter(|id| id.blocked(state).is_none())
        .collect();
    if !down {
        ids.reverse();
    }
    let next = from
        .and_then(|from| ids.iter().position(|&id| id == from))
        .map_or(0, |index| (index + 1) % ids.len());
    ids.get(next).copied()
}

impl Explorer {
    pub(super) fn open_item_menu(
        &mut self,
        at: Point<Pixels>,
        groups: Groups,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.item_menu = Some(ItemMenu {
            at,
            groups,
            selected: None,
        });
        cx.notify();
    }

    /// Right-clicking the list outside its rows acts on the folder.
    pub(super) fn folder_menu(&self, area: Div, cx: &mut Context<Self>) -> Div {
        area.on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                if this.browser.current().is_some() {
                    this.open_item_menu(event.position, FOLDER, cx)
                }
            }),
        )
    }

    pub(super) fn close_item_menu(&mut self, cx: &mut Context<Self>) {
        if self.item_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn item_menu_from_keyboard(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.row_of(self.selected) else {
            return;
        };
        // Rows have a fixed height, so the selected one can be found from the
        // scroll position. It may be scrolled out of view.
        let list = self.scroll.0.borrow().base_handle.clone();
        let bounds = list.bounds();
        let below = px(look(cx).row() * (row + 1) as f32) + list.offset().y;
        let at = bounds.origin + point(px(40.), below.clamp(px(0.), bounds.size.height));
        self.open_item_menu(at, ITEM, cx);
        self.step_item_menu(true, cx);
    }

    fn step_item_menu(&mut self, down: bool, cx: &mut Context<Self>) {
        let state = self.state(cx);
        if let Some(menu) = &mut self.item_menu {
            menu.selected = step(menu.groups, menu.selected, down, &state);
            cx.notify();
        }
    }

    pub(super) fn item_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => self.close_item_menu(cx),
            "down" => self.step_item_menu(true, cx),
            "up" => self.step_item_menu(false, cx),
            "enter" | "space" if !menu::held(event) => {
                if let Some(id) = self.item_menu.as_ref().and_then(|menu| menu.selected) {
                    self.run(id, window, cx);
                }
            }
            _ => {}
        }
    }

    pub(super) fn item_menu_view(
        &self,
        menu: &ItemMenu,
        state: &State,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        let mut list = div()
            .id("item-menu")
            .occlude()
            .w(px(300.))
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(look.border))
            .bg(rgb(look.overlay))
            .shadow_lg()
            .text_size(px(13.))
            .text_color(rgb(look.text))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.close_item_menu(cx);
                // This click only closes the menu. A right-click opens the next.
                if event.button != MouseButton::Right {
                    cx.stop_propagation();
                }
            }));
        for (i, group) in menu.groups.iter().enumerate() {
            if i > 0 {
                list = list.child(div().h(px(1.)).my_1().mx_2().bg(rgb(look.separator)));
            }
            for &id in *group {
                let command = id.command();
                let reason = id.blocked(state);
                let selected = menu.selected == Some(id);
                list = list.child(
                    div()
                        .id(command.title)
                        .h(px(26.))
                        .mx_1()
                        .px_2()
                        .gap_3()
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded_md()
                        .when(reason.is_some(), |d| d.text_color(rgb(look.text2)))
                        .when(selected, |d| {
                            d.bg(rgb(look.sel)).text_color(rgb(look.sel_text))
                        })
                        .child(div().flex_none().child(command.title))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .child(reason.map_or_else(|| command.shortcut(), Into::into)),
                        )
                        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                            if let Some(menu) = &mut this.item_menu {
                                // The next row may report first, so only clear this one.
                                if *over {
                                    menu.selected = reason.is_none().then_some(id);
                                } else if menu.selected == Some(id) {
                                    menu.selected = None;
                                }
                                cx.notify();
                            }
                        }))
                        .when(reason.is_none(), |d| {
                            d.on_click(
                                cx.listener(move |this, _, window, cx| this.run(id, window, cx)),
                            )
                        }),
                );
            }
        }
        deferred(
            anchored()
                .position(menu.at)
                .snap_to_window_with_margin(px(8.))
                .child(list),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commands::{Scope, ALL};

    #[test]
    fn right_click_offers_every_item_command_once() {
        let mut ids: Vec<Id> = ITEM.concat();
        for command in ALL.iter().filter(|c| c.scope == Scope::Item) {
            let count = ids.len();
            ids.retain(|&id| id != command.id);
            assert_eq!(ids.len() + 1, count, "{}", command.title);
        }
        // This one also works without a selected item.
        assert_eq!(ids, [Id::Pin]);
        assert!(FOLDER
            .concat()
            .iter()
            .all(|id| id.command().scope == Scope::Folder));
    }

    #[test]
    fn arrows_skip_commands_that_cannot_run() {
        // Without a listing, only Reload and similar commands are left.
        let state = State::default();
        let first = step(FOLDER, None, true, &state);
        assert_eq!(first, Some(Id::Reload));
        assert_eq!(step(FOLDER, first, true, &state), first);
        assert_eq!(step(FOLDER, None, false, &state), first);
        assert_eq!(step(ITEM, None, true, &state), None);
    }
}
