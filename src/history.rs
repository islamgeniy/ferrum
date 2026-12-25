use ferrum::{order::Order, BackgroundBrowser, Browser};
use gpui::{Pixels, Point, UniformListScrollHandle};
use std::{
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Back,
    Forward,
}

pub(super) struct Position {
    path: PathBuf,
    hidden: bool,
    selected: Option<OsString>,
    /// Finds the selected item after it was renamed elsewhere.
    inode: Option<u64>,
    order: Order,
    /// Only some rows were shown, so the scroll position means nothing now.
    filtered: bool,
    index: usize,
    offset: Point<Pixels>,
}

impl Position {
    pub(super) fn folder(&self) -> &Path {
        &self.path
    }

    pub(super) fn filtered(self, filtered: bool) -> Self {
        Self { filtered, ..self }
    }

    /// Whether this is the item that was selected.
    pub(super) fn is_on(&self, entry: Option<&ferrum::Entry>) -> bool {
        entry.is_some_and(|entry| Some(entry.inode) == self.inode)
    }

    pub(super) fn selected(&self) -> Option<&OsStr> {
        self.selected.as_deref()
    }

    pub(super) fn selection_on(&self, path: &Path) -> Option<&OsStr> {
        super::selection_name(&self.path, path, self.selected.as_deref())
    }

    /// The selected item under a new name.
    fn same_item(&self, current: &Browser) -> Option<usize> {
        let entries = current.entries().iter();
        let inode = self.inode.filter(|_| self.path == current.path())?;
        entries.map(|e| e.inode).position(|other| other == inode)
    }

    fn nearest_row(&self, current: &Browser) -> usize {
        self.index.min(current.entries().len().saturating_sub(1))
    }

    fn restore(self, current: &Browser, scroll: &UniformListScrollHandle) -> usize {
        let mut state = scroll.0.borrow_mut();
        state.deferred_scroll_to_item = None;
        state.base_handle.set_offset(self.offset);
        drop(state);
        let entries = current.entries();
        let name = self.selected.as_ref();
        if let Some(index) = name
            .and_then(|name| entries.iter().position(|e| e.name == *name))
            .or_else(|| self.same_item(current))
        {
            // In another order, the saved scroll position means nothing.
            if self.filtered || self.order != current.order() {
                scroll.scroll_to_item(index, gpui::ScrollStrategy::Center);
            }
            return index;
        }
        // The selected entry disappeared. Select its nearest surviving neighbor
        // and make sure the replacement is visible before the next file action.
        let index = self.nearest_row(current);
        if !entries.is_empty() {
            scroll.scroll_to_item(index, gpui::ScrollStrategy::Center);
        }
        index
    }
}

/// Choose the row for a listing that is not a Back or Forward visit.
/// If the selected item left this folder, stay at its row. Jumping to the top
/// would aim a repeated file action at an unrelated item.
pub(super) fn landing_row(
    previous: Option<&Position>,
    reveal: Option<&Path>,
    current: &Browser,
) -> usize {
    reveal
        .filter(|path| path.parent() == Some(current.path()))
        .and_then(Path::file_name)
        .or_else(|| previous?.selection_on(current.path()))
        .and_then(|name| current.entries().iter().position(|e| e.name == name))
        .or_else(|| previous?.same_item(current))
        .unwrap_or_else(|| {
            previous
                .filter(|p| p.path == current.path())
                .map_or(0, |p| p.nearest_row(current))
        })
}

#[derive(Default)]
pub(super) struct History {
    back: Vec<Position>,
    forward: Vec<Position>,
    pending: Option<Direction>,
}

impl History {
    pub(super) fn capture(
        current: Option<&Browser>,
        selected: usize,
        scroll: &UniformListScrollHandle,
    ) -> Option<Position> {
        let current = current?;
        Some(Position {
            path: current.path().to_owned(),
            hidden: current.hidden(),
            selected: current
                .entries()
                .get(selected)
                .map(|entry| entry.name.clone()),
            inode: current.entries().get(selected).map(|entry| entry.inode),
            order: current.order(),
            filtered: false,
            index: selected,
            offset: scroll.0.borrow().base_handle.offset(),
        })
    }

    fn target(&self, direction: Direction) -> Option<&Position> {
        match direction {
            Direction::Back => self.back.last(),
            Direction::Forward => self.forward.last(),
        }
    }

    /// Rows changed height. Saved scroll positions must still show the same rows.
    pub(super) fn rescale(&mut self, ratio: f32) {
        for visit in self.back.iter_mut().chain(&mut self.forward) {
            visit.offset.y *= ratio;
        }
    }

    pub(super) fn folder(&self, direction: Direction) -> Option<&Path> {
        self.target(direction).map(|visit| visit.path.as_path())
    }

    pub(super) fn request(
        &mut self,
        direction: Direction,
        browser: &mut BackgroundBrowser,
    ) -> io::Result<()> {
        let target = self.target(direction).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "No folder in that direction")
        })?;
        browser.revisit(target.path.clone(), target.hidden)?;
        self.pending = Some(direction);
        Ok(())
    }

    // A failed or superseded request leaves both stacks untouched.
    pub(super) fn cancel_pending(&mut self) {
        self.pending = None;
    }

    pub(super) fn success(
        &mut self,
        previous: Option<Position>,
        current: &Browser,
        scroll: &UniformListScrollHandle,
    ) -> Option<usize> {
        let direction = self.pending.take();
        let previous = previous?;
        if previous.path == current.path() {
            return None; // Refresh and dotfile toggles are not new visits.
        }
        let Some(direction) = direction.filter(|&dir| {
            self.target(dir)
                .is_some_and(|p| p.path == current.path() && p.hidden == current.hidden())
        }) else {
            self.back.push(previous);
            self.forward.clear();
            return None;
        };
        let (from, to) = match direction {
            Direction::Back => (&mut self.back, &mut self.forward),
            Direction::Forward => (&mut self.forward, &mut self.back),
        };
        let target = from.pop()?;
        to.push(previous);
        Some(target.restore(current, scroll))
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction::*, *};
    use gpui::{point, px, ScrollStrategy};
    use std::{fs, os::unix::fs::symlink, sync::mpsc, time::Duration};

    struct Fixture(PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_selection_falls_back_to_a_visible_neighbor_even_after_truncation() -> io::Result<()>
    {
        let path = std::env::temp_dir().join(format!("ferrum-neighbor-{}", std::process::id()));
        fs::create_dir(&path)?;
        let root = Fixture(path);
        for name in ["a", "b", "c", "d"] {
            fs::write(root.0.join(name), "")?;
        }
        let before = Browser::open(root.0.clone())?;
        let scroll = UniformListScrollHandle::new();
        let saved = |index| History::capture(Some(&before), index, &scroll).unwrap();
        fs::remove_file(root.0.join("b"))?;
        fs::remove_file(root.0.join("d"))?;
        let after = Browser::open(root.0.clone())?;
        for index in [1, 3] {
            assert_eq!(saved(index).restore(&after, &scroll), 1);
            assert_eq!(after.entries()[1].name, "c");
            assert!(scroll.0.borrow().deferred_scroll_to_item.is_some());
        }
        fs::remove_file(root.0.join("a"))?;
        fs::remove_file(root.0.join("c"))?;
        let empty = Browser::open(root.0.clone())?;
        assert_eq!(saved(3).restore(&empty, &scroll), 0);
        assert!(scroll.0.borrow().deferred_scroll_to_item.is_none());
        Ok(())
    }

    #[test]
    fn refresh_stays_at_the_row_of_a_trashed_or_moved_item() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("ferrum-landing-{}", std::process::id()));
        fs::create_dir(&path)?;
        let root = Fixture(path);
        fs::create_dir(root.0.join("folder"))?;
        for name in ["a", "b", "c"] {
            fs::write(root.0.join(name), "")?;
        }
        let scroll = UniformListScrollHandle::new();
        let before = Browser::open(root.0.clone())?;
        let at = |index| History::capture(Some(&before), index, &scroll);
        let elsewhere = root.0.join("folder/b");
        fs::rename(root.0.join("b"), &elsewhere)?;
        let after = Browser::open(root.0.clone())?;
        // Rows were folder, a, b, c. The next item takes the place of b.
        assert_eq!(landing_row(at(2).as_ref(), None, &after), 2);
        assert_eq!(landing_row(at(2).as_ref(), Some(&elsewhere), &after), 2);
        assert_eq!(after.entries()[2].name, "c");
        // Surviving selections and newly created names still win.
        assert_eq!(landing_row(at(3).as_ref(), None, &after), 2);
        let created = after.path().join("a");
        assert_eq!(landing_row(at(3).as_ref(), Some(&created), &after), 1);

        fs::remove_file(root.0.join("c"))?;
        let shorter = Browser::open(root.0.clone())?;
        assert_eq!(landing_row(at(3).as_ref(), None, &shorter), 1);
        // A row number means nothing in a different folder.
        let child = Browser::open(root.0.join("folder"))?;
        assert_eq!(landing_row(at(3).as_ref(), None, &child), 0);
        assert_eq!(landing_row(None, None, &child), 0);
        Ok(())
    }

    #[test]
    fn restores_visits_only_after_an_accepted_scan() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("ferrum-history-{}", std::process::id()));
        fs::create_dir(&path)?;
        let root = Fixture(path);
        let child = root.0.join("child");
        fs::create_dir(&child)?;
        fs::create_dir(root.0.join("other"))?;
        fs::write(root.0.join(". файл "), "")?;
        let (wake, events) = mpsc::channel();
        let mut browser = BackgroundBrowser::open_with_notify(root.0.clone(), move || {
            let _ = wake.send(());
        })?;
        let mut history = History::default();
        let scroll = UniformListScrollHandle::new();
        let accept = |history: &mut History, browser: &mut BackgroundBrowser, index| {
            let previous = History::capture(browser.current(), index, &scroll);
            events.recv_timeout(Duration::from_secs(5)).unwrap();
            match browser.poll().unwrap() {
                Ok(()) => Ok(history.success(previous, browser.current().unwrap(), &scroll)),
                Err(error) => {
                    history.cancel_pending();
                    Err(error)
                }
            }
        };
        accept(&mut history, &mut browser, 0)?;
        browser.request("h")?;
        accept(&mut history, &mut browser, 0)?;
        assert!(!history.folder(Back).is_some());
        let offset = point(px(0.), px(-47.5));
        scroll.0.borrow().base_handle.set_offset(offset);
        browser.request("1")?;
        accept(&mut history, &mut browser, 2)?;
        browser.request("h")?;
        accept(&mut history, &mut browser, 0)?;
        fs::write(root.0.join(". earlier"), "")?;
        scroll.0.borrow().base_handle.set_offset(Point::default());
        scroll.scroll_to_item(0, ScrollStrategy::Top);
        history.request(Back, &mut browser)?;
        assert!(!history.folder(Forward).is_some());
        assert_eq!(accept(&mut history, &mut browser, 0)?, Some(3));
        assert!(browser.current().unwrap().hidden());
        assert_eq!(scroll.0.borrow().base_handle.offset(), offset);
        assert!(scroll.0.borrow().deferred_scroll_to_item.is_none());

        fs::rename(&child, root.0.join("saved"))?;
        symlink("other", &child)?;
        history.request(Forward, &mut browser)?;
        assert!(accept(&mut history, &mut browser, 3).is_err());
        assert!(history.folder(Forward).is_some());
        assert!(!history.folder(Back).is_some());
        fs::remove_file(&child)?;
        fs::rename(root.0.join("saved"), &child)?;
        history.request(Forward, &mut browser)?;
        assert_eq!(accept(&mut history, &mut browser, 3)?, Some(0));
        assert!(!browser.current().unwrap().hidden());
        history.request(Back, &mut browser)?;
        accept(&mut history, &mut browser, 0)?;

        // Supersede a completed but unconsumed forward visit with a refresh.
        history.request(Forward, &mut browser)?;
        events.recv_timeout(Duration::from_secs(5)).unwrap();
        browser.request("r")?;
        history.cancel_pending();
        accept(&mut history, &mut browser, 3)?;
        assert!(history.folder(Forward).is_some());
        browser.request("2")?;
        accept(&mut history, &mut browser, 3)?;
        assert!(!history.folder(Forward).is_some());
        assert!(history.folder(Back).is_some());
        Ok(())
    }

    #[test]
    fn the_selection_follows_its_item_through_a_new_order_and_a_new_name() -> io::Result<()> {
        use ferrum::order::{set, Column, Order};
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-follow-{}", std::process::id()));
        fs::create_dir(&root)?;
        for (name, size) in [("a", 1), ("b", 30), ("c", 5), ("d", 20)] {
            fs::write(root.join(name), vec![b'x'; size])?;
        }
        let scroll = UniformListScrollHandle::new();
        let by_name = Browser::open(root.clone())?;
        let on_c = History::capture(Some(&by_name), 2, &scroll).unwrap();

        set(&root, Order::new(Column::Size));
        let by_size = Browser::open(root.clone())?;
        assert_eq!(by_size.entries()[2].name, "c");
        assert_eq!(landing_row(Some(&on_c), None, &by_size), 2);
        assert_eq!(on_c.restore(&by_size, &scroll), 2);
        assert!(scroll.0.borrow().deferred_scroll_to_item.is_some());

        // Renamed in another app: a different place, but the same item.
        fs::rename(root.join("c"), root.join("z"))?;
        set(&root, Order::new(Column::Name));
        let renamed = Browser::open(root.clone())?;
        let on_c = History::capture(Some(&by_name), 2, &scroll).unwrap();
        assert_eq!(landing_row(Some(&on_c), None, &renamed), 3);
        assert_eq!(on_c.restore(&renamed, &scroll), 3);
        fs::remove_dir_all(root)
    }
}
