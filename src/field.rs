//! A text field on one line. macOS sends it text through the input system, so
//! accents, Japanese and the emoji picker work as in other apps.
use super::{menu, theme::Look, *};
use gpui::{
    canvas, fill, point, size, ClipboardItem, ContentMask, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, Keystroke, MouseMoveEvent, Point, ShapedLine, TextRun,
    UTF16Selection, UnderlineStyle,
};
use objc2::rc::autoreleasepool;
use objc2_foundation::NSString;
use std::ops::Range;

/// How far a key moves the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    /// What people see as one character, such as é or a flag.
    Character,
    Word,
    Line,
}

/// Text with a cursor. Positions are in bytes, and always between characters.
/// macOS counts in UTF-16 instead.
#[derive(Clone, Debug, Default)]
struct Line {
    text: String,
    selected: Range<usize>,
    /// The cursor is at the start of the selection.
    reversed: bool,
    /// Text that is still being composed, such as kana before it becomes kanji.
    marked: Option<Range<usize>>,
}

/// Text that fits on one line. A copied path often ends with a line break.
fn clean(text: &str) -> String {
    let text = text.trim_end_matches(['\n', '\r']).chars();
    let text = text.map(|c| {
        if matches!(c, '\n' | '\r' | '\t') {
            ' '
        } else {
            c
        }
    });
    // macOS uses this private range for arrows and other function keys.
    text.filter(|c| !c.is_control() && !('\u{f700}'..='\u{f8fe}').contains(c))
        .collect()
}

fn to_bytes(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, c) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += c.len_utf16();
    }
    text.len()
}

fn to_units(text: &str, bytes: usize) -> usize {
    text[..bytes].encode_utf16().count()
}

fn in_word(c: char) -> bool {
    // An accent that is stored on its own belongs to the letter before it.
    c.is_alphanumeric() || matches!(c, '\u{300}'..='\u{36f}' | '\u{3099}' | '\u{309a}')
}

impl Line {
    fn cursor(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn units(&self, range: &Range<usize>) -> Range<usize> {
        to_units(&self.text, range.start)..to_units(&self.text, range.end)
    }

    fn bytes(&self, range: &Range<usize>) -> Range<usize> {
        let start = to_bytes(&self.text, range.start);
        start..to_bytes(&self.text, range.end).max(start)
    }

    /// Put `text` in place of `range`, or of the text being composed, or of the
    /// selection. Returns where it starts.
    fn put(&mut self, range: Option<Range<usize>>, text: &str) -> usize {
        let range = range
            .map(|range| self.bytes(&range))
            .or(self.marked.take())
            .unwrap_or(self.selected.clone());
        self.text.replace_range(range.clone(), text);
        self.marked = None;
        self.place(range.start + text.len());
        range.start
    }

    fn insert(&mut self, range: Option<Range<usize>>, text: &str) {
        self.put(range, &clean(text));
    }

    /// Show text that is still being composed. `selected` counts from its start.
    fn compose(&mut self, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>) {
        let start = self.put(range, text);
        if text.is_empty() {
            return;
        }
        self.marked = Some(start..start + text.len());
        if let Some(selected) = selected {
            let from = to_bytes(text, selected.start);
            let to = to_bytes(text, selected.end).max(from);
            self.selected = start + from..start + to;
        }
    }

    fn place(&mut self, at: usize) {
        self.selected = at..at;
        self.reversed = false;
    }

    fn extend(&mut self, to: usize) {
        let anchor = if self.reversed {
            self.selected.end
        } else {
            self.selected.start
        };
        self.selected = anchor.min(to)..anchor.max(to);
        self.reversed = to < anchor;
    }

    /// The whole character around this position.
    fn character(&self, at: usize) -> Range<usize> {
        if at >= self.text.len() {
            return self.text.len()..self.text.len();
        }
        let units = to_units(&self.text, at);
        let range = autoreleasepool(|_| {
            NSString::from_str(&self.text).rangeOfComposedCharacterSequenceAtIndex(units)
        });
        self.bytes(&(range.location..range.location + range.length))
    }

    /// Where a step from the cursor ends.
    fn next(&self, unit: Unit, forward: bool) -> usize {
        let at = self.cursor();
        match (unit, forward) {
            (Unit::Line, true) => self.text.len(),
            (Unit::Line, false) => 0,
            (Unit::Character, true) => self.character(at).end,
            (Unit::Character, false) => {
                let before = self.text[..at].char_indices().next_back();
                before.map_or(0, |(before, _)| self.character(before).start)
            }
            (Unit::Word, true) => {
                let rest = &self.text[at..];
                let start = rest.find(in_word).unwrap_or(rest.len());
                let end = rest[start..].find(|c| !in_word(c));
                end.map_or(self.text.len(), |end| at + start + end)
            }
            (Unit::Word, false) => {
                let end = self.text[..at].trim_end_matches(|c| !in_word(c));
                end.trim_end_matches(in_word).len()
            }
        }
    }

    fn step(&mut self, unit: Unit, forward: bool, extend: bool) {
        if extend {
            self.extend(self.next(unit, forward));
        } else if unit == Unit::Character && !self.selected.is_empty() {
            // An arrow key goes to that end of the selection.
            self.place(if forward {
                self.selected.end
            } else {
                self.selected.start
            });
        } else {
            self.place(self.next(unit, forward));
        }
    }

    fn delete(&mut self, unit: Unit, forward: bool) {
        if self.selected.is_empty() {
            self.extend(self.next(unit, forward));
        }
        self.text.replace_range(self.selected.clone(), "");
        self.place(self.selected.start);
    }

    fn select_word(&mut self, at: usize) {
        let (before, after) = self.text.split_at(at);
        let start = before.trim_end_matches(in_word).len();
        let end = after.find(|c| !in_word(c)).unwrap_or(after.len());
        self.selected = start..at + end;
        self.reversed = false;
    }

    fn select_all(&mut self) {
        self.selected = 0..self.text.len();
        self.reversed = false;
    }
}

/// The text is different now. This waits until text is no longer being composed.
pub(super) struct Changed;

#[derive(Default)]
pub(super) struct TextField {
    line: Line,
    /// What was last reported.
    text: String,
    layout: Option<ShapedLine>,
    bounds: Bounds<Pixels>,
    /// How far a long line is moved to the left.
    scroll: Pixels,
}

impl EventEmitter<Changed> for TextField {}

impl TextField {
    /// The text without anything that is still being composed.
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    /// The input system has the keys now. Return, for one, accepts a word.
    pub(super) fn composing(&self) -> bool {
        self.line.marked.is_some()
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if !self.composing() && self.text != self.line.text {
            self.text.clone_from(&self.line.text);
            cx.emit(Changed);
        }
        cx.notify();
    }

    /// Replace everything, with the cursor at the end.
    pub(super) fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.line.marked = None;
        self.line.select_all();
        self.line.insert(None, text);
        self.changed(cx);
    }

    /// Select a part of the text, with the cursor at its end.
    pub(super) fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.line.marked = None;
        self.line.selected = range;
        self.line.reversed = false;
        self.changed(cx);
    }

    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.line.marked = None;
        self.line.select_all();
        self.changed(cx);
    }

    fn copy(&self, cx: &mut Context<Self>) {
        let text = &self.line.text[self.line.selected.clone()];
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        self.line.insert(None, "");
        self.changed(cx);
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|clip| clip.text()) {
            self.line.insert(None, &text);
            self.changed(cx);
        }
    }

    /// Handle a key that edits. Letters are left to the input system.
    pub(super) fn key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let keys = key.modifiers;
        if keys.control {
            return false;
        }
        let unit = match (keys.platform, keys.alt) {
            (true, true) => return false,
            (true, _) => Unit::Line,
            (_, true) => Unit::Word,
            _ => Unit::Character,
        };
        match key.key.as_str() {
            "left" | "right" => {
                self.line.marked = None;
                self.line.step(unit, key.key == "right", keys.shift);
            }
            "home" | "end" => {
                self.line.marked = None;
                self.line.step(Unit::Line, key.key == "end", keys.shift);
            }
            "backspace" | "delete" => {
                self.line.marked = None;
                self.line.delete(unit, key.key == "delete");
            }
            "a" if keys.platform && !keys.shift => self.select_all(cx),
            "c" if keys.platform && !keys.shift => self.copy(cx),
            "x" if keys.platform && !keys.shift => self.cut(cx),
            "v" if keys.platform && !keys.shift => self.paste(cx),
            _ => return false,
        }
        self.changed(cx);
        true
    }

    fn index(&self, at: Point<Pixels>) -> usize {
        let line = self.layout.as_ref().filter(|_| !self.line.text.is_empty());
        let x = at.x - self.bounds.left() + self.scroll;
        let index = line.map_or(0, |line| line.closest_index_for_x(x));
        // The text may have changed since it was drawn.
        let index = index.min(self.line.text.len());
        self.line.character(index).start
    }

    fn press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let at = self.index(event.position);
        self.line.marked = None;
        match event.click_count {
            1 if event.modifiers.shift => self.line.extend(at),
            1 => self.line.place(at),
            2 => self.line.select_word(at),
            _ => self.line.select_all(),
        }
        self.changed(cx);
    }

    fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.dragging() && !self.composing() {
            self.line.extend(self.index(event.position));
            cx.notify();
        }
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.line.bytes(&range);
        *adjusted = Some(self.line.units(&range));
        Some(self.line.text[range].into())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.line.units(&self.line.selected),
            reversed: self.line.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.line
            .marked
            .as_ref()
            .map(|range| self.line.units(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.line.marked = None;
        self.changed(cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line.insert(range, text);
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line.compose(range, text, selected);
        self.changed(cx);
    }

    /// Where macOS puts its list of candidates.
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.layout.as_ref()?;
        let range = self.line.bytes(&range);
        let x = |at| bounds.left() + line.x_for_index(at) - self.scroll;
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(to_units(&self.line.text, self.index(at)))
    }
}

/// How far to move a line so that the cursor is in view.
fn scrolled(old: Pixels, cursor: Pixels, width: Pixels, room: Pixels) -> Pixels {
    let most = (width - room).max(px(0.));
    old.min(cursor).max(cursor - room).clamp(px(0.), most)
}

fn paint(
    field: &Entity<TextField>,
    focus: Option<&FocusHandle>,
    hint: &'static str,
    look: Look,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    const CURSOR: Pixels = px(1.5);
    let Line {
        text,
        selected,
        marked,
        ..
    } = field.read(cx).line.clone();
    let cursor = field.read(cx).line.cursor();
    let style = window.text_style();
    let run = |len, marked: bool| TextRun {
        len,
        font: style.font(),
        color: rgb(if text.is_empty() {
            look.text2
        } else {
            look.text
        })
        .into(),
        background_color: None,
        underline: marked.then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(rgb(look.accent).into()),
            wavy: false,
        }),
        strikethrough: None,
    };
    let runs: Vec<_> = if text.is_empty() {
        vec![run(hint.len(), false)]
    } else {
        let marked = marked.unwrap_or(0..0);
        let parts = [
            (marked.start, false),
            (marked.len(), true),
            (text.len() - marked.end, false),
        ];
        let parts = parts.into_iter().filter(|(len, _)| *len > 0);
        parts.map(|(len, marked)| run(len, marked)).collect()
    };
    let empty = text.is_empty();
    let shown = if empty { hint.into() } else { text.into() };
    let font_size = style.font_size.to_pixels(window.rem_size());
    let line = window
        .text_system()
        .shape_line(shown, font_size, &runs, None);
    let x = |at| if empty { px(0.) } else { line.x_for_index(at) };
    let scroll = if empty {
        px(0.)
    } else {
        let room = bounds.size.width - CURSOR;
        scrolled(field.read(cx).scroll, x(cursor), line.width, room)
    };

    if let Some(focus) = focus {
        window.handle_input(focus, ElementInputHandler::new(bounds, field.clone()), cx);
    }
    let height = window.line_height();
    let origin = point(bounds.left() - scroll, bounds.center().y - height / 2.);
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let mark = |from, width| Bounds::new(origin + point(from, px(0.)), size(width, height));
        if !selected.is_empty() {
            let (from, to) = (x(selected.start), x(selected.end));
            window.paint_quad(fill(mark(from, to - from), rgb(look.mark)));
        }
        // Keep the hint clear of the cursor.
        let start = origin + point(if empty { px(2.) } else { px(0.) }, px(0.));
        // A glyph that cannot be drawn must not take the window down.
        let _ = line.paint(start, height, window, cx);
        if selected.is_empty() && focus.is_some_and(|focus| focus.is_focused(window)) {
            window.paint_quad(fill(mark(x(cursor), CURSOR), rgb(look.accent)));
        }
    });
    field.update(cx, |field, _| {
        field.layout = Some(line);
        field.bounds = bounds;
        field.scroll = scroll;
    });
}

/// The field, as wide as there is room. `focus` belongs to the view around it.
/// Only one field in a view can be `active` and get text.
pub(super) fn view(
    field: &Entity<TextField>,
    focus: &FocusHandle,
    active: bool,
    hint: &'static str,
    look: Look,
) -> impl IntoElement {
    let (press, drag, drawn) = (field.clone(), field.clone(), field.clone());
    let focus = active.then(|| focus.clone());
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            press.update(cx, |field, cx| field.press(event, cx))
        })
        .on_mouse_move(move |event, _, cx| drag.update(cx, |field, cx| field.drag(event, cx)))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    self::paint(&drawn, focus.as_ref(), hint, look, bounds, window, cx)
                },
            )
            .size_full(),
        )
}

/// Let the Edit menu act on the field. `view` is the element that has the focus.
/// The keys come through `TextField::key`.
pub(super) fn edits<E: InteractiveElement>(view: E, field: &Entity<TextField>) -> E {
    let (copy, paste, all) = (field.clone(), field.clone(), field.clone());
    cuts(view, field)
        .on_action(move |_: &menu::Copy, _, cx| copy.update(cx, |field, cx| field.copy(cx)))
        .on_action(move |_: &menu::Paste, _, cx| paste.update(cx, |field, cx| field.paste(cx)))
        .on_action(move |_: &menu::SelectAll, _, cx| {
            all.update(cx, |field, cx| field.select_all(cx))
        })
}

/// Only Cut, where the other actions of the Edit menu are about files.
pub(super) fn cuts<E: InteractiveElement>(view: E, field: &Entity<TextField>) -> E {
    let cut = field.clone();
    view.on_action(move |_: &menu::Cut, _, cx| cut.update(cx, |field, cx| field.cut(cx)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Line {
        let mut line = Line::default();
        line.insert(None, text);
        line
    }

    #[test]
    fn japanese_is_composed_and_then_accepted() {
        let mut line = line("2026 📁 ");
        // Each key replaces what is being composed.
        for text in ["ｔ", "と", "とう", "とうk", "とうきょう"] {
            let end = text.encode_utf16().count();
            line.compose(None, text, Some(end..end));
            assert_eq!(line.text, format!("2026 📁 {text}"));
            assert_eq!(line.cursor(), line.text.len());
        }
        // macOS counts in UTF-16, where the folder takes two.
        let marked = line.marked.clone().unwrap();
        assert_eq!(line.units(&marked), 8..13);
        // The candidate has its first clause selected.
        line.compose(None, "東京", Some(0..1));
        assert_eq!(&line.text[line.selected.clone()], "東");
        line.insert(None, "東京");
        assert_eq!((line.text.as_str(), line.marked), ("2026 📁 東京", None));
        assert_eq!(line.selected, line.text.len()..line.text.len());
    }

    #[test]
    fn composing_in_the_middle_keeps_the_text_around_it() {
        let mut line = line("日本語");
        line.step(Unit::Character, false, false);
        line.compose(None, "か", Some(1..1));
        line.compose(None, "かな", Some(1..2));
        assert_eq!(line.text, "日本かな語");
        assert_eq!(&line.text[line.selected.clone()], "な");
        // Escape takes it back.
        line.compose(None, "", None);
        assert_eq!((line.text.as_str(), line.marked.clone()), ("日本語", None));
        assert_eq!(line.cursor(), "日本".len());
    }

    #[test]
    fn accents_replace_the_letter_they_belong_to() {
        // ⌥E, then E.
        let mut dead = line("caf");
        dead.compose(None, "´", Some(1..1));
        dead.insert(None, "é");
        assert_eq!((dead.text.as_str(), dead.marked), ("café", None));
        // Holding E and choosing an accent names the letter to replace.
        let mut held = line("🦀 cafe");
        held.insert(Some(6..7), "é");
        assert_eq!(held.text, "🦀 café");
        // The end of a pair or of the text is never cut.
        held.insert(Some(1..99), "");
        assert_eq!(held.text, "🦀");
    }

    #[test]
    fn keys_move_and_delete_whole_characters() {
        // An accent stored on its own, a family and a flag.
        for character in [
            "e\u{301}",
            "👨\u{200d}👩\u{200d}👧",
            "🇺🇿",
            "が",
            "か\u{3099}",
        ] {
            let mut line = line(&format!("a{character}b"));
            line.step(Unit::Character, false, false);
            line.step(Unit::Character, false, false);
            assert_eq!(line.cursor(), 1, "{character}");
            line.step(Unit::Character, true, false);
            assert_eq!(line.cursor(), 1 + character.len(), "{character}");
            line.delete(Unit::Character, false);
            assert_eq!(line.text, "ab", "{character}");
        }
        let mut line = line("one");
        line.step(Unit::Line, false, false);
        line.delete(Unit::Character, false);
        line.step(Unit::Character, false, false);
        assert_eq!((line.text.as_str(), line.cursor()), ("one", 0));
        line.delete(Unit::Character, true);
        assert_eq!(line.text, "ne");
    }

    #[test]
    fn words_and_selections_follow_the_keys() {
        let mut line = line("new Project-Plan 2.pdf");
        for start in ["pdf", "2.pdf", "Plan 2.pdf", "Project-Plan 2.pdf"] {
            line.step(Unit::Word, false, false);
            assert_eq!(&line.text[line.cursor()..], start);
        }
        line.step(Unit::Word, true, true);
        assert_eq!(&line.text[line.selected.clone()], "Project");
        // Going back past the start turns the selection around.
        line.step(Unit::Line, false, true);
        assert_eq!(&line.text[line.selected.clone()], "new ");
        assert!(line.reversed);
        line.step(Unit::Character, true, false);
        assert_eq!((line.cursor(), line.selected.is_empty()), (4, true));
        line.delete(Unit::Word, true);
        assert_eq!(line.text, "new -Plan 2.pdf");
        line.select_word(6);
        assert_eq!(&line.text[line.selected.clone()], "Plan");
        line.select_all();
        line.insert(None, "x");
        assert_eq!(line.text, "x");
    }

    #[test]
    fn text_stays_on_one_line() {
        assert_eq!(clean("/Users/me/Work\n"), "/Users/me/Work");
        assert_eq!(clean("two\nlines\tand\u{7}\u{f700}"), "two lines and");
        assert_eq!(clean("全角\u{3000}空白"), "全角\u{3000}空白");
    }

    #[test]
    fn a_long_line_follows_the_cursor() {
        let at = |old: f32, cursor: f32, width: f32| {
            f32::from(scrolled(px(old), px(cursor), px(width), px(100.)))
        };
        assert_eq!(at(0., 40., 60.), 0.);
        assert_eq!(at(0., 250., 250.), 150.);
        assert_eq!(at(150., 200., 250.), 150.);
        assert_eq!(at(150., 20., 250.), 20.);
        // Deleting text closes the gap at the end.
        assert_eq!(at(150., 120., 120.), 20.);
    }
}
