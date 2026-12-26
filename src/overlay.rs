//! Search and Commands open over the lists. Both have a text field, a strip that
//! says what Return will do, and a list. This holds what they share.
use super::{field::TextField, theme::Look, *};
use gpui::{AnyElement, Div, Entity, Subscription};

/// Rows are a little taller than in a file list.
const EXTRA: f32 = 2.;
const FIELD: f32 = 40.;
const STRIP: f32 = 28.;
const TITLE: f32 = 34.;
const FOOTER: f32 = 44.;
pub(super) const FILTERS: f32 = 36.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Word {
    Plain(String),
    /// A name, which is bold and loses its middle when there is no room.
    Name(String),
}

/// What Return will do. The strip prints the words and Return runs the action,
/// so the two can never disagree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Strip<A> {
    pub(super) words: Vec<Word>,
    /// None if Return does nothing. The words then say why.
    pub(super) action: Option<A>,
}

impl<A> Strip<A> {
    pub(super) fn does(words: Vec<Word>, action: A) -> Self {
        Self {
            words,
            action: Some(action),
        }
    }

    pub(super) fn nothing(why: impl Into<String>) -> Self {
        Self {
            words: vec![Word::Plain(why.into())],
            action: None,
        }
    }

    #[cfg(test)]
    pub(super) fn text(&self) -> String {
        let words = self.words.iter().map(|word| match word {
            Word::Plain(text) | Word::Name(text) => text.as_str(),
        });
        words.collect()
    }

    pub(super) fn render(
        &self,
        more: &[&'static str],
        width: Pixels,
        look: Look,
        window: &Window,
    ) -> Div {
        const SIZE: Pixels = px(12.);
        let bold = FontWeight::SEMIBOLD;
        let measure = |word: &Word| match word {
            Word::Plain(text) => toolbar::width(text, SIZE, FontWeight::NORMAL, window),
            Word::Name(_) => px(0.),
        };
        let plain = self.words.iter().map(measure).fold(px(0.), |a, b| a + b);
        let names = self.words.iter().filter(|w| matches!(w, Word::Name(_)));
        let names = names.count().max(1) as f32;
        let ready = self.action.is_some();
        // Other keys are only worth a mention where they fit.
        const APART: Pixels = px(14.);
        let mut used = px(50.);
        let mut keys = Vec::new();
        for key in more.iter().filter(|_| ready) {
            let key_width = toolbar::width(key, SIZE, FontWeight::NORMAL, window) + APART;
            if used + key_width <= width * 0.45 {
                used += key_width;
                keys.push(*key);
            }
        }
        let room = ((width - used - plain) / names).max(px(60.));
        let words = self.words.iter().map(|word| match word {
            Word::Plain(text) => div().min_w_0().truncate().child(text.clone()),
            Word::Name(name) => div()
                .flex_none()
                .font_weight(bold)
                .child(toolbar::fit(name, room, SIZE, bold, window)),
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(STRIP))
            .px(px(14.))
            .gap(APART)
            .bg(rgb(if ready { look.tint } else { look.chrome }))
            .border_b_1()
            .border_color(rgb(look.separator))
            .text_size(SIZE)
            .text_color(rgb(if ready { look.text } else { look.text2 }))
            .whitespace_nowrap()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .mr(px(7.))
                            .font_weight(bold)
                            .text_color(rgb(if ready { look.accent } else { look.text2 }))
                            .child("↩"),
                    )
                    .children(words),
            )
            .children(
                keys.into_iter()
                    .map(|key| div().flex_none().text_color(rgb(look.text2)).child(key)),
            )
    }
}

/// The parts that differ between overlays.
pub(super) struct Parts<A> {
    pub(super) field: Entity<TextField>,
    pub(super) shape: Icon,
    pub(super) hint: &'static str,
    /// A note at the right end of the field.
    pub(super) note: String,
    pub(super) strip: Strip<A>,
    /// Other keys for the same item, the most useful first.
    pub(super) more: Vec<&'static str>,
    /// Rows that fit without scrolling, if the window is tall enough.
    pub(super) rows: usize,
    pub(super) list: AnyElement,
    /// What the text is for, above the field, and buttons below the list.
    pub(super) frame: Option<(AnyElement, AnyElement)>,
    /// Buttons below the field, and a wider panel to go with them.
    pub(super) filters: Option<AnyElement>,
}

pub(super) fn row_height(look: Look) -> Pixels {
    px(look.row() + EXTRA)
}

/// How wide an overlay is in this window.
pub(super) fn width(look: Look, window: &Window) -> Pixels {
    look.wide(560.).min(window.viewport_size().width - px(48.))
}

/// Search says more about each item, so it is wider.
pub(super) fn wide(look: Look, window: &Window) -> Pixels {
    look.wide(760.).min(window.viewport_size().width - px(48.))
}

/// How tall the list is. `top` is where the overlay starts in the window.
fn list_height(rows: usize, row: f32, top: f32, window: f32) -> f32 {
    // Leave the bar at the bottom in view, and some space above it.
    let room = window - top - FIELD - STRIP - 28. - 10. - 2.;
    (rows as f32 * row + 8.).min(room).max(row + 8.)
}

/// The line above the first and the second step of a copy.
pub(super) fn title(
    words: &[Word],
    step: &'static str,
    width: Pixels,
    look: Look,
    window: &Window,
) -> Div {
    const SIZE: Pixels = px(13.);
    let bold = FontWeight::SEMIBOLD;
    let plain = words.iter().map(|word| match word {
        Word::Plain(text) => toolbar::width(text, SIZE, bold, window),
        Word::Name(_) => px(0.),
    });
    let room = width - px(130.) - plain.fold(px(0.), |a, b| a + b);
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(TITLE))
        .px(px(14.))
        // The panel does not clip its corners.
        .rounded_t(px(9.))
        .bg(rgb(look.chrome))
        .border_b_1()
        .border_color(rgb(look.separator))
        .text_size(SIZE)
        .font_weight(bold)
        .whitespace_nowrap()
        .children(words.iter().map(|word| {
            match word {
                Word::Plain(text) => div().flex_none().child(text.clone()),
                Word::Name(name) => div()
                    .flex_none()
                    .child(toolbar::fit(name, room, SIZE, bold, window)),
            }
        }))
        .child(div().flex_1())
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(look.text2))
                .child(step),
        )
}

/// The line with buttons at the end.
pub(super) fn footer(look: Look) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(FOOTER))
        .px(px(10.))
        .rounded_b(px(9.))
        .bg(rgb(look.chrome))
        .border_t_1()
        .border_color(rgb(look.separator))
}

/// The button that Return presses.
pub(super) fn primary(
    id: &'static str,
    text: &'static str,
    ready: bool,
    look: Look,
) -> gpui::Stateful<Div> {
    let button = toolbar::still_button(id, text, look);
    if ready {
        button
            .bg(rgb(look.sel))
            .border_color(rgb(look.accent))
            .text_color(rgb(look.sel_text))
    } else {
        button
            .bg(rgb(look.off))
            .border_color(rgb(look.off_border))
            .text_color(rgb(look.text2))
    }
}

/// A new field for `view`. `changed` runs when its text is different.
pub(super) fn field(
    cx: &mut Context<Explorer>,
    changed: fn(&mut Explorer, &mut Context<Explorer>),
) -> (Entity<TextField>, [Subscription; 2]) {
    let field = cx.new(|_| TextField::default());
    let watch = [
        cx.observe(&field, |_, _, cx| cx.notify()),
        cx.subscribe(&field, move |this, _, _: &field::Changed, cx| {
            changed(this, cx);
            cx.notify();
        }),
    ];
    (field, watch)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Commands,
    Search,
    Go,
    /// The first step of a copy or a move.
    Choose,
    /// The second step. It has no text field.
    Confirm,
    Settings,
}

impl Explorer {
    fn overlay_kind(&self) -> Option<Kind> {
        let open = [
            (self.settings, Kind::Settings),
            (self.palette.is_some(), Kind::Commands),
            (self.search.is_some(), Kind::Search),
            (self.confirm.is_some(), Kind::Confirm),
            (self.choosing().is_some(), Kind::Choose),
            (self.go.is_some(), Kind::Go),
        ];
        open.into_iter()
            .find(|(open, _)| *open)
            .map(|(_, kind)| kind)
    }

    /// The field of the open overlay.
    fn overlay_field(&self) -> Option<&Entity<TextField>> {
        match self.overlay_kind()? {
            Kind::Commands => self.palette.as_ref().map(|palette| &palette.field),
            Kind::Search => self.search.as_ref().map(|search| &search.field),
            Kind::Go | Kind::Choose => self.go.as_ref().map(|go| &go.field),
            Kind::Confirm | Kind::Settings => None,
        }
    }

    pub(super) fn has_overlay(&self) -> bool {
        self.overlay_kind().is_some()
    }

    /// An overlay or a new name has the keys, and Tab belongs to it.
    pub(super) fn typing(&self) -> bool {
        self.has_overlay() || self.naming.is_some()
    }

    /// The list behind it gets the keys back.
    pub(super) fn close_overlay(&mut self, cx: &mut Context<Self>) {
        if !self.has_overlay() {
            return;
        }
        self.settings = false;
        self.palette = None;
        self.go = None;
        self.confirm = None;
        if self.search.take().is_some() {
            self.error = None;
        }
        cx.notify();
    }

    fn overlay_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.overlay_field().cloned();
        let key = &event.keystroke;
        // While text is composed, these keys belong to the input system.
        let composing = field
            .as_ref()
            .is_some_and(|field| field.read(cx).composing());
        // Another key before Return is released takes the first step back.
        if let Some(go) = self.go.as_mut().filter(|_| !menu::held(event)) {
            go.armed = false;
        }
        let used = !self.busy
            && ((!composing && self.overlay_command(event, window, cx))
                || field.is_some_and(|field| field.update(cx, |field, cx| field.key(key, cx))));
        if used || menu::owns(key) || key.key == "tab" {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    /// A key that moves through the list, runs something or closes the overlay.
    fn overlay_command(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(kind) = self.overlay_kind() else {
            return false;
        };
        let key = &event.keystroke;
        let command = commands::for_key(key).map(|command| command.id);
        let held = menu::held(event);
        let plain = !key.modifiers.modified();
        match key.key.as_str() {
            "escape" if self.close_search_menu(cx) => {}
            "escape" => self.close_overlay(cx),
            "enter" if plain && held => {}
            // Option means the other pane, everywhere.
            "enter" if key.modifiers == gpui::Modifiers::alt() => match kind {
                _ if held => {}
                Kind::Search => self.show_result_beside(cx),
                Kind::Go | Kind::Choose => self.open_place_beside(cx),
                Kind::Commands | Kind::Confirm | Kind::Settings => {}
            },
            "enter" if plain => match kind {
                Kind::Commands => self.choose(window, cx),
                Kind::Search => self.reveal_result(cx),
                Kind::Go => self.accept_place(cx),
                // Letting go of Return opens the second step. Holding it can
                // never confirm what nobody has seen.
                Kind::Choose => self.arm_place(cx),
                Kind::Confirm => self.accept_transfer(cx),
                Kind::Settings => {}
            },
            "up" | "down" if plain => {
                let down = key.key == "down";
                match kind {
                    Kind::Commands => self.step_palette(down, cx),
                    Kind::Search => self.step_search(down, cx),
                    Kind::Go | Kind::Choose => self.step_place(down, cx),
                    Kind::Confirm | Kind::Settings => {}
                }
            }
            "tab" if plain && matches!(kind, Kind::Go | Kind::Choose) => self.complete_place(cx),
            _ => match command {
                Some(Id::CopyTo | Id::MoveTo) if kind == Kind::Confirm && !held => {
                    self.choose_again(cx)
                }
                // Neither step turns into something else.
                _ if matches!(kind, Kind::Choose | Kind::Confirm | Kind::Settings) => return false,
                Some(id @ (Id::Search | Id::SearchMac | Id::Commands | Id::GoTo)) if !held => {
                    self.switch_overlay(kind, id, window, cx)
                }
                Some(Id::Open) if kind == Kind::Search && !held => self.open_result(cx),
                _ => return false,
            },
        }
        true
    }

    fn overlay_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "enter" && self.overlay_kind() == Some(Kind::Choose) {
            self.review_armed(cx);
        }
    }

    /// Go from one overlay to another. Search and Go to Folder share the words.
    fn switch_overlay(&mut self, from: Kind, to: Id, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.overlay_field().cloned();
        if from == Kind::Search && matches!(to, Id::Search | Id::SearchMac) {
            self.search_everywhere(to == Id::SearchMac, cx);
            if let Some(field) = field {
                field.update(cx, |field, cx| field.select_all(cx));
            }
            return;
        }
        let text = field.map(|field| field.read(cx).text().to_owned());
        let text = text.filter(|_| from != Kind::Commands && to != Id::Commands);
        self.click(to, window, cx);
        if let (Some(text), Some(field)) = (text, self.overlay_field().cloned()) {
            field.update(cx, |field, cx| field.set_text(&text, cx));
        }
    }

    /// The open overlay, `top` below the start of the lists, which is `start` below
    /// the top of the window.
    pub(super) fn overlay(
        &self,
        top: Pixels,
        start: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.settings {
            let width = width(look(cx), window);
            let parts = self.settings_view(window, cx);
            return Some(self.shell(parts, None, top, width, window, cx));
        }
        if let Some(palette) = &self.palette {
            let parts = palette.parts(self, cx);
            return Some(self.panel(parts, top, start, window, cx));
        }
        if let Some(confirm) = &self.confirm {
            let look = look(cx);
            let parts = self.confirm_view(confirm, width(look, window), look, window, cx);
            return Some(self.shell(parts, None, top, width(look, window), window, cx));
        }
        if let Some(go) = &self.go {
            let parts = self.go_parts(go, window, cx);
            return Some(self.panel(parts, top, start, window, cx));
        }
        let search = self.search.as_ref()?;
        let parts = self.search_parts(search, window, cx);
        Some(self.panel(parts, top, start, window, cx))
    }

    fn panel<A>(
        &self,
        parts: Parts<A>,
        top: Pixels,
        start: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The input system has Return until the text is accepted.
        let strip = if parts.field.read(cx).composing() {
            Strip::nothing("Accept the text you are composing.")
        } else {
            parts.strip
        };
        let look = look(cx);
        let width = if parts.filters.is_some() {
            wide(look, window)
        } else {
            width(look, window)
        };
        let (title, footer) = parts.frame.unzip();
        let frame = if title.is_some() { TITLE + FOOTER } else { 0. };
        let frame = frame + if parts.filters.is_some() { FILTERS } else { 0. };
        let height = list_height(
            parts.rows,
            look.row() + EXTRA,
            f32::from(top + start) + frame,
            f32::from(window.viewport_size().height),
        );
        let field = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(FIELD))
            .pl(px(14.))
            .pr_2()
            .border_b_1()
            .border_color(rgb(look.accent))
            .child(icon(parts.shape, 16., look.accent))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .text_size(px(15.))
                    .line_height(px(20.))
                    .child(field::view(
                        &parts.field,
                        &self.focus,
                        true,
                        parts.hint,
                        look,
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(width * 0.4)
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(look.text2))
                    .child(parts.note),
            )
            .child(
                button("close-overlay", "Esc", look)
                    .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx))),
            );
        let list = div()
            .flex()
            .flex_col()
            .h(px(height))
            .px(px(6.))
            .py_1()
            .child(parts.list);
        let strip = strip.render(&parts.more, width, look, window);
        let parts_of_panel = title
            .into_iter()
            .chain([field.into_any_element()])
            .chain(parts.filters)
            .chain([strip.into_any_element(), list.into_any_element()])
            .chain(footer);
        self.shell(
            parts_of_panel.collect(),
            Some(&parts.field),
            top,
            width,
            window,
            cx,
        )
    }

    /// The panel itself, and the area around it that keeps clicks from the lists.
    fn shell(
        &self,
        parts: Vec<AnyElement>,
        field: Option<&Entity<TextField>>,
        top: Pixels,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let panel = div()
            .id("overlay")
            .absolute()
            .top(top)
            .left((window.viewport_size().width - width) / 2.)
            .w(width)
            .occlude()
            .on_any_mouse_down(|_, _, cx| {
                cx.set_global(Clicked(None));
                cx.stop_propagation();
            })
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(look.border))
            .bg(rgb(look.overlay))
            .shadow_lg()
            .text_size(look.names())
            .text_color(rgb(look.text))
            .children(parts);
        div()
            .id(("overlay-area", cx.entity_id()))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::overlay_key))
            .on_key_up(cx.listener(Self::overlay_key_up))
            .when_some(field, field::edits)
            // A click beside it only closes it.
            .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                cx.set_global(Clicked(None));
                this.close_overlay(cx);
                cx.stop_propagation();
            }))
            .child(panel)
            .into_any_element()
    }
}

/// A small menu. Its rows are `choice`s.
pub(super) fn menu(id: &'static str, look: Look) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .w(px(190.))
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(look.border))
        .bg(rgb(look.overlay))
        .shadow_lg()
        .text_size(px(13.))
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(look.text))
}

/// One line of a menu, with a mark if it is chosen.
pub(super) fn choice(
    id: &'static str,
    title: &'static str,
    on: bool,
    look: Look,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(26.))
        .mx_1()
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .hover(|s| s.bg(rgb(look.sel)).text_color(rgb(look.sel_text)))
        .child(div().flex_none().w(px(12.)).children(on.then_some("✓")))
        .child(title)
}

/// One row in the list of an overlay.
pub(super) fn row(id: impl Into<gpui::ElementId>, on: bool, look: Look) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(row_height(look))
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .rounded(px(5.))
        .whitespace_nowrap()
        .when(on, |d| d.bg(rgb(look.sel)).text_color(rgb(look.sel_text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_leaves_the_bar_in_view() {
        // The usual window, one pane.
        assert_eq!(list_height(10, 26., 66., 542.), 268.);
        for (top, window) in [(66., 320.), (122., 320.), (150., 400.)] {
            let height = list_height(12, 26., top, window);
            assert!(
                top + FIELD + STRIP + height + 2. <= window - 28.,
                "{height}"
            );
        }
        // One row stays, even with the largest text.
        assert_eq!(list_height(12, 40., 140., 300.), 52.);
        assert_eq!(list_height(12, 40., 200., 300.), 48.);
    }
}
