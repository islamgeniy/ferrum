//! Several selected items. `Explorer.selected` is the one that keys move from,
//! the cursor, and it is always one of them. A hidden item never is.
use super::*;
use gpui::Modifiers;
use std::{collections::HashMap, ffi::OsString};

#[derive(Debug, Default, PartialEq)]
pub(super) struct Several {
    /// Every selected entry, in the order of the listing. Empty while only the
    /// one at the cursor is selected.
    all: Vec<usize>,
    range: Option<Range>,
}

/// What Shift selects. It grows and shrinks until something else is selected.
#[derive(Debug, PartialEq)]
struct Range {
    from: usize,
    /// Entries that were selected before it began, and stay so.
    kept: Vec<usize>,
}

/// The names and inodes of selected items, to find them in another listing.
pub(super) type Known = HashMap<OsString, u64>;

/// The entries from one to another, in either direction. `rows` are those that a
/// filter shows, if there is one.
fn between(a: usize, b: usize, rows: Option<&[usize]>) -> Vec<usize> {
    let (first, last) = (a.min(b), a.max(b));
    match rows {
        None => (first..=last).collect(),
        Some(rows) => {
            let start = rows.partition_point(|&row| row < first);
            let end = rows.partition_point(|&row| row <= last);
            rows[start..end].to_vec()
        }
    }
}

impl Several {
    /// Go back to the one item at the cursor. True if there were more.
    pub(super) fn clear(&mut self) -> bool {
        self.range = None;
        !std::mem::take(&mut self.all).is_empty()
    }

    fn set(&mut self, all: Vec<usize>) {
        self.range = None;
        self.all = if all.len() > 1 { all } else { Vec::new() };
    }

    /// How many items are selected, or 0 if it is only the one at the cursor.
    pub(super) fn count(&self) -> usize {
        self.all.len()
    }

    pub(super) fn has(&self, entry: usize) -> bool {
        self.all.binary_search(&entry).is_ok()
    }

    fn nearest(&self, entry: usize) -> Option<usize> {
        let all = self.all.iter().copied();
        all.min_by_key(|other| other.abs_diff(entry))
    }

    /// Select up to `to`, from where Shift was first used.
    fn extend(&mut self, cursor: usize, to: usize, rows: Option<&[usize]>) {
        let range = self.range.take().unwrap_or_else(|| Range {
            from: cursor,
            kept: self.all.clone(),
        });
        let mut all = [range.kept.as_slice(), &between(range.from, to, rows)].concat();
        all.sort();
        all.dedup();
        self.set(all);
        self.range = Some(range);
    }

    /// Add an entry, or take it out. Returns the new cursor. The last selected
    /// entry stays.
    fn toggle(&mut self, cursor: usize, entry: usize) -> usize {
        let mut all = std::mem::take(&mut self.all);
        if all.is_empty() {
            all.push(cursor);
        }
        let mut next = entry;
        match all.binary_search(&entry) {
            Err(at) => all.insert(at, entry),
            Ok(at) if all.len() > 1 => {
                all.remove(at);
                self.all.clone_from(&all);
                let from = if entry == cursor { entry } else { cursor };
                next = self.nearest(from).unwrap_or(entry);
            }
            Ok(_) => {}
        }
        self.set(all);
        next
    }

    /// Leave out what is not in `rows`. Returns the new cursor, or None if nothing
    /// is left or only one item was selected.
    pub(super) fn narrow(&mut self, cursor: usize, rows: &[usize]) -> Option<usize> {
        let count = self.all.len();
        self.all.retain(|entry| rows.binary_search(entry).is_ok());
        let next = self.nearest(cursor);
        if self.all.len() != count {
            let all = std::mem::take(&mut self.all);
            self.set(all);
        }
        next
    }

    pub(super) fn known(&self, listing: Option<&Browser>) -> Known {
        let entries = listing.map_or(&[][..], Browser::entries);
        let all = self.all.iter().filter_map(|&entry| entries.get(entry));
        all.map(|entry| (entry.name.clone(), entry.inode)).collect()
    }

    /// Find the same items in a new listing. One that was renamed, replaced or
    /// removed is no longer selected, and nothing takes its place. `landing` is
    /// where the cursor would be without them. Returns the new cursor.
    pub(super) fn find(&mut self, known: Known, landing: usize, entries: &[Entry]) -> usize {
        let same = |entry: &Entry| known.get(&entry.name) == Some(&entry.inode);
        self.all = match known.is_empty() {
            true => Vec::new(),
            false => (0..entries.len()).filter(|&i| same(&entries[i])).collect(),
        };
        let next = self.nearest(landing).unwrap_or(landing);
        let all = std::mem::take(&mut self.all);
        self.set(all);
        next
    }
}

/// How many items these are and how large they are, for the bar.
pub(super) fn summary<'a>(items: impl Iterator<Item = &'a Entry>) -> (String, String) {
    let (mut count, mut size) = (0, None);
    let (mut folders, mut waiting) = (false, false);
    for item in items {
        count += 1;
        folders |= item.kind.is_dir();
        if item.kind.is_file() {
            waiting |= item.size.is_none();
            let more = item.size.unwrap_or(0);
            size = Some(size.unwrap_or(0_u64).saturating_add(more));
        }
    }
    // A folder has no size of its own. A sum that is still growing is no answer.
    let size = size.filter(|_| !waiting).map(columns::bytes);
    let size = size.map(|size| match folders {
        true => format!("{size} without folders"),
        false => size,
    });
    let count = format!("{} selected", bar::items(count));
    (count, size.unwrap_or_default())
}

impl Explorer {
    pub(super) fn has_several(&self) -> bool {
        !self.several.all.is_empty()
    }

    pub(super) fn is_selected(&self, entry: usize) -> bool {
        self.selected == entry || self.several.has(entry)
    }

    /// Every selected item, in the order of the list. As with `selected_entry`,
    /// one that the filter hides is never among them.
    pub(super) fn selection(&self) -> impl Iterator<Item = &Entry> + '_ {
        let entries = self.browser.current().map_or(&[][..], Browser::entries);
        let one = self.selected_entry().filter(|_| !self.has_several());
        // Both are sorted, so walk through them side by side.
        let mut rows = self.filtered().map(|rows| rows.iter().peekable());
        let shown = self.several.all.iter().filter(move |entry| {
            rows.as_mut().is_none_or(|rows| {
                while rows.next_if(|row| row < entry).is_some() {}
                rows.peek() == Some(entry)
            })
        });
        let several = shown.filter_map(|&entry| entries.get(entry));
        one.into_iter().chain(several)
    }

    /// Select the same items in the listing that just arrived.
    pub(super) fn select_known(&mut self, known: Known, landing: usize) {
        let entries = self.browser.current().map_or(&[][..], Browser::entries);
        self.selected = self.several.find(known, landing, entries);
    }

    /// Select this item and nothing else.
    pub(super) fn select_only(&mut self, entry: usize, cx: &mut Context<Self>) {
        if self.several.clear() | (self.selected != entry) {
            self.selected = entry;
            self.clear_letters(cx);
            self.moved(cx);
            cx.notify();
        }
    }

    /// Select everything up to this item, from where Shift was first used.
    pub(super) fn extend_to(&mut self, entry: usize, cx: &mut Context<Self>) {
        let mut several = std::mem::take(&mut self.several);
        several.extend(self.selected, entry, self.filtered().map(Vec::as_slice));
        self.several = several;
        self.selected = entry;
        self.clear_letters(cx);
        self.moved(cx);
        cx.notify();
    }

    /// A click on a row. Shift extends the selection, and ⌘ adds an item or takes
    /// it out.
    pub(super) fn click_row(&mut self, entry: usize, keys: Modifiers, cx: &mut Context<Self>) {
        if keys.shift {
            self.extend_to(entry, cx);
        } else if keys.platform {
            self.selected = self.several.toggle(self.selected, entry);
            self.clear_letters(cx);
            self.moved(cx);
            cx.notify();
        } else {
            self.select_only(entry, cx);
        }
    }

    /// A right-click. On a selected item it leaves all of them selected.
    pub(super) fn point_at(&mut self, entry: usize, cx: &mut Context<Self>) {
        if !self.several.has(entry) {
            return self.select_only(entry, cx);
        }
        self.several.range = None;
        if self.selected != entry {
            self.selected = entry;
            self.moved(cx);
        }
    }

    /// Select all that the list shows.
    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.row_count() == 0 {
            return;
        }
        let shown = self.filtered().cloned();
        let all = shown.unwrap_or_else(|| (0..self.row_count()).collect());
        self.several.set(all);
        self.clear_letters(cx);
        self.moved(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(all: &[usize]) -> Several {
        Several {
            all: all.to_vec(),
            range: None,
        }
    }

    #[test]
    fn a_range_grows_shrinks_and_turns_around() {
        let mut several = Several::default();
        several.extend(3, 5, None);
        assert_eq!(several.all, [3, 4, 5]);
        several.extend(5, 4, None);
        assert_eq!(several.all, [3, 4]);
        // Back at its start, one item is selected. The range goes on from there.
        several.extend(4, 3, None);
        assert!(several.all.is_empty());
        several.extend(3, 1, None);
        assert_eq!(several.all, [1, 2, 3]);
        // Rows that the filter hides are left out.
        let mut several = Several::default();
        several.extend(2, 9, Some(&[0, 2, 5, 9, 12]));
        assert_eq!(several.all, [2, 5, 9]);
    }

    #[test]
    fn a_range_keeps_what_was_selected_before_it() {
        let mut several = Several::default();
        assert_eq!(several.toggle(1, 6), 6);
        assert_eq!(several.all, [1, 6]);
        several.extend(6, 8, None);
        assert_eq!(several.all, [1, 6, 7, 8]);
        several.extend(8, 7, None);
        assert_eq!(several.all, [1, 6, 7]);
        several.extend(7, 0, None);
        assert_eq!(several.all, [0, 1, 2, 3, 4, 5, 6]);
        several.extend(0, 6, None);
        assert_eq!(several.all, [1, 6]);
    }

    #[test]
    fn taking_an_item_out_keeps_the_cursor_on_a_selected_one() {
        let mut several = picked(&[2, 5, 9]);
        assert_eq!(several.toggle(5, 9), 5);
        assert_eq!(several.all, [2, 5]);
        assert_eq!(several.toggle(5, 5), 2);
        assert!(several.all.is_empty());
        // The last one stays.
        assert_eq!(several.toggle(2, 2), 2);
        assert!(several.all.is_empty());
    }

    #[test]
    fn hidden_items_leave_the_selection_for_good() {
        let mut several = picked(&[2, 5, 9]);
        assert_eq!(several.narrow(5, &[2, 3, 5, 9]), Some(5));
        assert_eq!(several.all, [2, 5, 9]);
        assert_eq!(several.narrow(5, &[2, 3, 9]), Some(2));
        assert_eq!(several.all, [2, 9]);
        assert_eq!(several.narrow(2, &[0, 9]), Some(9));
        assert!(several.all.is_empty());
        // One selected item is left to the filter.
        assert_eq!(several.narrow(9, &[0]), None);
        assert_eq!(picked(&[2, 5]).narrow(5, &[]), None);
    }

    #[test]
    fn only_the_same_items_are_found_again() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-several-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        for name in ["a", "b", "c", "d", "e", "f"] {
            std::fs::write(root.join(name), "1234")?;
        }
        let before = Browser::open(root.clone())?;
        let mut several = picked(&[0, 1, 2, 4]);
        let known = |several: &Several| several.known(Some(&before));
        // One is removed, one is replaced and one gets a new name.
        std::fs::remove_file(root.join("a"))?;
        std::fs::write(root.join("new"), "")?;
        std::fs::rename(root.join("new"), root.join("b"))?;
        std::fs::rename(root.join("e"), root.join("z"))?;
        std::fs::hard_link(root.join("c"), root.join("c link"))?;
        let after = Browser::open(root.clone())?;
        let names = |all: &[usize]| -> Vec<_> {
            let names = all.iter().map(|&i| after.entries()[i].name.clone());
            names.collect()
        };
        assert_eq!(names(&[0, 1, 2, 3]), ["b", "c", "c link", "d"]);
        let selected = known(&several);
        // Only c is left, and the cursor goes there from its replaced neighbor.
        assert_eq!(several.find(selected, 0, after.entries()), 1);
        assert!(several.all.is_empty());
        several = picked(&[2, 3, 5]);
        let selected = known(&several);
        assert_eq!(several.find(selected, 1, after.entries()), 1);
        assert_eq!(names(&several.all), ["c", "d", "f"]);
        // Nothing is left: the cursor lands where it does for one item.
        several = picked(&[0, 1]);
        let selected = known(&several);
        assert_eq!(several.find(selected, 3, after.entries()), 3);
        assert!(several.all.is_empty());
        std::fs::remove_dir_all(root)
    }

    #[test]
    fn the_bar_says_how_many_and_how_large() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-sizes-{}", std::process::id()));
        std::fs::create_dir_all(root.join("folder"))?;
        std::fs::write(root.join("large"), vec![0; 1_500])?;
        std::fs::write(root.join("small"), vec![0; 500])?;
        let listing = Browser::open(root.clone())?;
        let say = |count: usize, skip: usize| {
            let (count, size) = summary(listing.entries().iter().skip(skip).take(count));
            format!("{count}, {size}")
        };
        assert_eq!(say(2, 1), "2 items selected, 2.0 KB");
        assert_eq!(say(3, 0), "3 items selected, 2.0 KB without folders");
        assert_eq!(say(1, 0), "1 item selected, ");
        std::fs::remove_dir_all(root)
    }
}
