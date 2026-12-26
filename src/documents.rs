//! Pictures and text of files that Ferrum cannot read by itself. macOS brings the
//! tools for that, so nothing else has to be installed.
use std::{
    ffi::{c_void, OsStr},
    fs,
    io::{self, Read},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

/// A file that takes longer than this has no preview.
const LONGEST: Duration = Duration::from_secs(12);
/// Pages of a PDF that are drawn.
pub(super) const PAGES: usize = 10;
const PAGE_WIDTH: f64 = 1_100.;

/// How to show a file, from the end of its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    /// Read it as it is.
    Plain,
    Workbook,
    Separated {
        tabs: bool,
    },
    /// Text with a layout that only macOS knows.
    Letter,
    /// Slides or a document. Quick Look turns them into a page.
    Page,
    /// Videos and sounds that the player of macOS knows.
    Movie,
    /// And those it does not know.
    Foreign,
    Pdf,
    /// macOS draws a picture of it.
    Picture,
}

pub(super) fn way(name: &OsStr) -> Way {
    let ending = Path::new(name).extension().and_then(OsStr::to_str);
    match ending.unwrap_or("").to_ascii_lowercase().as_str() {
        "xlsx" | "xlsm" => Way::Workbook,
        "csv" => Way::Separated { tabs: false },
        "tsv" => Way::Separated { tabs: true },
        "odt" | "rtf" => Way::Letter,
        "doc" | "docx" | "ppt" | "pptx" | "xls" => Way::Page,
        "mov" | "mp4" | "m4v" | "3gp" | "mp3" | "m4a" | "aac" | "wav" | "aif" | "aiff" | "flac" => {
            Way::Movie
        }
        "mkv" | "avi" | "webm" | "wmv" | "flv" | "ogg" | "opus" | "wma" => Way::Foreign,
        "pdf" => Way::Pdf,
        "heic" | "heif" | "tif" | "tiff" | "bmp" | "icns" | "ico" | "psd" | "svg" | "avif"
        | "raw" | "dng" | "cr2" | "nef" | "arw" | "ai" | "eps" | "key" | "pages" | "numbers"
        | "ods" | "odp" | "ttf" | "otf" | "ttc" | "usdz" => Way::Picture,
        _ => Way::Plain,
    }
}

/// A folder that only this user can read, which goes away again.
pub(super) struct Scratch(PathBuf);

impl Scratch {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ferrum-preview-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        // Left over from a Ferrum that crashed and had the same number.
        let _ = fs::remove_dir_all(&path);
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Run a tool of macOS, but not for long.
fn run(command: &mut Command) -> io::Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return match status.success() {
                true => Ok(()),
                false => Err(io::Error::other("macOS could not read this file")),
            };
        }
        if start.elapsed() > LONGEST {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("This file takes too long to read"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn some(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path)?;
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The words of a document, a little more than `limit` bytes if there are more.
pub(super) fn letter(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let scratch = Scratch::new()?;
    let out = scratch.0.join("text");
    run(Command::new("/usr/bin/textutil")
        .args(["-convert", "txt", "-encoding", "UTF-8", "-output"])
        .arg(&out)
        .arg(path))?;
    some(&out, limit)
}

/// A document as a web page. Its files go away with it.
pub(super) struct Web {
    pub(super) file: PathBuf,
    /// Of a slide or a sheet of paper, in points.
    pub(super) width: f64,
    _files: Scratch,
}

/// What Quick Look calls the page.
pub(super) const PAGE: &str = "Preview.html";

/// Nothing in the page can run or load from anywhere else.
const RULES: &str = concat!(
    r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; "#,
    r#"img-src file: data:; style-src 'unsafe-inline' file:; font-src file: data:"><style>html, body { margin: 0 !important }</style>"#,
);

/// How wide the page wants to be.
fn page_width(html: &str) -> f64 {
    let width = html.split_once("name=\"viewport\" content=\"width=");
    let width = width.map(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next());
    let width = width.flatten().and_then(|width| width.parse().ok());
    width
        .filter(|width| (200. ..5_000.).contains(width))
        .unwrap_or(800.)
}

/// All slides or pages. None if Quick Look has no page for this file.
pub(super) fn web(path: &Path) -> io::Result<Option<Web>> {
    /// Pictures are files of their own, so this is only text.
    const TEXT: usize = 24 * 1024 * 1024;
    let files = Scratch::new()?;
    run(Command::new("/usr/bin/qlmanage")
        .args(["-p", "-o"])
        .arg(&files.0)
        .arg(path))?;
    let Some(folder) = fs::read_dir(&files.0)?.flatten().next() else {
        return Ok(None);
    };
    let file = folder.path().join(PAGE);
    let html = match some(&file, TEXT) {
        Ok(html) if html.len() <= TEXT => String::from_utf8_lossy(&html).into_owned(),
        Ok(_) => return Err(too_large()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let html = match html.split_once("<head>") {
        Some((start, rest)) => format!("{start}<head>{RULES}{rest}"),
        None => format!("<head>{RULES}</head>{html}"),
    };
    fs::write(&file, &html)?;
    Ok(Some(Web {
        width: page_width(&html),
        file,
        _files: files,
    }))
}

fn too_large() -> io::Error {
    let why = "The preview of this file is too large to show";
    io::Error::new(io::ErrorKind::Unsupported, why)
}

/// A PNG of the first page, the first moment of a video or the whole picture.
/// None if macOS has none.
pub(super) fn picture(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let scratch = Scratch::new()?;
    run(Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", "1600", "-o"])
        .arg(&scratch.0)
        .arg(path))?;
    for entry in fs::read_dir(&scratch.0)? {
        let path = entry?.path();
        if path.extension() == Some(OsStr::new("png")) {
            if path.metadata()?.size() > limit as u64 {
                return Err(too_large());
            }
            return some(&path, limit).map(Some);
        }
    }
    Ok(None)
}

/// The color of every pixel, as blue, green, red and alpha.
pub(super) struct Page {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: Vec<u8>,
}

pub(super) struct Pdf {
    pub(super) pages: Vec<Page>,
    /// In the whole file.
    pub(super) count: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Transform([f64; 6]);

type Ref = *mut c_void;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: Ref,
        path: *const u8,
        length: isize,
        folder: u8,
    ) -> Ref;
    fn CFRelease(object: Ref);
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPDFDocumentCreateWithURL(url: Ref) -> Ref;
    fn CGPDFDocumentIsUnlocked(document: Ref) -> bool;
    fn CGPDFDocumentGetNumberOfPages(document: Ref) -> usize;
    fn CGPDFDocumentGetPage(document: Ref, number: usize) -> Ref;
    fn CGPDFPageGetBoxRect(page: Ref, which: i32) -> Rect;
    fn CGPDFPageGetRotationAngle(page: Ref) -> i32;
    fn CGPDFPageGetDrawingTransform(
        page: Ref,
        which: i32,
        rect: Rect,
        rotate: i32,
        keep_shape: bool,
    ) -> Transform;
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGBitmapContextCreate(
        data: Ref,
        width: usize,
        height: usize,
        bits: usize,
        row: usize,
        space: Ref,
        info: u32,
    ) -> Ref;
    fn CGContextSetRGBFillColor(context: Ref, r: f64, g: f64, b: f64, a: f64);
    fn CGContextFillRect(context: Ref, rect: Rect);
    fn CGContextScaleCTM(context: Ref, x: f64, y: f64);
    fn CGContextConcatCTM(context: Ref, transform: Transform);
    fn CGContextDrawPDFPage(context: Ref, page: Ref);
}

/// Releases what a function with Create in its name returned.
struct Owned(Ref);

impl Owned {
    fn new(object: Ref) -> io::Result<Self> {
        // Releasing null ends the app, so it must never get into an `Owned`.
        if object.is_null() {
            return Err(io::Error::other("macOS could not open or draw this PDF"));
        }
        Ok(Self(object))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: Not null, and nobody else releases it.
        unsafe { CFRelease(self.0) }
    }
}

/// Draw the first pages.
pub(super) fn pdf(path: &Path) -> io::Result<Pdf> {
    const CROP: i32 = 1;
    /// Blue, green, red and alpha in memory.
    const BGRA: u32 = 2 | 2 << 12;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: Every object is checked for null and released by `Owned`. A page
    // belongs to its document. The pixels outlive the context that draws them.
    unsafe {
        let url = Owned::new(CFURLCreateFromFileSystemRepresentation(
            std::ptr::null_mut(),
            bytes.as_ptr(),
            bytes.len() as isize,
            0,
        ))?;
        let document = Owned::new(CGPDFDocumentCreateWithURL(url.0))?;
        if !CGPDFDocumentIsUnlocked(document.0) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "This PDF has a password",
            ));
        }
        let space = Owned::new(CGColorSpaceCreateDeviceRGB())?;
        let count = CGPDFDocumentGetNumberOfPages(document.0);
        let mut pages = Vec::new();
        for number in 1..=count.min(PAGES) {
            let page = CGPDFDocumentGetPage(document.0, number);
            if page.is_null() {
                continue;
            }
            let area = CGPDFPageGetBoxRect(page, CROP);
            let (mut width, mut height) = (area.width.abs(), area.height.abs());
            if CGPDFPageGetRotationAngle(page) % 180 != 0 {
                (width, height) = (height, width);
            }
            if !(1. ..100_000.).contains(&width) || !(1. ..100_000.).contains(&height) {
                continue;
            }
            // A very long page gets narrower instead.
            let scale = (PAGE_WIDTH / width).min(4_000. / height);
            let (w, h) = ((width * scale).ceil(), (height * scale).ceil());
            let (across, down) = (w as usize, h as usize);
            let mut pixels = vec![0xff; across * down * 4];
            let context = Owned::new(CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                across,
                down,
                8,
                across * 4,
                space.0,
                BGRA,
            ))?;
            let paper = Rect {
                x: 0.,
                y: 0.,
                width,
                height,
            };
            CGContextScaleCTM(context.0, scale, scale);
            CGContextSetRGBFillColor(context.0, 1., 1., 1., 1.);
            CGContextFillRect(context.0, paper);
            CGContextConcatCTM(
                context.0,
                CGPDFPageGetDrawingTransform(page, CROP, paper, 0, true),
            );
            CGContextDrawPDFPage(context.0, page);
            drop(context);
            pages.push(Page {
                width: w as u32,
                height: h as u32,
                pixels,
            });
        }
        Ok(Pdf { pages, count })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(label: &str) -> PathBuf {
        let name = format!("ferrum-documents-{label}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        path.canonicalize().unwrap()
    }

    /// Two pages. The first is black on its left half, and the second lies on
    /// its side.
    pub(in super::super) const PDF: &str = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2/MediaBox[0 0 200 100]>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/Contents 5 0 R>>endobj\n4 0 obj<</Type/Page/Parent 2 0 R/Rotate 90>>endobj\n5 0 obj<</Length 17>>stream\n0 0 100 100 re f \nendstream endobj\ntrailer<</Root 1 0 R>>\n";

    #[test]
    fn a_pdf_is_drawn_page_by_page() {
        let folder = folder("pdf");
        let file = folder.join("Plan ü.pdf");
        fs::write(&file, PDF).unwrap();
        let pdf = pdf(&file).unwrap();
        assert_eq!((pdf.count, pdf.pages.len()), (2, 2));
        let page = &pdf.pages[0];
        assert_eq!((page.width, page.height), (1_100, 550));
        let pixel = |x: usize| &page.pixels[(200 * 1_100 + x) * 4..][..4];
        assert_eq!(
            (pixel(100), pixel(1_000)),
            (&[0, 0, 0, 255][..], &[255; 4][..])
        );
        assert_eq!((pdf.pages[1].width, pdf.pages[1].height), (1_100, 2_200));
        fs::write(&file, "no pdf").unwrap();
        assert!(super::pdf(&file).is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn macos_reads_letters_and_draws_pictures() {
        let folder = folder("tools");
        let text = folder.join("a.rtf");
        fs::write(&text, r"{\rtf1\ansi Gr\u252 ?n \b and\b0  more\par}").unwrap();
        let words = String::from_utf8(letter(&text, 1_000).unwrap()).unwrap();
        assert_eq!(words.trim(), "Grün and more");
        assert_eq!(letter(&text, 3).unwrap().len(), 4);
        let drawing = folder.join("-a.svg");
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="red"/></svg>"#;
        fs::write(&drawing, svg).unwrap();
        assert!(
            picture(&drawing, 10).is_err(),
            "too large is not the same as none"
        );
        let png = picture(&drawing, 1 << 20).unwrap().unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert!(letter(&folder.join("missing.docx"), 10).is_err());
        let words = folder.join("a.doc");
        run(Command::new("/usr/bin/textutil")
            .args(["-convert", "doc", "-output"])
            .arg(&words)
            .arg(&text))
        .unwrap();
        let page = web(&words).unwrap().unwrap();
        let html = fs::read_to_string(&page.file).unwrap();
        assert!(html.contains("default-src 'none'") && html.contains("more"));
        let file = page.file.clone();
        drop(page);
        assert!(!file.exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn names_decide_how_a_file_is_shown() {
        let way = |name: &str| way(OsStr::new(name));
        assert_eq!(way("Budget.XLSX"), Way::Workbook);
        assert_eq!((way("a.docx"), way("a.PPTX")), (Way::Page, Way::Page));
        assert_eq!((way("a.mp4"), way("a.mkv")), (Way::Movie, Way::Foreign));
        assert_eq!(
            page_width("<meta name=\"viewport\" content=\"width=736, x\">"),
            736.
        );
        assert_eq!(page_width("<p>"), 800.);
        assert_eq!(way("a.heic"), Way::Picture);
        assert_eq!(
            (way("a.png"), way("notes"), way(".pdf")),
            (Way::Plain, Way::Plain, Way::Plain)
        );
    }
}
