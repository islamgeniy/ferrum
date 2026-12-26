//! Icons in two colors, steel and hot, drawn on a 16 point grid.
use super::{commands::Kind, theme::Look};
use gpui::{div, prelude::*, px, rgb, svg, AssetSource, Div, SharedString, Svg};
use std::{borrow::Cow, ffi::OsStr, path::Path};

/// One path for each color. GPUI paints an image in a single color, so every
/// color is an image of its own.
#[derive(Clone, Copy)]
struct Shape {
    steel: &'static str,
    /// The back of a folder.
    shade: &'static str,
    hot: &'static str,
    /// Left out of the other paths, so that the row behind shows through.
    cut: &'static str,
    /// In one color, the hot part would disappear in the steel around it.
    hollow: bool,
}

const EMPTY: Shape = Shape {
    steel: "",
    shade: "",
    hot: "",
    cut: "",
    hollow: false,
};

macro_rules! icons {
    ($($name:ident { $($part:ident: $value:expr),* })*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(in super::super) enum Icon { $($name),* }

        pub(super) const SHAPES: &[(&str, Shape)] = &[$(
            (stringify!($name), Shape { $($part: $value,)* ..super::EMPTY })
        ),*];
    };
}
use icons;

#[path = "icons/shapes.rs"]
mod shapes;
pub(super) use shapes::Icon;
use shapes::SHAPES;

/// Serves "Name/part" to GPUI, which uses it as a mask for the text color.
pub(super) struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let Some((name, part)) = path.split_once('/') else {
            return Ok(None);
        };
        let Some((_, shape)) = SHAPES.iter().find(|(known, _)| *known == name) else {
            return Ok(None);
        };
        let Shape {
            steel,
            shade,
            hot,
            cut,
            hollow,
        } = *shape;
        let (inked, cut) = match part {
            "steel" => (steel.to_owned(), cut),
            "shade" => (shade.to_owned(), cut),
            "hot" => (hot.to_owned(), cut),
            "all" if hollow => (format!("{steel}{shade}"), hot),
            "all" => (format!("{steel}{shade}{hot}"), cut),
            _ => return Ok(None),
        };
        Ok(Some(
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="16" height="16"><path fill="white" d="M0 0H16V16H0Z"/><path d="{cut}"/></mask><path mask="url(#m)" d="{inked}"/></svg>"#
            )
            .into_bytes()
            .into(),
        ))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(SHAPES.iter().map(|(name, _)| (*name).into()).collect())
    }
}

fn part(icon: Icon, part: &str, size: f32, color: u32) -> Svg {
    svg()
        .path(format!("{}/{part}", SHAPES[icon as usize].0))
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

/// In one color, for selected rows, dimmed buttons and states.
pub(super) fn icon(icon: Icon, size: f32, color: u32) -> Svg {
    part(icon, "all", size, color)
}

/// In the colors of the icon set.
pub(super) fn painted(icon: Icon, size: f32, look: Look) -> Div {
    let shape = SHAPES[icon as usize].1;
    let layers = [
        ("steel", shape.steel, look.steel),
        ("shade", shape.shade, look.hot_shade),
        ("hot", shape.hot, look.hot),
    ];
    div().relative().flex_none().size(px(size)).children(
        layers
            .into_iter()
            .filter(|(_, path, _)| !path.is_empty())
            .map(|(name, _, color)| part(icon, name, size, color).absolute().top_0().left_0()),
    )
}

/// The icon in a row of a list. A selected row has a color of its own.
pub(super) fn in_row(shape: Icon, on: bool, look: Look) -> Div {
    if on {
        div()
            .flex_none()
            .child(icon(shape, look.icon(), look.sel_text))
    } else {
        painted(shape, look.icon(), look)
    }
}

/// Folders that macOS makes in the home folder have icons of their own.
pub(super) fn for_folder(path: &Path, home: Option<&Path>) -> Icon {
    if path == Path::new("/Applications") {
        return Icon::Applications;
    }
    let Some(home) = home else {
        return Icon::Folder;
    };
    if path == home {
        return Icon::Home;
    }
    let inside = path.parent() == Some(home);
    match path.file_name().and_then(OsStr::to_str).unwrap_or("") {
        "Desktop" if inside => Icon::Desktop,
        "Documents" if inside => Icon::Documents,
        "Downloads" if inside => Icon::Downloads,
        "Applications" if inside => Icon::Applications,
        "Pictures" if inside => Icon::Pictures,
        "Music" if inside => Icon::Music,
        "Movies" if inside => Icon::Movies,
        name if name.starts_with('.') => Icon::HiddenFolder,
        _ => Icon::Folder,
    }
}

pub(super) fn for_entry(kind: Kind, name: &OsStr) -> Icon {
    let extension = Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    let extension = extension.as_deref().unwrap_or("");
    match kind {
        Kind::Folder if name.as_encoded_bytes().starts_with(b".") => return Icon::HiddenFolder,
        Kind::Folder => return Icon::Folder,
        Kind::Package if extension == "app" => return Icon::Application,
        Kind::Package => return Icon::Package,
        Kind::Link => return Icon::Link,
        Kind::Other => return Icon::Other,
        Kind::File => {}
    }
    match extension {
        "avif" | "bmp" | "gif" | "heic" | "icns" | "ico" | "jpeg" | "jpg" | "png" | "psd"
        | "raw" | "svg" | "tif" | "tiff" | "webp" => Icon::Image,
        "aac" | "aiff" | "flac" | "m4a" | "mp3" | "ogg" | "wav" => Icon::Audio,
        "avi" | "m4v" | "mkv" | "mov" | "mp4" | "webm" => Icon::Video,
        "markdown" | "md" => Icon::Markdown,
        "log" | "rtf" | "text" | "txt" => Icon::Text,
        "pdf" => Icon::Pdf,
        "doc" | "docx" | "odt" | "pages" => Icon::Document,
        "csv" | "numbers" | "ods" | "tsv" | "xls" | "xlsx" => Icon::Sheet,
        "key" | "odp" | "ppt" | "pptx" => Icon::Slides,
        "htm" | "html" => Icon::Web,
        "otf" | "ttc" | "ttf" | "woff" | "woff2" => Icon::Font,
        "c" | "cc" | "cpp" | "cs" | "css" | "go" | "h" | "hpp" | "java" | "js" | "jsx" | "kt"
        | "lua" | "m" | "php" | "py" | "rb" | "rs" | "scss" | "sh" | "sql" | "swift" | "ts"
        | "tsx" | "vue" | "zig" => Icon::Code,
        "json" | "lock" | "plist" | "toml" | "xml" | "yaml" | "yml" => Icon::Data,
        "7z" | "bz2" | "gz" | "rar" | "tar" | "tgz" | "xz" | "zip" => Icon::Archive,
        "dmg" | "iso" => Icon::DiskImage,
        "mpkg" | "pkg" => Icon::Installer,
        _ => Icon::File,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::{tiny_skia, usvg};

    #[test]
    fn every_icon_draws_something_that_fits() {
        for (name, shape) in SHAPES {
            for (part, path) in [
                ("steel", shape.steel),
                ("shade", shape.shade),
                ("hot", shape.hot),
                ("all", "always"),
            ] {
                if path.is_empty() {
                    continue;
                }
                let name = format!("{name}/{part}");
                let image = Icons.load(&name).unwrap().expect(&name);
                let tree = usvg::Tree::from_data(&image, &usvg::Options::default()).expect(&name);
                assert_eq!((tree.size().width(), tree.size().height()), (16., 16.));
                let mut drawn = tiny_skia::Pixmap::new(64, 64).unwrap();
                let scale = tiny_skia::Transform::from_scale(4., 4.);
                resvg::render(&tree, scale, &mut drawn.as_mut());
                let inked = |x: u32, y: u32| drawn.pixel(x, y).unwrap().alpha() > 0;
                let count = (0..64 * 64).filter(|i| inked(i % 64, i / 64)).count();
                let least = if part == "all" { 150 } else { 20 };
                assert!(count > least, "{name} is nearly empty: {count}");
                let edge =
                    (0..64).any(|i| inked(i, 0) || inked(i, 63) || inked(0, i) || inked(63, i));
                assert!(!edge, "{name} is cut off");
            }
        }
        for name in ["Missing/all", "File/missing", "File"] {
            assert!(Icons.load(name).unwrap().is_none());
        }
    }

    #[test]
    fn a_symbol_is_cut_out_in_one_color_too() {
        for name in ["Application", "Disk", "DiskOff", "Home", "Pdf"] {
            let image = Icons.load(&format!("{name}/all")).unwrap().unwrap();
            let tree = usvg::Tree::from_data(&image, &usvg::Options::default()).unwrap();
            let mut drawn = tiny_skia::Pixmap::new(64, 64).unwrap();
            let scale = tiny_skia::Transform::from_scale(4., 4.);
            resvg::render(&tree, scale, &mut drawn.as_mut());
            // Ink, a gap and ink again somewhere in one line of pixels.
            let holes = (0..64).any(|y| {
                let ink = |x: &u32| drawn.pixel(*x, y).unwrap().alpha() > 200;
                let (first, last) = ((0..64).find(ink), (0..64).rev().find(ink));
                first
                    .zip(last)
                    .is_some_and(|(a, b)| !(a..b).all(|x| ink(&x)))
            });
            assert!(holes, "{name} is one solid shape");
        }
    }

    #[test]
    fn home_folders_get_their_own_icons() {
        let home = Path::new("/Users/me");
        let icon = |path| for_folder(Path::new(path), Some(home));
        assert_eq!(icon("/Users/me"), Icon::Home);
        assert_eq!(icon("/Users/me/Music"), Icon::Music);
        assert_eq!(icon("/Users/me/Projects/Music"), Icon::Folder);
        assert_eq!(icon("/Users/me/.config"), Icon::HiddenFolder);
        assert_eq!(icon("/Applications"), Icon::Applications);
    }

    #[test]
    fn files_get_an_icon_from_their_extension() {
        let icon = |kind, name| for_entry(kind, OsStr::new(name));
        assert_eq!(icon(Kind::File, "Photo.JPG"), Icon::Image);
        assert_eq!(icon(Kind::File, "main.rs"), Icon::Code);
        assert_eq!(icon(Kind::File, "Makefile"), Icon::File);
        assert_eq!(icon(Kind::File, ".gitignore"), Icon::File);
        assert_eq!(icon(Kind::Folder, "photos.png"), Icon::Folder);
        assert_eq!(icon(Kind::Folder, ".git"), Icon::HiddenFolder);
        assert_eq!(icon(Kind::Link, "main.rs"), Icon::Link);
        assert_eq!(icon(Kind::Package, "Ferrum.app"), Icon::Application);
        assert_eq!(icon(Kind::Package, "Trip.photoslibrary"), Icon::Package);
        assert_eq!(icon(Kind::Other, "socket"), Icon::Other);
    }
}
