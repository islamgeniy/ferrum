//! Letters typed into a list jump to a name. The filter hides names that do not
//! match. Neither changes the listing itself.
use super::{
    field::{self, TextField},
    *,
};
use ferrum::matching::loose;
use gpui::{Entity, Subscription, Task};
use std::time::Duration;

/// Letters clear themselves this long after the last key.
const EXPIRY: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub(super) struct Narrow {
    /// The names of the listing on screen, prepared once for comparing.
    names: Option<Vec<String>>,
    letters: String,
    expiry: Option<Task<()>>,
    filter: Option<Filter>,
}

struct Filter {
    field: Entity<TextField>,
    _watch: [Subscription; 2],
    /// The entries that match, in the order of the listing. None if nothing has
    /// been typed.
    rows: Option<Vec<usize>>,
}

/// The rows to jump to: names that start with the letters, or else names that
/// have them somewhere.
fn hits(names: &[String], rows: &[usize], letters: &str) -> Vec<usize> {
    let letters = loose(letters);
    let find = |test: &dyn Fn(&str) -> bool| -> Vec<usize> {
        let rows = rows.iter().enumerate();
        let found = rows.filter(|(_, &entry)| names.get(entry).is_some_and(|name| test(name)));
        found.map(|(row, _)| row).collect()
    };
    let start = find(&|name| name.starts_with(&letters));
    if start.is_empty() {
        find(&|name| name.contains(&letters))
    } else {
        start
    }
}

/// The entries whose names have `text` in them.
fn matching(names: &[String], text: &str) -> Vec<usize> {
    let text = loose(text);
    let names = names.iter().enumerate();
    let names = names.filter(|(_, name)| name.contains(&text));
    names.map(|(entry, _)| entry).collect()
}

/// Which entry to select while a filter shows `rows`. The selection stays if it
/// can. Otherwise a name that starts with the text is the best guess.
fn choose(names: &[String], rows: &[usize], selected: usize, text: &str) -> Option<usize> {
    if rows.contains(&selected) {
        return Some(selected);
    }
    let text = loose(text);
    let starts = |&&entry: &&usize| names.get(entry).is_some_and(|n| n.starts_with(&text));
    rows.iter().find(starts).or(rows.first()).copied()
}

impl Explorer {
    /// The rows of the filter, if one hides anything.
    pub(super) fn filtered(&self) -> Option<&Vec<usize>> {
        self.narrow.filter.as_ref()?.rows.as_ref()
    }

    pub(super) fn has_filter(&self) -> bool {
        self.narrow.filter.is_some()
    }

    /// How many rows the list has.
    pub(super) fn row_count(&self) -> usize {
        let all = || self.browser.current().map_or(0, |b| b.entries().len());
        self.filtered().map_or_else(all, Vec::len)
    }

    /// The entry in a row.
    pub(super) fn entry_in(&self, row: usize) -> usize {
        match self.filtered() {
            Some(rows) => rows.get(row).copied().unwrap_or(usize::MAX),
            None => row,
        }
    }

    /// The row of an entry. None if the filter hides it.
    pub(super) fn row_of(&self, entry: usize) -> Option<usize> {
        match self.filtered() {
            Some(rows) => rows.binary_search(&entry).ok(),
            None => (entry < self.row_count()).then_some(entry),
        }
    }

    /// The selected item. A hidden one is never selected, so that no command can
    /// act on something nobody sees.
    pub(super) fn selected_entry(&self) -> Option<&Entry> {
        self.row_of(self.selected)?;
        self.browser.current()?.entries().get(self.selected)
    }

    /// Bring the selected row into view.
    pub(super) fn scroll_to_selected(&self, strategy: ScrollStrategy) {
        if let Some(row) = self.row_of(self.selected) {
            self.scroll.scroll_to_item(row, strategy);
        }
    }

    fn select_row(&mut self, row: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        let entry = self.entry_in(row);
        if self.several.clear() | (self.selected != entry) {
            self.selected = entry;
            self.moved(cx);
        }
        self.scroll_to_selected(strategy);
        cx.notify();
    }

    fn prepare_names(&mut self) {
        if self.narrow.names.is_none() {
            let entries = self.browser.current().map_or(&[][..], Browser::entries);
            let names = entries.iter().map(|e| loose(&e.name.to_string_lossy()));
            self.narrow.names = Some(names.collect());
        }
    }

    fn hits(&mut self, letters: &str) -> Vec<usize> {
        self.prepare_names();
        let rows: Vec<_> = (0..self.row_count())
            .map(|row| self.entry_in(row))
            .collect();
        hits(self.narrow.names.as_deref().unwrap_or(&[]), &rows, letters)
    }

    /// Letters that were typed, and which of the matching rows is selected.
    pub(super) fn letters(&mut self) -> Option<(String, Option<usize>, usize)> {
        if self.narrow.letters.is_empty() {
            return None;
        }
        let letters = self.narrow.letters.clone();
        let hits = self.hits(&letters);
        let row = self.row_of(self.selected);
        let place = hits.iter().position(|&hit| Some(hit) == row);
        Some((letters, place, hits.len()))
    }

    pub(super) fn clear_letters(&mut self, cx: &mut Context<Self>) -> bool {
        self.narrow.expiry = None;
        let had = !self.narrow.letters.is_empty();
        if had {
            self.narrow.letters.clear();
            cx.notify();
        }
        had
    }

    /// Start the time over in which another letter continues the word.
    fn arm(&mut self, cx: &mut Context<Self>) {
        self.narrow.expiry = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(EXPIRY).await;
            let _ = view.update(cx, |this, cx| this.clear_letters(cx));
        }));
    }

    /// Go to a name that has these letters.
    fn jump(&mut self, letters: String, cx: &mut Context<Self>) {
        let first = letters.chars().count() == 1;
        let hits = self.hits(&letters);
        self.narrow.letters = letters;
        self.error = None;
        self.notice = None;
        let row = self.row_of(self.selected);
        // More letters keep the selected name while it still matches.
        let stays = !first && row.is_some_and(|row| hits.contains(&row));
        if let (Some(&hit), false) = (hits.first(), stays) {
            self.select_row(hit, ScrollStrategy::Center, cx);
        }
        self.arm(cx);
        cx.notify();
    }

    /// A key that writes something. True if it went to the letters. The filter
    /// gets its text from the input system instead.
    pub(super) fn type_letter(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if self.has_filter() || text == "/" || text.chars().any(char::is_control) {
            return false;
        }
        self.jump(format!("{}{text}", self.narrow.letters), cx);
        true
    }

    /// Space belongs to a name if one goes on with it. Otherwise it previews.
    /// Some(false) leaves it to the text field of the filter.
    pub(super) fn type_space(&mut self, cx: &mut Context<Self>) -> Option<bool> {
        if !self.narrow.letters.is_empty() {
            let longer = format!("{} ", self.narrow.letters);
            if self.hits(&longer).is_empty() {
                self.clear_letters(cx);
                return None;
            }
            self.jump(longer, cx);
            return Some(true);
        }
        let text = self.narrow.filter.as_ref()?.field.read(cx).text();
        if text.is_empty() {
            return None;
        }
        let longer = format!("{text} ");
        self.prepare_names();
        let names = self.narrow.names.as_deref().unwrap_or(&[]);
        (!matching(names, &longer).is_empty()).then_some(false)
    }

    /// Backspace takes back a letter. True if there was something to take back.
    pub(super) fn erase(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if self.narrow.letters.is_empty() {
            return self.filter_key(key, cx);
        }
        let mut letters = std::mem::take(&mut self.narrow.letters);
        letters.pop();
        if letters.is_empty() {
            self.clear_letters(cx);
            cx.notify();
        } else {
            self.jump(letters, cx);
        }
        true
    }

    /// An editing key for the filter. True if there is one.
    pub(super) fn filter_key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(filter) = &self.narrow.filter else {
            return false;
        };
        let field = filter.field.clone();
        field.update(cx, |field, cx| field.key(key, cx));
        true
    }

    /// The input system has the keys until a word is accepted.
    pub(super) fn composing(&self, cx: &App) -> bool {
        let filter = self.narrow.filter.as_ref();
        filter.is_some_and(|filter| filter.field.read(cx).composing())
    }

    /// Up, Down, Page Up and so on. Letters limit single steps to names that
    /// match. With Shift, everything on the way is selected too.
    pub(super) fn move_by(&mut self, step: isize, shift: bool, cx: &mut Context<Self>) {
        let Some(last) = self.row_count().checked_sub(1) else {
            return;
        };
        self.error = None;
        let row = self.row_of(self.selected).unwrap_or(0);
        let strategy = if step > 0 {
            ScrollStrategy::Bottom
        } else {
            ScrollStrategy::Top
        };
        let next = row.saturating_add_signed(step).min(last);
        if shift {
            self.extend_to(self.entry_in(next), cx);
            return self.scroll_to_selected(strategy);
        }
        if matches!(step, 1 | -1) && !self.narrow.letters.is_empty() {
            let letters = self.narrow.letters.clone();
            let hits = self.hits(&letters);
            let next = if step > 0 {
                hits.iter().find(|&&hit| hit > row)
            } else {
                hits.iter().rev().find(|&&hit| hit < row)
            };
            if let Some(&next) = next {
                self.arm(cx);
                return self.select_row(next, strategy, cx);
            }
        }
        self.clear_letters(cx);
        self.moved(cx);
        self.select_row(next, strategy, cx);
    }

    /// How many rows are on screen, less one to keep the place.
    pub(super) fn page(&self, cx: &App) -> isize {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        ((height / px(look(cx).row())) as isize - 1).max(1)
    }

    /// Show the filter, or select its text if it is there already.
    pub(super) fn open_filter(&mut self, cx: &mut Context<Self>) {
        self.clear_letters(cx);
        if let Some(filter) = &self.narrow.filter {
            let field = filter.field.clone();
            return field.update(cx, |field, cx| field.select_all(cx));
        }
        let (field, watch) = overlay::field(cx, |this, cx| {
            this.error = None;
            this.notice = None;
            this.apply_filter(cx);
            this.scroll_to_selected(ScrollStrategy::Center);
        });
        self.narrow.filter = Some(Filter {
            field,
            _watch: watch,
            rows: None,
        });
        cx.notify();
    }

    pub(super) fn close_filter(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.narrow.filter.take().is_some();
        if had {
            self.item_menu = None;
            self.scroll_to_selected(ScrollStrategy::Center);
            cx.notify();
        }
        had
    }

    /// Find the rows for the text of the filter, and keep one of them selected.
    pub(super) fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let Some(filter) = &self.narrow.filter else {
            return;
        };
        let text = filter.field.read(cx).text().to_owned();
        self.item_menu = None;
        self.prepare_names();
        let names = self.narrow.names.as_deref().unwrap_or(&[]);
        let rows = (!text.is_empty()).then(|| matching(names, &text));
        if let Some(rows) = &rows {
            let kept = self.several.narrow(self.selected, rows);
            if let Some(entry) = kept.or_else(|| choose(names, rows, self.selected, &text)) {
                self.selected = entry;
            }
        }
        if let Some(filter) = &mut self.narrow.filter {
            filter.rows = rows;
        }
        cx.notify();
    }

    /// Another listing arrived. A filter stays while the folder is the same.
    pub(super) fn listing_changed(&mut self, same_folder: bool, cx: &mut Context<Self>) {
        self.narrow.names = None;
        if same_folder {
            self.apply_filter(cx);
        } else {
            self.clear_letters(cx);
            self.narrow.filter = None;
        }
    }

    /// The text of the filter, for the note in an empty list.
    pub(super) fn filter_text(&self, cx: &App) -> Option<String> {
        let filter = self.narrow.filter.as_ref()?;
        let text = filter.field.read(cx).text();
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// Text from the clipboard goes into the filter, if there is one.
    pub(super) fn paste_into_filter(&mut self, cx: &mut Context<Self>) -> bool {
        self.filter_key(&commands::parse("cmd-v"), cx)
    }

    /// Let the Edit menu select, copy and paste files. Cut is for the text of the
    /// filter.
    pub(super) fn list_edits<E: InteractiveElement>(&self, view: E, cx: &mut Context<Self>) -> E {
        if self.has_overlay() {
            return view;
        }
        if let Some(name) = self.naming_field() {
            return field::edits(view, name);
        }
        let view = view
            .on_action(cx.listener(|this, _: &menu::SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &menu::Copy, _, cx| this.copy_files(cx)))
            .on_action(cx.listener(|this, _: &menu::Paste, _, cx| this.paste(cx)));
        match &self.narrow.filter {
            Some(filter) => field::cuts(view, &filter.field),
            None => view,
        }
    }

    /// What replaces the title of the name column while letters or a filter are
    /// in use.
    pub(super) fn narrow_title(&mut self, cx: &App) -> Option<gpui::Div> {
        let look = look(cx);
        let line = || {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap(px(6.))
                .text_color(rgb(look.text2))
        };
        let count = |text: String| div().flex_none().pr(px(10.)).child(text);
        let none = "No match";
        if let Some((letters, place, all)) = self.letters() {
            let text = match place {
                Some(place) => format!("{} of {}", bar::grouped(place + 1), bar::grouped(all)),
                None => none.into(),
            };
            let color = if all > 0 { look.text } else { look.danger };
            return Some(
                line()
                    .child(div().flex_none().child("Go to"))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(color))
                            .child(letters),
                    )
                    .child(count(text)),
            );
        }
        let filter = self.narrow.filter.as_ref()?;
        let all = self.browser.current().map_or(0, |b| b.entries().len());
        let text = match &filter.rows {
            None => String::new(),
            Some(rows) if rows.is_empty() => none.into(),
            Some(rows) => format!("{} of {}", bar::grouped(rows.len()), bar::grouped(all)),
        };
        let active = !self.has_overlay() && self.naming.is_none();
        Some(
            line()
                .child(icon(Icon::Filter, 12., look.accent))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w(px(40.))
                        .h_full()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(field::view(
                            &filter.field,
                            &self.focus,
                            active,
                            "Filter by name",
                            look,
                        )),
                )
                .child(count(text)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| loose(name)).collect()
    }

    #[test]
    fn letters_prefer_names_that_start_with_them() {
        let names = names(&["Archive", "my report", "Report 1", "Résumé", "report 2"]);
        let all: Vec<_> = (0..names.len()).collect();
        assert_eq!(hits(&names, &all, "re"), [2, 3, 4]);
        assert_eq!(hits(&names, &all, "RES"), [3]);
        assert_eq!(hits(&names, &all, "report "), [2, 4]);
        // Nothing starts with this, so the middle counts.
        assert_eq!(hits(&names, &all, "chiv"), [0]);
        assert!(hits(&names, &all, "zzz").is_empty());
        // Rows count within what the filter shows.
        assert_eq!(hits(&names, &[1, 2, 4], "re"), [1, 2]);
    }

    #[test]
    fn the_filter_keeps_the_selection_if_it_can() {
        let names = names(&["Archive", "my report", "Report 1", "notes"]);
        let rows = matching(&names, "REPORT");
        assert_eq!(rows, [1, 2]);
        assert_eq!(choose(&names, &rows, 1, "report"), Some(1));
        assert_eq!(choose(&names, &rows, 3, "report"), Some(2));
        assert_eq!(choose(&names, &rows, 3, "port"), Some(1));
        assert_eq!(choose(&names, &[], 3, "x"), None);
    }
}
