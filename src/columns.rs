//! The columns beside the name, and how sizes and dates read in them.
use super::{commands::State, theme::Look, *};
use ferrum::order::Column;
use gpui::{Div, Stateful};

const GIT: f32 = 104.;
const SIZE: f32 = 76.;
const MODIFIED: f32 = 128.;
const MODIFIED_SHORT: f32 = 72.;
const KIND: f32 = 92.;

/// Which columns a list has room for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Columns {
    pub(super) git: bool,
    pub(super) size: bool,
    pub(super) modified: bool,
    /// Dates without a time.
    pub(super) short: bool,
    pub(super) kind: bool,
}

impl Columns {
    /// `width` is for the smallest text size. The sorted column stays longest.
    pub(super) fn fit(width: f32, git: bool, sorted: Column) -> Self {
        let free = width - if git { GIT } else { 0. };
        let both = free >= 380.;
        let one = !both && free >= 290.;
        Self {
            git,
            size: both || (one && sorted == Column::Size),
            modified: both || (one && sorted != Column::Size),
            short: free < 480.,
            kind: free >= 540.,
        }
    }

    fn modified_width(self) -> f32 {
        if self.short {
            MODIFIED_SHORT
        } else {
            MODIFIED
        }
    }

    /// How much of the row they take, for the smallest text size.
    pub(super) fn width(self) -> f32 {
        let widths = [
            (self.git, GIT),
            (self.size, SIZE),
            (self.modified, self.modified_width()),
            (self.kind, KIND),
        ];
        widths
            .iter()
            .filter(|(shown, _)| *shown)
            .map(|(_, width)| width)
            .sum()
    }
}

/// What the rows of one list have in common.
pub(super) struct Beside {
    pub(super) columns: Columns,
    pub(super) clock: Clock,
    /// Items that just appeared, by name.
    pub(super) marks: std::rc::Rc<work::Marks>,
}

impl Beside {
    /// The cells of one row, in the order of the headers.
    pub(super) fn cells(
        &self,
        entry: &Entry,
        git: Option<(&'static str, u32)>,
        color: u32,
        active: bool,
        look: Look,
    ) -> Vec<Div> {
        let columns = self.columns;
        let cell = |width: f32| {
            div()
                .flex_none()
                .w(look.wide(width))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(look.columns())
                .text_color(rgb(color))
        };
        let mut cells = Vec::new();
        if columns.git {
            cells.push(cell(GIT).when_some(git, |d, (label, color)| {
                d.font_weight(FontWeight::SEMIBOLD)
                    .when(!active, |d| d.text_color(rgb(color)))
                    .child(label)
            }));
        }
        if columns.size {
            // A folder has no size of its own. An empty cell is still loading.
            let text = match entry.size {
                Some(size) => bytes(size),
                None if entry.kind.is_file() => String::new(),
                None => "—".into(),
            };
            cells.push(cell(SIZE).pr(look.wide(16.)).text_right().child(text));
        }
        if columns.modified {
            let cell = cell(columns.modified_width());
            cells.push(if let Some(&text) = self.marks.get(&entry.name) {
                let color = if active { look.sel_text } else { look.ok };
                cell.flex()
                    .items_center()
                    .gap_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(color))
                    .child(icon(Icon::Done, 12., color))
                    .child(text)
            } else {
                let say = |time| self.clock.say(time, columns.short);
                cell.child(entry.modified.map(say).unwrap_or_default())
            });
        }
        if columns.kind {
            cells.push(cell(KIND).child(entry.label().into_owned()));
        }
        cells
    }
}

const GAP: Pixels = px(7.);
const AFTER_NAME: Pixels = px(12.);

/// The icon and the name of an item, in a list that is `width` wide. A long name
/// loses its middle.
pub(super) fn name_cell(
    entry: &Entry,
    width: Pixels,
    columns: Columns,
    active: bool,
    look: Look,
    window: &Window,
) -> Div {
    // Everything beside the name: margins, padding, borders and columns.
    let taken = px(6. * 2. + 8. * 2. + look.icon()) + GAP + AFTER_NAME + px(1.);
    let room = width - taken - look.wide(columns.width());
    let name = display(&entry.name);
    let name = toolbar::fit(&name, room, look.names(), FontWeight::NORMAL, window);
    icon_and(entry, active, look, name)
}

/// The icon of an item, and its name or something in place of it.
pub(super) fn icon_and(entry: &Entry, active: bool, look: Look, name: impl IntoElement) -> Div {
    let shape = icons::for_entry(commands::Kind::of(entry), &entry.name);
    let color = if active {
        look.sel_text
    } else if shape == Icon::Folder {
        look.folder
    } else {
        look.text2
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(GAP)
        .pr(AFTER_NAME)
        .overflow_hidden()
        .whitespace_nowrap()
        .child(icon(shape, look.icon(), color))
        .child(name)
}

/// Column titles for a list that cannot be sorted.
pub(super) fn plain_headers(columns: Columns, look: Look) -> Div {
    let cell = |width: f32| div().flex_none().w(look.wide(width));
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(look.row()))
        .px(px(14.))
        .bg(rgb(look.chrome))
        .border_b_1()
        .border_color(rgb(look.separator))
        .text_size(look.headers())
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(look.text2))
        .whitespace_nowrap()
        .child(div().flex_1().min_w_0().child("Name"))
        .when(columns.size, |d| {
            d.child(cell(SIZE).pr(look.wide(16.)).text_right().child("Size"))
        })
        .when(columns.modified, |d| {
            d.child(cell(columns.modified_width()).child("Modified"))
        })
        .when(columns.kind, |d| d.child(cell(KIND).child("Kind")))
}

impl Explorer {
    /// Column titles. A click sorts, and a second click turns the order around.
    pub(super) fn headers(
        &self,
        columns: Columns,
        // Replaces the title of the first column.
        narrow: Option<Div>,
        state: &State,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        let order = self.browser.current().map(Browser::order);
        let mut title = |column: Column, text: &'static str, id: Id| -> Stateful<Div> {
            let sorted = order.is_some_and(|order| order.column == column);
            let arrow = order.filter(|_| sorted).map(|order| {
                let shape = if order.descending {
                    Icon::Descending
                } else {
                    Icon::Ascending
                };
                icon(shape, 12., look.text)
            });
            let right = column == Column::Size;
            div()
                .id(text)
                .h_full()
                .flex()
                .items_center()
                .gap_1()
                .when(right, |d| d.flex_row_reverse())
                .when(sorted, |d| {
                    d.font_weight(FontWeight::BOLD).text_color(rgb(look.text))
                })
                .hover(|s| s.text_color(rgb(look.accent)))
                .child(text)
                .children(arrow)
                .on_click(Self::press(id, cx))
                .tooltip(toolbar::tip(id, state))
        };
        let cell = |width: f32| div().flex_none().w(look.wide(width)).h_full();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(look.row()))
            .px(px(14.))
            .bg(rgb(look.chrome))
            .border_b_1()
            .border_color(rgb(look.separator))
            .text_size(look.headers())
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(look.text2))
            .whitespace_nowrap()
            .child(match narrow {
                Some(narrow) => narrow,
                None => div().flex_1().min_w_0().h_full().flex().child(title(
                    Column::Name,
                    "Name",
                    Id::SortName,
                )),
            })
            .when(columns.git, |d| {
                d.child(cell(GIT).flex().items_center().child("Git"))
            })
            .when(columns.size, |d| {
                d.child(
                    cell(SIZE)
                        .flex()
                        .justify_end()
                        .pr(look.wide(16.))
                        .child(title(Column::Size, "Size", Id::SortSize)),
                )
            })
            .when(columns.modified, |d| {
                d.child(cell(columns.modified_width()).flex().child(title(
                    Column::Modified,
                    "Modified",
                    Id::SortModified,
                )))
            })
            .when(columns.kind, |d| {
                d.child(
                    cell(KIND)
                        .flex()
                        .child(title(Column::Kind, "Kind", Id::SortKind)),
                )
            })
    }
}

/// A size as Finder counts it, in thousands.
pub(super) fn bytes(size: u64) -> String {
    if size < 1_000 {
        return format!("{size} B");
    }
    let mut value = size as f64 / 1_000.;
    let mut units = ["KB", "MB", "GB", "TB", "PB"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    // 999.95 MB would round up to 1000.0 MB.
    while value >= 999.95 {
        let Some(next) = units.next() else { break };
        value /= 1_000.;
        unit = next;
    }
    if unit == "KB" && value >= 9.95 {
        // Halves round up, as in Finder. Formatting would round them to even.
        format!("{:.0} {unit}", value.round())
    } else {
        format!("{value:.1} {unit}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Day {
    year: i32,
    month: i32,
    day: i32,
}

/// Knows which dates are today and yesterday.
#[derive(Clone, Copy)]
pub(super) struct Clock {
    today: Day,
    yesterday: Day,
}

fn local(seconds: i64) -> (Day, i32, i32) {
    // SAFETY: `tm` is plain data. The call fills it in or leaves it empty.
    let mut time: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&seconds, &mut time) };
    let day = Day {
        year: time.tm_year + 1900,
        month: time.tm_mon,
        day: time.tm_mday,
    };
    (day, time.tm_hour, time.tm_min)
}

impl Clock {
    pub(super) fn now() -> Self {
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs() as i64;
        let (today, hour, minute) = local(now);
        // Late yesterday, also when the clocks changed in the night.
        let (yesterday, ..) = local(now - i64::from(hour * 60 + minute) * 60 - 4 * 60 * 60);
        Self { today, yesterday }
    }

    pub(super) fn say(&self, nanoseconds: i64, short: bool) -> String {
        let (day, hour, minute) = local(nanoseconds.div_euclid(1_000_000_000));
        self.describe(day, hour, minute, short)
    }

    /// The same in the middle of a sentence.
    pub(super) fn mention(&self, nanoseconds: i64, short: bool) -> String {
        let text = self.say(nanoseconds, short);
        let day = ["Today", "Yesterday"]
            .into_iter()
            .find(|day| text.starts_with(day));
        match day {
            Some(day) => day.to_lowercase() + &text[day.len()..],
            None => text,
        }
    }

    fn describe(&self, date: Day, hour: i32, minute: i32, short: bool) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let time = format!("{hour:02}:{minute:02}");
        let month = MONTHS.get(date.month as usize).copied().unwrap_or("");
        let Day { year, day, .. } = date;
        match (date, short) {
            _ if date == self.today && short => time,
            _ if date == self.today => format!("Today, {time}"),
            _ if date == self.yesterday && short => "Yesterday".into(),
            _ if date == self.yesterday => format!("Yesterday, {time}"),
            (_, true) if year == self.today.year => format!("{day} {month}"),
            (_, false) if year == self.today.year => format!("{day} {month}, {time}"),
            (_, true) => format!("{month} {year}"),
            (_, false) => format!("{day} {month} {year}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_lower_case_inside_a_sentence() {
        let clock = Clock::now();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as i64;
        assert!(clock.say(now, false).starts_with("Today, "));
        assert!(clock.mention(now, false).starts_with("today, "));
        // Other dates stay as they are.
        assert_eq!(clock.mention(0, false), clock.say(0, false));
    }

    #[test]
    fn columns_leave_one_by_one_as_the_list_gets_narrow() {
        let shown = |width, git, sorted| {
            let c = Columns::fit(width, git, sorted);
            (c.size, c.modified, c.short, c.kind)
        };
        let name = Column::Name;
        assert_eq!(shown(860., false, name), (true, true, false, true));
        assert_eq!(shown(539., false, name), (true, true, false, false));
        assert_eq!(shown(429., false, name), (true, true, true, false));
        assert_eq!(shown(300., false, name), (false, true, true, false));
        assert_eq!(shown(300., false, Column::Size), (true, false, true, false));
        assert_eq!(
            shown(240., false, Column::Size),
            (false, false, true, false)
        );
        // Git status takes its room from the others.
        assert_eq!(shown(600., true, name), (true, true, false, false));
        for width in 290..900 {
            for git in [false, true] {
                let columns = Columns::fit(width as f32, git, name);
                assert!(columns.width() < width as f32 - 80., "{width} {columns:?}");
            }
        }
    }

    #[test]
    fn sizes_use_the_units_of_finder() {
        for (size, text) in [
            (0, "0 B"),
            (999, "999 B"),
            (1_000, "1.0 KB"),
            (9_940, "9.9 KB"),
            (9_960, "10 KB"),
            (34_500, "35 KB"),
            (128_400, "128 KB"),
            (999_949, "1000 KB"),
            (999_951, "1.0 MB"),
            (1_500_000, "1.5 MB"),
            (999_960_000, "1.0 GB"),
            (4_700_000_000, "4.7 GB"),
        ] {
            assert_eq!(bytes(size), text, "{size}");
        }
    }

    #[test]
    fn dates_name_the_nearest_days_and_drop_what_is_clear() {
        let day = |year, month, day| Day { year, month, day };
        let clock = Clock {
            today: day(2026, 0, 1),
            yesterday: day(2025, 11, 31),
        };
        let say = |date, short| clock.describe(date, 9, 5, short);
        assert_eq!(say(day(2026, 0, 1), false), "Today, 09:05");
        assert_eq!(say(day(2026, 0, 1), true), "09:05");
        assert_eq!(say(day(2025, 11, 31), false), "Yesterday, 09:05");
        assert_eq!(say(day(2025, 11, 31), true), "Yesterday");
        assert_eq!(say(day(2026, 6, 4), false), "4 Jul, 09:05");
        assert_eq!(say(day(2026, 6, 4), true), "4 Jul");
        assert_eq!(say(day(2025, 11, 30), false), "30 Dec 2025");
        assert_eq!(say(day(2025, 11, 30), true), "Dec 2025");
    }

    #[test]
    fn the_clock_agrees_with_itself() {
        let clock = Clock::now();
        assert_ne!(clock.today, clock.yesterday);
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as i64;
        assert!(clock.say(now, false).starts_with("Today, "));
        assert!(!clock.say(-1, false).is_empty());
    }
}
