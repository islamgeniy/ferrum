//! What there is to see of the selected item: its content and the facts below it.
//! The preview in a pane shows this, and so does a second pane that follows.
use super::{
    commands::Kind,
    documents::{self, Way},
    native::{self, Show},
    sheets::{self, Row, Table},
    theme::Look,
    *,
};
use gpui::{img, relative, Div, RenderImage, SharedString, Task};
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{Cursor, Read},
    os::{
        macos::fs::MetadataExt as _,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    sync::Arc,
    time::Duration,
};

/// Wait this long after the selection moved, so that a walk through a list reads
/// only the item where it ends.
pub(super) const PAUSE: Duration = Duration::from_millis(120);
/// The content of this file is in iCloud and not on this Mac. Reading any of it
/// would download all of it.
const DATALESS: u32 = 0x4000_0000;
const TEXT_BYTES: usize = 64 * 1024;
const IMAGE_BYTES: usize = 16 * 1024 * 1024;
const PICTURE_BYTES: usize = 32 * 1024 * 1024;
const TABLE_BYTES: usize = 1024 * 1024;
const LETTER_BYTES: usize = 256 * 1024;

enum Content {
    /// Whether there is more of it than is shown.
    Text(SharedString, bool),
    /// The words of a document, which are not code.
    Letter(SharedString, bool),
    Image(Arc<RenderImage>, u32, u32),
    /// What macOS drew. Its size says nothing about the file.
    Picture(Arc<RenderImage>),
    Table(Arc<Table>),
    /// macOS shows it in a view of its own.
    Native(Show),
    /// The first pages, and how many there are.
    Pages(Vec<Arc<RenderImage>>, usize),
}

impl Content {
    fn images(self) -> Vec<Arc<RenderImage>> {
        match self {
            Self::Image(image, ..) | Self::Picture(image) => vec![image],
            Self::Pages(images, _) => images,
            Self::Text(..) | Self::Letter(..) | Self::Table(_) | Self::Native(_) => Vec::new(),
        }
    }
}

const NO_PREVIEW: &str = "No built-in preview for this file";

/// Nothing is wrong with the file. It just cannot be shown here.
fn unsupported(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, why)
}

fn read(path: &Path, directory: (u64, u64), inode: u64) -> io::Result<Content> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    let parent = path
        .parent()
        .ok_or(io::ErrorKind::InvalidInput)?
        .metadata()?;
    if !meta.is_file()
        || meta.ino() != inode
        || meta.dev() != directory.0
        || (parent.dev(), parent.ino()) != directory
    {
        return Err(io::Error::other(
            "Selection changed. Reload the folder and try again.",
        ));
    }
    if meta.st_flags() & DATALESS != 0 {
        return Err(unsupported("This file is in iCloud and not on this Mac"));
    }
    let shown = match documents::way(path.file_name().unwrap_or_default()) {
        Way::Plain => read_plain(file, path),
        Way::Workbook => sheets::workbook(io::BufReader::new(file)).map(table),
        Way::Separated { tabs } => {
            let mut bytes = Vec::new();
            file.take(TABLE_BYTES as u64 + 1).read_to_end(&mut bytes)?;
            text(&bytes, TABLE_BYTES).map(|(text, cut)| {
                let mut found = sheets::separated(&text, tabs);
                found.cut |= cut;
                table(found)
            })
        }
        Way::Movie => Ok(Content::Native(Show::Movie(path.to_owned()))),
        Way::Foreign => Err(unsupported("macOS cannot play this type of file")),
        Way::Page => documents::web(path).and_then(|page| match page {
            Some(page) => Ok(Content::Native(Show::Page(Arc::new(page)))),
            None => drawn(path),
        }),
        Way::Letter => documents::letter(path, LETTER_BYTES)
            .and_then(|bytes| text(&bytes, LETTER_BYTES))
            .map(|(text, cut)| Content::Letter(text.into(), cut)),
        Way::Pdf => documents::pdf(path).map(|pdf| {
            let pages = pdf.pages.into_iter().filter_map(|page| {
                let pixels = RgbaImage::from_raw(page.width, page.height, page.pixels)?;
                Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
            });
            Content::Pages(pages.collect(), pdf.count)
        }),
        Way::Picture => drawn(path),
    };
    // The tools of macOS open the path again. It has to be the same file still.
    let after = fs::symlink_metadata(path)?;
    if (after.dev(), after.ino()) != (meta.dev(), meta.ino()) {
        return Err(io::Error::other(
            "Selection changed. Reload the folder and try again.",
        ));
    }
    shown
}

fn table(table: Table) -> Content {
    Content::Table(Arc::new(table))
}

/// Ask macOS for a picture.
fn drawn(path: &Path) -> io::Result<Content> {
    let png = documents::picture(path, PICTURE_BYTES)?.ok_or_else(|| unsupported(NO_PREVIEW))?;
    match decode(&png, ImageFormat::Png)? {
        Content::Image(image, ..) => Ok(Content::Picture(image)),
        other => Ok(other),
    }
}

fn read_plain(file: File, path: &Path) -> io::Result<Content> {
    let mut bytes = Vec::new();
    let mut stream = file;
    stream
        .by_ref()
        .take((TEXT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if let Ok(format) = image::guess_format(&bytes) {
        if !matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
        ) {
            return Err(unsupported(NO_PREVIEW));
        }
        let remaining = IMAGE_BYTES + 1 - bytes.len();
        stream.take(remaining as u64).read_to_end(&mut bytes)?;
        if bytes.len() > IMAGE_BYTES {
            return drawn(path);
        }
        return match decode(&bytes, format) {
            // Too large for here, but macOS can make it smaller.
            Err(error) if error.kind() == io::ErrorKind::Unsupported => drawn(path),
            decoded => decoded,
        };
    }
    text(&bytes, TEXT_BYTES)
        .map(|(text, cut)| Content::Text(text.replace('\t', "    ").into(), cut))
}

/// Text that can be shown, and whether it goes on after `limit` bytes.
fn text(bytes: &[u8], limit: usize) -> io::Result<(String, bool)> {
    let cut = bytes.len() > limit;
    let prefix = &bytes[..bytes.len().min(limit)];
    let value = match std::str::from_utf8(prefix) {
        Ok(value) => value,
        Err(e) if cut && e.error_len().is_none() => {
            std::str::from_utf8(&prefix[..e.valid_up_to()]).unwrap()
        }
        Err(_) => return Err(unsupported(NO_PREVIEW)),
    };
    if value
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{c}'))
    {
        return Err(unsupported(NO_PREVIEW));
    }
    Ok((value.replace("\r\n", "\n"), cut))
}

fn decode(bytes: &[u8], format: ImageFormat) -> io::Result<Content> {
    let reader = || ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader().into_dimensions().map_err(io::Error::other)?;
    if width.max(height) > 8192 || u64::from(width) * u64::from(height) > 16_000_000 {
        return Err(unsupported(
            "This image has more than 8192 pixels per side or 16 megapixels",
        ));
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    let mut decoder = reader();
    decoder.limits(limits);
    let mut decoder = decoder.into_decoder().map_err(io::Error::other)?;
    // A phone that was held upright only notes that in the file.
    let turned = decoder.orientation().map_err(io::Error::other)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(io::Error::other)?;
    image.apply_orientation(turned);
    let (width, height) = (image.width(), image.height());
    if width.max(height) > 2048 {
        image = image.thumbnail(2048, 2048);
    }
    let mut pixels = image.into_rgba8();
    // GPUI's renderer expects BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Content::Image(
        Arc::new(RenderImage::new(vec![Frame::new(pixels)])),
        width,
        height,
    ))
}

/// An item in a listing, with everything that tells it from another one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Subject {
    folder: PathBuf,
    /// The identity of its folder.
    parent: (u64, u64),
    pub(super) name: OsString,
    inode: u64,
    pub(super) kind: Kind,
    label: String,
    size: Option<u64>,
    modified: Option<i64>,
    created: Option<i64>,
    added: Option<i64>,
    /// Files whose names start with a dot count too.
    pub(super) hidden: bool,
}

impl Subject {
    /// The selected item of a tab.
    pub(super) fn of(view: &Explorer) -> Option<Self> {
        let folder = view.browser.current()?;
        let entry = view.selected_entry()?;
        Some(Self {
            folder: folder.path().to_owned(),
            parent: folder.directory_id,
            name: entry.name.clone(),
            inode: entry.inode,
            kind: Kind::of(entry),
            label: entry.label().into_owned(),
            size: entry.size,
            modified: entry.modified,
            created: entry.created,
            added: entry.added,
            hidden: folder.hidden(),
        })
    }

    pub(super) fn path(&self) -> PathBuf {
        self.folder.join(&self.name)
    }
}

/// How many items a folder has, and how many of them are folders.
pub(super) fn inside(items: usize, folders: usize) -> String {
    match (items, folders) {
        (0, _) => "Nothing visible".into(),
        (_, 0) => bar::items(items),
        (_, 1) => format!("{}, 1 folder", bar::items(items)),
        _ => format!("{}, {} folders", bar::items(items), bar::grouped(folders)),
    }
}

/// What the worker found out about an item.
struct Report {
    /// None for a folder, a package or a link, which have no content to show.
    content: Option<io::Result<Content>>,
    inside: Option<String>,
    created: Option<i64>,
}

/// `count` asks for the number of items in a folder. Reads the disk.
fn report(subject: &Subject, count: bool) -> Report {
    let path = subject.path();
    let meta = fs::symlink_metadata(&path).ok();
    let meta = meta.filter(|meta| meta.ino() == subject.inode);
    let created = meta.as_ref().and_then(|meta| meta.created().ok());
    let created = created.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
    let here = meta.is_some_and(|meta| meta.st_flags() & DATALESS == 0);
    let items = (count && here && subject.kind == Kind::Folder).then(|| {
        let shown = |name: &OsStr| subject.hidden || !name.as_encoded_bytes().starts_with(b".");
        let (mut items, mut folders) = (0, 0);
        for entry in fs::read_dir(&path)? {
            let entry = entry?;
            if shown(&entry.file_name()) {
                items += 1;
                folders += usize::from(entry.file_type()?.is_dir());
            }
        }
        io::Result::Ok(inside(items, folders))
    });
    Report {
        content: (subject.kind == Kind::File).then(|| read(&path, subject.parent, subject.inode)),
        inside: items.map(|items| match items {
            Ok(items) => items,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => "No access".into(),
            Err(_) => "Not known".into(),
        }),
        created: created.and_then(|time| i64::try_from(time.as_nanos()).ok()),
    }
}

/// Where the drag of an edge began, and how large the preview was then.
#[derive(Clone, Copy)]
pub(super) struct Drag {
    from: gpui::Point<Pixels>,
    size: gpui::Size<Pixels>,
    beside: bool,
}

/// The selected item as it is on screen, while the next one may be loading.
#[derive(Default)]
pub(super) struct Glance {
    shown: Option<(Subject, Report)>,
    /// The next item, while something else about it is still missing.
    ready: Option<(Subject, Report)>,
    /// The item that is selected now.
    wanted: Option<Subject>,
    /// The next item takes so long that the old one should go.
    late: bool,
    load: Option<Task<()>>,
    slow: Option<Task<()>>,
    native: native::Slot,
}

impl Glance {
    /// Show this item. `slot` finds the glance in its view once it is loaded. With
    /// `hold`, the last item stays until `promote`. Returns whether that is another
    /// item than before.
    pub(super) fn look<V: 'static>(
        &mut self,
        subject: Option<Subject>,
        count: bool,
        hold: bool,
        slot: fn(&mut V) -> Option<&mut Glance>,
        cx: &mut Context<V>,
    ) -> bool {
        if self.wanted == subject {
            return false;
        }
        // The first item has nobody to wait for.
        let pause = if self.wanted.is_none() {
            Duration::ZERO
        } else {
            PAUSE
        };
        self.wanted.clone_from(&subject);
        self.ready = None;
        self.late = false;
        let Some(subject) = subject else {
            self.clear(cx);
            return true;
        };
        self.slow = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(pause + PATIENCE).await;
            let _ = view.update(cx, |view, cx| {
                if let Some(glance) = slot(view) {
                    glance.late = true;
                    cx.notify();
                }
            });
        }));
        self.load = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(pause).await;
            let asked = subject.clone();
            let worker = cx.background_executor();
            let report = worker.spawn(async move { report(&asked, count) }).await;
            let _ = view.update(cx, |view, cx| {
                if let Some(glance) = slot(view) {
                    if hold {
                        glance.ready = Some((subject, report));
                    } else {
                        glance.forget_image(cx);
                        glance.shown = Some((subject, report));
                        glance.late = false;
                        glance.slow = None;
                    }
                    cx.notify();
                }
            });
        }));
        true
    }

    /// The next item, if it is only held back.
    pub(super) fn next(&self) -> Option<&Subject> {
        self.ready.as_ref().map(|(subject, _)| subject)
    }

    /// Show the item that was held back.
    pub(super) fn promote(&mut self, cx: &mut App) {
        if let Some(ready) = self.ready.take() {
            self.forget_image(cx);
            self.shown = Some(ready);
            self.late = false;
            self.slow = None;
        }
    }

    pub(super) fn clear(&mut self, cx: &mut App) {
        self.forget_image(cx);
        *self = Self::default();
    }

    /// GPUI keeps a picture in memory until it is told to let go.
    fn forget_image(&mut self, cx: &mut App) {
        self.native.clear();
        if let Some((_, report)) = self.shown.take() {
            if let Some(Ok(content)) = report.content {
                for image in content.images() {
                    cx.drop_image(image, None);
                }
            }
        }
    }

    /// The item on screen. None if nothing is selected or it is still loading.
    pub(super) fn subject(&self) -> Option<&Subject> {
        let (subject, _) = self.shown.as_ref().filter(|_| !self.late)?;
        Some(subject)
    }

    pub(super) fn wanted(&self) -> Option<&Subject> {
        self.wanted.as_ref()
    }

    /// A few words about the content, for the header above it.
    fn note(&self) -> String {
        let report = self.shown.as_ref().filter(|_| !self.late);
        match report.and_then(|(_, report)| report.content.as_ref()) {
            Some(Ok(Content::Text(_, true))) => "First 64 KB".into(),
            Some(Ok(Content::Letter(_, cut))) => {
                if *cut {
                    "First part of the text, without its layout".into()
                } else {
                    "Text without its layout".into()
                }
            }
            Some(Ok(Content::Picture(_))) => "Picture by macOS".into(),
            Some(Ok(Content::Pages(pages, count))) if pages.len() < *count => {
                format!("First {} of {} pages", pages.len(), bar::grouped(*count))
            }
            Some(Ok(Content::Pages(_, 1))) => "1 page".into(),
            Some(Ok(Content::Pages(_, count))) => format!("{count} pages"),
            Some(Ok(Content::Table(table))) => {
                let shown = table.rows.iter();
                let shown = shown.filter(|row| matches!(row, Row::Cells(..))).count();
                let sheets = match table.sheets {
                    0 | 1 => String::new(),
                    count => format!("{count} sheets"),
                };
                match (table.cut, sheets.is_empty()) {
                    (false, _) => sheets,
                    (true, true) => format!("First {} rows", bar::grouped(shown)),
                    (true, false) => {
                        format!("{sheets}, first {} rows", bar::grouped(shown))
                    }
                }
            }
            Some(Ok(Content::Image(_, width, height))) => format!("{width} × {height}"),
            _ => String::new(),
        }
    }

    /// The content of the item on screen, or a line that says why there is none.
    pub(super) fn body(&self, look: Look) -> Div {
        let empty = |title: String, note: &'static str| toolbar::empty(title, note, look).min_h_0();
        let Some((subject, report)) = self.shown.as_ref().filter(|_| !self.late) else {
            return match &self.wanted {
                Some(_) if self.late => empty("Loading…".into(), ""),
                Some(_) => empty(String::new(), ""),
                None => empty("Nothing selected".into(), ""),
            };
        };
        match &report.content {
            Some(Ok(Content::Image(image, ..) | Content::Picture(image))) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .overflow_hidden()
                .bg(rgb(look.chrome))
                .child(img(image.clone()).size_full()),
            Some(Ok(Content::Text(text, _) | Content::Letter(text, _)))
                if text.trim().is_empty() =>
            {
                empty("Empty file".into(), "")
            }
            Some(Ok(Content::Table(table))) if table.rows.is_empty() => {
                empty("Empty table".into(), "")
            }
            Some(Ok(Content::Pages(pages, _))) if pages.is_empty() => {
                empty("This PDF has no pages".into(), "")
            }
            Some(Ok(Content::Native(show))) => div()
                .flex_1()
                .min_h_0()
                .bg(rgb(look.chrome))
                .child(self.native.element(show.clone())),
            Some(Ok(Content::Table(table))) => table_view(table.clone(), subject.inode, look),
            Some(Ok(Content::Pages(pages, _))) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .bg(rgb(look.chrome))
                .child(
                    div()
                        .id(("pages", subject.inode))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .children(pages.iter().map(|page| {
                            // An image that only knows its width would take its
                            // own height, and leave the page out of view.
                            let size = page.size(0);
                            let shape = size.width.0 as f32 / size.height.0 as f32;
                            let mut sheet = div()
                                .w_full()
                                .mb_3()
                                .border_1()
                                .border_color(rgb(look.separator))
                                .child(img(page.clone()).size_full());
                            sheet.style().aspect_ratio = Some(shape);
                            sheet
                        })),
                ),
            Some(Ok(Content::Letter(text, _))) => div().flex_1().min_h_0().flex().flex_col().child(
                div()
                    .id(("letter", subject.inode))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(18.))
                    .py(px(14.))
                    .text_size(look.names())
                    .line_height(look.names() * 1.5)
                    .child(text.clone()),
            ),
            Some(Ok(Content::Text(text, _))) => div().flex_1().min_h_0().flex().flex_col().child(
                div()
                    // Another file starts at its top.
                    .id(("text-preview", subject.inode))
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .px_3()
                    .py(px(10.))
                    .font_family("Menlo")
                    .text_size(look.columns())
                    .line_height(look.names() + px(5.))
                    .child(text.clone()),
            ),
            Some(Err(error)) if error.kind() == io::ErrorKind::Unsupported => {
                empty(error.to_string(), "⌘O opens it. ⌘Y shows Quick Look.")
            }
            Some(Err(error)) => empty(recovery::describe("Preview", error), ""),
            None => match subject.kind {
                Kind::Folder => empty("Folder".into(), "Press Return to open it."),
                Kind::Package => empty(subject.label.clone(), "Press ⌘O to open it."),
                Kind::Link => empty("Link".into(), "Links are not followed."),
                _ => empty(subject.label.clone(), ""),
            },
        }
    }

    /// The whole name and what is known about the item. `inside` is for a folder
    /// whose items somebody else has counted.
    /// `brief` leaves out what matters least, where there is little room.
    pub(super) fn facts(&self, inside: Option<String>, brief: bool, look: Look) -> Option<Div> {
        let (subject, report) = self.shown.as_ref().filter(|_| !self.late)?;
        let clock = Clock::now();
        let date = |time: i64| clock.say(time, false);
        let first = match (subject.kind, subject.size) {
            (Kind::File, Some(size)) => Some(("Size", columns::bytes(size))),
            // Its kind has a line of its own.
            (Kind::File, None) => None,
            (Kind::Folder, _) => {
                let inside = inside.or_else(|| report.inside.clone());
                inside.map(|inside| ("Inside", inside))
            }
            _ => Some(("Kind", subject.label.clone())),
        };
        let kind = (subject.kind == Kind::File).then(|| ("Kind", subject.label.clone()));
        let home = std::env::home_dir();
        let place = places::short(&subject.folder, home.as_deref());
        let created = subject.created.or(report.created);
        let lines = [
            kind,
            first,
            subject.modified.map(|time| ("Modified", date(time))),
            created
                .filter(|_| !brief)
                .map(|time| ("Created", date(time))),
            subject
                .added
                .filter(|_| !brief)
                .map(|time| ("Added", date(time))),
            (!brief).then_some(("Where", place)),
        ];
        let line_height = look.names() + px(5.);
        let lines = lines.into_iter().flatten().map(|(label, text)| {
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .w(look.wide(61.))
                        .text_color(rgb(look.text2))
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(text))
        });
        Some(
            div()
                .flex_none()
                .px(px(14.))
                .py(px(8.))
                .border_t_1()
                .border_color(rgb(look.separator))
                .bg(rgb(look.chrome))
                .text_size(look.columns())
                .line_height(line_height)
                .child(
                    // The name is never cut. A very long one can be scrolled.
                    div()
                        .id("whole-name")
                        .max_h(line_height * 5.)
                        .overflow_y_scroll()
                        .mb(px(3.))
                        .text_size(look.names())
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(display(&subject.name)),
                )
                .children(lines),
        )
    }
}

/// Cells in a grid, with the letters and numbers that Excel uses.
fn table_view(table: Arc<Table>, inode: u64, look: Look) -> Div {
    let letter = f32::from(look.columns()) * 0.6;
    let widths = table.widths.iter();
    let widths: Vec<_> = widths
        .map(|count| px((*count as f32 * letter + 18.).clamp(56., 320.)))
        .collect();
    let numbers = px(5. * letter + 14.);
    let all = widths.iter().fold(numbers, |sum, width| sum + *width);
    let height = px(look.row());
    let cell = move |width: Pixels| {
        div()
            .flex_none()
            .w(width)
            .h_full()
            .px(px(8.))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .border_r_1()
            .border_b_1()
            .border_color(rgb(look.separator))
    };
    let quiet = move |d: Div| d.bg(rgb(look.chrome)).text_color(rgb(look.text2));
    let mut titles = div()
        .flex()
        .flex_none()
        .h(height)
        .child(quiet(cell(numbers)));
    for (i, width) in widths.iter().enumerate() {
        titles = titles.child(
            quiet(cell(*width))
                .justify_center()
                .child(sheets::letters(i)),
        );
    }
    let count = table.rows.len();
    let rows = uniform_list("cells", count, move |range, _, _| {
        range
            .filter_map(|i| table.rows.get(i))
            .map(|row| match row {
                Row::Sheet(name) => quiet(div())
                    .h(height)
                    .w(all)
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(rgb(look.separator))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.clone()),
                Row::Cells(number, cells) => {
                    let number = quiet(cell(numbers)).justify_end().child(number.to_string());
                    let cells = widths.iter().enumerate().map(|(i, width)| {
                        let text = cells.get(i).cloned().unwrap_or_default();
                        // Numbers stand under each other.
                        let right = text.starts_with(|c: char| c.is_ascii_digit() || c == '-')
                            && text.trim_end_matches('%').parse::<f64>().is_ok();
                        cell(*width).when(right, |d| d.justify_end()).child(text)
                    });
                    div().h(height).w(all).flex().child(number).children(cells)
                }
            })
            .collect::<Vec<_>>()
    });
    div().flex_1().min_h_0().flex().flex_col().child(
        div()
            .id(("table", inode))
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .text_size(look.columns())
            .child(
                div()
                    .w(all)
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(titles)
                    .child(rows.flex_1().min_h_0()),
            ),
    )
}

impl Explorer {
    pub(super) fn file_selected(&self) -> bool {
        self.selected_entry().is_some_and(|e| e.kind.is_file())
    }

    /// Space opens and closes the preview. It then shows whatever is selected.
    pub(super) fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if !self.close_preview(cx) {
            self.preview = Some(Glance::default());
            self.scroll_to_selected(ScrollStrategy::Center);
            cx.notify();
        }
    }

    /// The edge between the list and the preview. It can be dragged, and a
    /// double-click puts it back.
    pub(super) fn preview_edge(&self, beside: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let dragged = self.preview_drag.is_some();
        let size = self.preview_size.get();
        let line = div()
            .absolute()
            .when(dragged, |d| d.bg(rgb(look.accent)))
            .group_hover("preview-edge", |s| s.bg(rgb(look.accent)));
        div()
            .id("preview-edge")
            .absolute()
            .occlude()
            .group("preview-edge")
            // Most of it is on the list, because a video takes every click.
            .map(|d| match beside {
                true => d
                    .top_0()
                    .h_full()
                    .w(px(8.))
                    .right(size.width - px(2.))
                    .cursor_col_resize()
                    .child(line.top_0().h_full().w(px(2.)).left(px(5.))),
                false => d
                    .left_0()
                    .w_full()
                    .h(px(8.))
                    .bottom(size.height - px(2.))
                    .cursor_row_resize()
                    .child(line.left_0().w_full().h(px(2.)).top(px(5.))),
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if event.click_count > 1 {
                        this.preview_drag = None;
                        state::change(cx, |saved| match beside {
                            true => saved.preview_width = None,
                            false => saved.preview_height = None,
                        });
                    } else {
                        this.preview_drag = Some(Drag {
                            from: event.position,
                            size: this.preview_size.get(),
                            beside,
                        });
                    }
                    cx.notify();
                }),
            )
    }

    pub(super) fn drag_preview(
        &mut self,
        event: &gpui::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.preview_drag else {
            return;
        };
        // The button was let go outside of the window.
        if event.pressed_button != Some(MouseButton::Left) {
            self.preview_drag = None;
            return cx.notify();
        }
        let scale = look(cx).wide(1.);
        let by = drag.from - event.position;
        if drag.beside {
            // Remember what will be on screen, not what was asked for.
            let width = (drag.size.width + by.x) / scale;
            let width = arrange::preview(self.width, look(cx), Some(width));
            let width = width.map(|width| width / scale);
            state::change(cx, |saved| saved.preview_width = width);
        } else {
            let most = window.viewport_size().height * 0.75;
            let height = (drag.size.height + by.y).clamp(px(140.), most.max(px(140.)));
            state::change(cx, |saved| saved.preview_height = Some(height / scale));
        }
        cx.notify();
    }

    pub(super) fn close_preview(&mut self, cx: &mut App) -> bool {
        let preview = self.preview.take();
        let had = preview.is_some();
        if let Some(mut preview) = preview {
            preview.clear(cx);
        }
        had
    }

    /// Show the selected item, if it is another one now.
    pub(super) fn update_preview(&mut self, cx: &mut Context<Self>) {
        let Some(mut preview) = self.preview.take() else {
            return;
        };
        let subject = Subject::of(self);
        let remote = volumes::remote(self.path(), cx);
        preview.look(
            subject,
            !remote,
            false,
            |this: &mut Self| this.preview.as_mut(),
            cx,
        );
        self.preview = Some(preview);
    }

    /// The preview beside the list, `width` wide, or below it.
    pub(super) fn preview_view(
        &self,
        preview: &Glance,
        width: Option<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = look(cx);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(look.row()))
            .pl(px(12.))
            .pr(px(4.))
            .bg(rgb(look.chrome))
            .border_b_1()
            .border_color(rgb(look.separator))
            .text_size(px(12.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Preview"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(look.text2))
                    .child(preview.note()),
            )
            .child(
                div()
                    .id("close-preview")
                    .flex_none()
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .hover(|s| s.bg(rgb(look.list)))
                    .child(icon(Icon::Close, 14., look.text2))
                    .on_click(Self::press(Id::Preview, cx)),
            );
        let remote = volumes::remote(self.path(), cx);
        let inside = remote.then(|| "Not counted on network drives".into());
        div()
            .id("preview")
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(look.list))
            .border_color(rgb(look.border))
            .map(|d| match width {
                Some(width) => d.w(width).h_full().border_l_1(),
                None => {
                    let height = state::get(cx).preview_height;
                    let d = d.w_full().max_h(relative(0.8)).border_t_1();
                    match height {
                        Some(height) => d.h(look.wide(height)),
                        None => d.h(relative(0.56)),
                    }
                }
            })
            .child({
                let size = self.preview_size.clone();
                gpui::canvas(
                    move |bounds, _, _| {
                        // The border is outside of these bounds.
                        let (mut all, border) = (bounds.size, px(1.));
                        match width {
                            Some(_) => all.width += border,
                            None => all.height += border,
                        }
                        size.set(all)
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .size_full()
            })
            .child(header)
            .child(preview.body(look))
            .children(preview.facts(inside, width.is_none(), look))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn bounded_text_handles_split_unicode_and_rejects_binary() {
        let mut bytes = vec![b'a'; TEXT_BYTES - 1];
        bytes.extend("🦀".as_bytes());
        let (value, true) = text(&bytes, TEXT_BYTES).unwrap() else {
            panic!()
        };
        assert_eq!(value.len(), TEXT_BYTES - 1);
        // These are no failures. There is just nothing to show.
        let binary = text(b"bad\x00data", 99).err().unwrap();
        assert_eq!(binary.kind(), io::ErrorKind::Unsupported);
        assert!(text(b"\xff", 99).is_err());
        assert!(matches!(text("Привет".as_bytes(), 99), Ok((_, false))));
    }

    #[test]
    fn decodes_png_to_bgra_and_handles_corruption() {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[240, 34, 8, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let Content::Image(frame, 1, 1) = decode(&png, ImageFormat::Png).unwrap() else {
            panic!()
        };
        assert_eq!(frame.as_bytes(0).unwrap(), [8, 34, 240, 255]);
        assert!(decode(&png[..10], ImageFormat::Png).is_err());
    }

    #[test]
    fn preview_rejects_stale_files_and_links() -> io::Result<()> {
        let dir = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-preview-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let file = dir.join("file");
        let saved = dir.join("saved");
        fs::write(&file, "test")?;
        let m = dir.metadata()?;
        let id = (m.dev(), m.ino());
        let inode = file.metadata()?.ino();
        assert!(matches!(read(&file, id, inode)?, Content::Text(_, false)));
        fs::rename(&file, &saved)?;
        fs::write(&file, "other")?;
        assert!(read(&file, id, inode).is_err());
        fs::remove_file(&file)?;
        symlink(&saved, &file)?;
        assert!(read(&file, id, inode).is_err());
        fs::remove_dir_all(dir)
    }

    #[test]
    fn facts_come_from_the_item_that_was_listed() -> io::Result<()> {
        let dir = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-facts-{}", std::process::id()));
        fs::create_dir_all(dir.join("album/inside"))?;
        for name in ["album/one", "album/.hidden"] {
            fs::write(dir.join(name), "")?;
        }
        let parent = dir.metadata()?;
        let subject = |name: &str, kind| Subject {
            folder: dir.clone(),
            parent: (parent.dev(), parent.ino()),
            name: name.into(),
            inode: dir.join(name).metadata().unwrap().ino(),
            kind,
            label: String::new(),
            size: None,
            modified: None,
            created: None,
            added: None,
            hidden: false,
        };
        let album = subject("album", Kind::Folder);
        let found = report(&album, true);
        assert_eq!(found.inside.as_deref(), Some("2 items, 1 folder"));
        assert!(found.content.is_none() && found.created.is_some());
        let all = Subject {
            hidden: true,
            ..album.clone()
        };
        assert_eq!(
            report(&all, true).inside.as_deref(),
            Some("3 items, 1 folder")
        );
        // Nobody asked, so the folder is not read.
        assert_eq!(report(&album, false).inside, None);
        // Another folder with the same name has nothing to say here.
        fs::rename(dir.join("album"), dir.join("moved"))?;
        fs::create_dir(dir.join("album"))?;
        let other = report(&album, true);
        assert!(other.inside.is_none() && other.created.is_none());
        assert_eq!(inside(0, 0), "Nothing visible");
        assert_eq!(inside(1_200, 7), "1,200 items, 7 folders");
        fs::remove_dir_all(dir)
    }
}
