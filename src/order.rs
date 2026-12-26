//! The order of a listing. Names compare as they do in Finder.
use crate::Entry;
use std::{
    cmp::Reverse,
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Kind,
    Modified,
    Created,
    Added,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    pub column: Column,
    pub descending: bool,
}

impl Order {
    /// The direction people look for first: names from A, but the newest and
    /// the largest items at the top.
    pub const fn new(column: Column) -> Self {
        Self {
            column,
            descending: !matches!(column, Column::Name | Column::Kind),
        }
    }

    /// The order after choosing `column`. Choosing it again turns it around.
    pub fn choose(self, column: Column) -> Self {
        if self.column == column {
            Self {
                descending: !self.descending,
                ..self
            }
        } else {
            Self::new(column)
        }
    }
}

static CHOSEN: LazyLock<Mutex<HashMap<PathBuf, Order>>> = LazyLock::new(Mutex::default);

/// The order last chosen for this folder, or by name.
pub fn of(folder: &Path) -> Order {
    let chosen = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    chosen
        .get(folder)
        .copied()
        .unwrap_or(Order::new(Column::Name))
}

/// Use this order for the folder from its next scan on, until Ferrum quits.
pub fn set(folder: &Path, order: Order) {
    let mut chosen = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    chosen.insert(folder.to_owned(), order);
}

/// Forget every order that was chosen.
pub fn forget() {
    CHOSEN.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

pub(crate) fn sort(entries: &mut Vec<Entry>, order: Order) {
    let names: Vec<_> = entries.iter().map(|entry| entry.name.as_os_str()).collect();
    let mut rows = names::sorted(&names);
    let entry = |row: &u32| &entries[*row as usize];
    // Rows are in name order here, and these sorts keep it among equals.
    let folder = |row: &u32| entry(row).kind.is_dir() && !entry(row).package;
    match (order.column, order.descending) {
        (Column::Name, false) => rows.sort_by_key(|row| Reverse(folder(row))),
        (Column::Name, true) => {
            rows.reverse();
            rows.sort_by_key(|row| Reverse(folder(row)));
        }
        (Column::Kind, false) => {
            rows.sort_by_cached_key(|row| (Reverse(folder(row)), entry(row).label()));
        }
        (Column::Kind, true) => {
            rows.sort_by_cached_key(|row| Reverse((Reverse(folder(row)), entry(row).label())));
        }
        (Column::Modified, false) => rows.sort_by_key(|row| entry(row).modified),
        (Column::Modified, true) => rows.sort_by_key(|row| Reverse(entry(row).modified)),
        (Column::Created, false) => rows.sort_by_key(|row| entry(row).created),
        (Column::Created, true) => rows.sort_by_key(|row| Reverse(entry(row).created)),
        (Column::Added, false) => rows.sort_by_key(|row| entry(row).added),
        (Column::Added, true) => rows.sort_by_key(|row| Reverse(entry(row).added)),
        (Column::Size, false) => rows.sort_by_key(|row| entry(row).size),
        (Column::Size, true) => rows.sort_by_key(|row| Reverse(entry(row).size)),
    }
    let mut old: Vec<Option<Entry>> = entries.drain(..).map(Some).collect();
    entries.extend(rows.iter().filter_map(|&row| old[row as usize].take()));
}

/// The place of each name in Finder's order. The same name has the same place.
pub fn places(names: &[&OsStr]) -> Vec<u32> {
    let mut places = vec![0; names.len()];
    let mut last: Option<(&OsStr, u32)> = None;
    for row in names::sorted(names) {
        let name = names[row as usize];
        let place = match last {
            Some((same, place)) if same == name => place,
            Some((_, place)) => place + 1,
            None => 0,
        };
        places[row as usize] = place;
        last = Some((name, place));
    }
    places
}

#[cfg(not(target_os = "macos"))]
mod names {
    use std::ffi::OsStr;

    pub(super) fn sorted(names: &[&OsStr]) -> Vec<u32> {
        let mut rows: Vec<u32> = (0..names.len() as u32).collect();
        rows.sort_by_key(|&row| names[row as usize]);
        rows
    }
}

#[cfg(target_os = "macos")]
mod names {
    //! Finder's rules come from macOS: numbers count as numbers, case and
    //! accents only break ties, and the language of the Mac decides the rest.
    use std::{
        cmp::Ordering,
        ffi::{c_void, OsStr},
        ptr,
    };

    #[link(name = "CoreServices", kind = "framework")]
    extern "C" {
        fn UCCreateCollator(
            locale: *const c_void,
            variant: u32,
            options: u32,
            collator: *mut *mut c_void,
        ) -> i32;
        fn UCGetCollationKey(
            collator: *mut c_void,
            text: *const u16,
            length: usize,
            capacity: usize,
            used: *mut usize,
            key: *mut u32,
        ) -> i32;
        fn UCCompareCollationKeys(
            a: *const u32,
            a_length: usize,
            b: *const u32,
            b_length: usize,
            equivalent: *mut u8,
            order: *mut i32,
        ) -> i32;
        fn UCDisposeCollator(collator: *mut *mut c_void) -> i32;
    }

    /// Ignore how accents are stored, width and case. Punctuation counts, and
    /// digits are read as numbers. See `UCCollateOptions` in UnicodeUtilities.h.
    const FINDER: u32 = 1 << 1 | 1 << 2 | 1 << 3 | 1 << 15 | 1 << 16 | 1 << 17;

    /// Listings above this size prepare their keys on several threads.
    const LARGE: usize = 8_192;
    const THREADS: usize = 4;

    struct Collator(*mut c_void);

    impl Collator {
        fn new() -> Option<Self> {
            let mut collator = ptr::null_mut();
            // SAFETY: A null locale is the user's. The result is owned below.
            let status = unsafe { UCCreateCollator(ptr::null(), 0, FINDER, &mut collator) };
            (status == 0 && !collator.is_null()).then_some(Self(collator))
        }

        /// None if macOS cannot make a key, which puts the name at the end.
        fn key(&self, name: &str, text: &mut Vec<u16>, space: &mut Vec<u32>) -> Option<Box<[u32]>> {
            text.clear();
            text.extend(name.encode_utf16());
            space.resize(space.len().max(64 + text.len() * 8), 0);
            let mut used = 0;
            // SAFETY: Both lengths describe the buffers they belong to.
            let status = unsafe {
                UCGetCollationKey(
                    self.0,
                    text.as_ptr(),
                    text.len(),
                    space.len(),
                    &mut used,
                    space.as_mut_ptr(),
                )
            };
            (status == 0).then(|| space[..used.min(space.len())].into())
        }
    }

    impl Drop for Collator {
        fn drop(&mut self) {
            // SAFETY: Created in `new` and disposed of once.
            unsafe { UCDisposeCollator(&mut self.0) };
        }
    }

    type Key = Option<Box<[u32]>>;

    fn keys(names: &[&OsStr]) -> Vec<Key> {
        let Some(collator) = Collator::new() else {
            return names.iter().map(|_| None).collect();
        };
        let (mut text, mut space) = (Vec::new(), Vec::new());
        names
            .iter()
            .map(|name| collator.key(&name.to_string_lossy(), &mut text, &mut space))
            .collect()
    }

    /// Compares most names correctly and fast. Keys start with four words of
    /// lengths, and then hold bytes in sorting order. This layout is not
    /// documented, so it only prepares the list for the real comparison.
    fn guess(a: &Key, b: &Key) -> Ordering {
        match (a.as_deref(), b.as_deref()) {
            (Some(a), Some(b)) => {
                let a = a.get(4..).unwrap_or(a).iter().map(|word| word.swap_bytes());
                let b = b.get(4..).unwrap_or(b).iter().map(|word| word.swap_bytes());
                a.cmp(b)
            }
            (a, b) => a.is_none().cmp(&b.is_none()),
        }
    }

    /// 7, 07 and 007 are the same number to macOS. Finder shows the shortest
    /// first. None if the names differ in more than that.
    fn zeros(a: &OsStr, b: &OsStr) -> Option<Ordering> {
        let (a, b) = (a.as_encoded_bytes(), b.as_encoded_bytes());
        let words = |name: &'_ [u8]| -> Vec<u8> {
            let bytes = name.iter().copied();
            bytes.filter(|byte| !byte.is_ascii_digit()).collect()
        };
        (words(a) == words(b)).then(|| a.len().cmp(&b.len()))
    }

    fn compare(a: &OsStr, a_key: &Key, b: &OsStr, b_key: &Key) -> Ordering {
        let order = match (a_key.as_deref(), b_key.as_deref()) {
            (Some(x), Some(y)) => {
                let (mut equivalent, mut order) = (0, 0);
                // SAFETY: Each length belongs to its key.
                unsafe {
                    UCCompareCollationKeys(
                        x.as_ptr(),
                        x.len(),
                        y.as_ptr(),
                        y.len(),
                        &mut equivalent,
                        &mut order,
                    )
                };
                if equivalent != 0 {
                    zeros(a, b).unwrap_or(order.cmp(&0))
                } else {
                    order.cmp(&0)
                }
            }
            (x, y) => x.is_none().cmp(&y.is_none()),
        };
        order.then_with(|| a.cmp(b))
    }

    pub(super) fn sorted(names: &[&OsStr]) -> Vec<u32> {
        let keys = if names.len() < LARGE {
            keys(names)
        } else {
            std::thread::scope(|scope| {
                let parts: Vec<_> = names
                    .chunks(names.len().div_ceil(THREADS))
                    .map(|part| scope.spawn(|| keys(part)))
                    .collect();
                parts
                    .into_iter()
                    .flat_map(|part| part.join().expect("making keys does not panic"))
                    .collect()
            })
        };
        let mut rows: Vec<u32> = (0..names.len() as u32).collect();
        rows.sort_unstable_by(|&a, &b| guess(&keys[a as usize], &keys[b as usize]));
        // Almost free when the guess was right, and correct when it was not.
        rows.sort_by(|&a, &b| {
            let (a, b) = (a as usize, b as usize);
            compare(names[a], &keys[a], names[b], &keys[b])
        });
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FileKind;

    fn entry(name: &str, kind: FileKind, size: u64, modified: i64) -> Entry {
        Entry {
            name: name.into(),
            kind,
            inode: 0,
            package: name.ends_with(".app"),
            size: kind.is_file().then_some(size),
            modified: Some(modified),
            created: Some(-modified),
            added: Some(modified),
        }
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.name.to_str().unwrap()).collect()
    }

    fn mixed() -> Vec<Entry> {
        use FileKind::*;
        vec![
            entry("b.txt", File, 30, 200),
            entry("a10.txt", File, 10, 400),
            entry("Tool.app", Directory, 0, 500),
            entry("work", Directory, 0, 300),
            entry("a2.txt", File, 30, 100),
            entry("photo.png", File, 900, 200),
            entry("Archive", Directory, 0, 600),
        ]
    }

    fn ordered(order: Order) -> Vec<Entry> {
        let mut entries = mixed();
        sort(&mut entries, order);
        entries
    }

    #[test]
    fn equal_names_share_a_place() {
        let names = ["b", "a10", "a2", "b", "A2", "a10"].map(OsStr::new);
        let places = places(&names);
        assert_eq!((places[0], places[1]), (places[3], places[5]));
        assert!(places[2] < places[1] && places[4] < places[1]);
        assert!(places[1] < places[0] && places[2] != places[4]);
        assert!(super::places(&[]).is_empty());
    }

    #[test]
    fn names_keep_folders_first_in_both_directions() {
        let order = Order::new(Column::Name);
        let up = [
            "Archive",
            "work",
            "a2.txt",
            "a10.txt",
            "b.txt",
            "photo.png",
            "Tool.app",
        ];
        assert_eq!(names(&ordered(order)), up);
        let down = [
            "work",
            "Archive",
            "Tool.app",
            "photo.png",
            "b.txt",
            "a10.txt",
            "a2.txt",
        ];
        assert_eq!(names(&ordered(order.choose(Column::Name))), down);
    }

    #[test]
    fn dates_and_sizes_mix_folders_with_files_and_fall_back_to_names() {
        let newest = Order::new(Column::Modified);
        assert_eq!(
            names(&ordered(newest)),
            [
                "Archive",
                "Tool.app",
                "a10.txt",
                "work",
                "b.txt",
                "photo.png",
                "a2.txt"
            ]
        );
        let largest = Order::new(Column::Size);
        assert_eq!(
            names(&ordered(largest))[..4],
            ["photo.png", "a2.txt", "b.txt", "a10.txt"]
        );
        let smallest = ordered(largest.choose(Column::Size));
        assert_eq!(
            names(&smallest)[3..],
            ["a10.txt", "a2.txt", "b.txt", "photo.png"]
        );
    }

    #[test]
    fn kinds_group_together_and_reverse_as_groups() {
        let order = Order::new(Column::Kind);
        assert_eq!(
            names(&ordered(order)),
            [
                "Archive",
                "work",
                "Tool.app",
                "photo.png",
                "a2.txt",
                "a10.txt",
                "b.txt"
            ]
        );
        assert_eq!(
            names(&ordered(order.choose(Column::Kind))),
            [
                "a2.txt",
                "a10.txt",
                "b.txt",
                "photo.png",
                "Tool.app",
                "Archive",
                "work"
            ]
        );
    }

    #[test]
    fn choosing_a_column_again_turns_it_around() {
        let order = Order::new(Column::Name).choose(Column::Size);
        assert!(order.descending);
        assert!(!order.choose(Column::Size).descending);
        assert!(!order.choose(Column::Kind).descending);
    }

    #[test]
    fn folders_remember_their_own_order() {
        let folder = Path::new("/ferrum order test");
        assert_eq!(of(folder), Order::new(Column::Name));
        set(folder, Order::new(Column::Size));
        assert_eq!(of(folder), Order::new(Column::Size));
        assert_eq!(
            of(Path::new("/ferrum order test/inside")).column,
            Column::Name
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn names_sort_exactly_as_finder_sorts_them() {
        use objc2_foundation::NSString;
        let samples = [
            "file10.txt",
            "file2.txt",
            "File1.txt",
            "file 1.txt",
            "file-1.txt",
            "file_1.txt",
            "File.txt",
            "file.txt",
            "Éclair",
            "eclair",
            "Eclair",
            "zebra",
            "Zoo",
            "résumé.pdf",
            "resume.pdf",
            "Отчёт 2",
            "Отчёт 10",
            "отчет 1",
            "Яблоко",
            "ананас",
            "#tag",
            "(copy)",
            "[draft]",
            "2026-01-02",
            "2026-1-3",
            "1.10",
            "1.9",
            "v1.2.10",
            "v1.2.9",
            "a",
            "B",
            "c",
            "ß",
            "ss",
            "日本語",
            "中文",
            "🦀 crab",
            "crab",
            " space first",
            "...dots",
            "~tilde",
            "!bang",
            "IMG_0010.HEIC",
            "IMG_9.HEIC",
            "img_10.heic",
            "A1",
            "a01",
            "a1b",
            "007",
            "7",
            "07",
            "a b",
            "ab",
            "a-b",
            "a_b",
            "a.b",
            "x (2)",
            "x (10)",
            "x",
            "",
        ];
        let mut entries: Vec<_> = samples
            .iter()
            .map(|name| entry(name, FileKind::File, 0, 0))
            .collect();
        sort(&mut entries, Order::new(Column::Name));
        for pair in names(&entries).windows(2) {
            let order =
                NSString::from_str(pair[0]).localizedStandardCompare(&NSString::from_str(pair[1]));
            assert!(
                order as isize <= 0,
                "{:?} came before {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn large_listings_lose_nothing_and_match_small_ones() {
        let make = |count: usize| -> Vec<Entry> {
            (0..count)
                .map(|i| {
                    let number = i * 7_919 % count;
                    let kind = if number.is_multiple_of(50) {
                        FileKind::Directory
                    } else {
                        FileKind::File
                    };
                    entry(&format!("item {number}"), kind, 0, number as i64)
                })
                .collect()
        };
        let mut large = make(20_000);
        sort(&mut large, Order::new(Column::Name));
        assert_eq!(large.len(), 20_000);
        let (folders, files) = large.split_at(400);
        assert!(folders.iter().all(|e| e.kind.is_dir()));
        assert!(files.iter().all(|e| e.kind.is_file()));
        for part in [folders, files] {
            assert!(part
                .windows(2)
                .all(|pair| pair[0].modified < pair[1].modified));
        }
    }
}
