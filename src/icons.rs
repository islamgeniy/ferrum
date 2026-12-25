//! Single-color icons, drawn on a 16 point grid.
use super::commands::Kind;
use gpui::{prelude::*, px, rgb, svg, AssetSource, SharedString, Svg};
use std::{borrow::Cow, ffi::OsStr, path::Path};

macro_rules! icons {
    ($($name:ident $shape:literal)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(super) enum Icon { Folder, $($name),* }

        const SHAPES: &[(&str, &str)] = &[$((stringify!($name), $shape)),*];

        impl Icon {
            fn path(self) -> &'static str {
                match self {
                    Self::Folder => "Folder",
                    $(Self::$name => stringify!($name)),*
                }
            }
        }
    };
}

icons! {
    Back r#"<path d="M10 3.5 5.5 8l4.5 4.5"/>"#
    Forward r#"<path d="M6 3.5 10.5 8 6 12.5"/>"#
    Search r#"<circle cx="7" cy="7" r="4.2"/><path d="m10.2 10.2 3.3 3.3"/>"#
    Split r#"<rect x="2" y="3" width="12" height="10" rx="1.5"/><path d="M8 3v10"/>"#
    Close r#"<path d="m4.8 4.8 6.4 6.4M11.2 4.8l-6.4 6.4"/>"#
    Plus r#"<path d="M8 3.5v9M3.5 8h9"/>"#
    Warning r#"<path d="M8 2.4 14.4 13.4H1.6ZM8 6.6v3.2M8 11.5v.1"/>"#
    Error r#"<circle cx="8" cy="8" r="6"/><path d="M8 4.7v4M8 11v.1"/>"#
    Done r#"<circle cx="8" cy="8" r="6"/><path d="m5.3 8.2 1.9 1.9 3.5-3.9"/>"#
    Running r#"<path d="M8 2.2A5.8 5.8 0 1 1 2.2 8"/>"#
    Ascending r#"<path d="m5 9.5 3-3 3 3"/>"#
    Descending r#"<path d="m5 6.5 3 3 3-3"/>"#
    Filter r#"<path d="M2.5 3.5h11L9.4 8.5v4.2L6.6 11.2V8.5Z"/>"#
    Go r#"<path d="M2 12.8V4.3h4l1.4 1.5H14v2M7 11.4h6.6M11 8.8l2.6 2.6L11 14"/>"#
    Sidebar r#"<rect x="2" y="3" width="12" height="10" rx="1.5"/><path d="M6.2 3v10M3.8 5.6h.7M3.8 7.6h.7"/>"#
    Disk r#"<rect x="1.8" y="8.8" width="12.4" height="4.4" rx="1.2"/><path d="M2.3 9 4.3 3.6h7.4L13.7 9M11.6 11v.1"/>"#
    DiskOff r#"<rect x="1.8" y="8.8" width="12.4" height="4.4" rx="1.2"/><path d="M2.3 9 4.3 3.6h7.4L13.7 9M11.6 11v.1M2 2l12 12.4"/>"#
    ToRight r#"<path d="M3 8h9.8M9 4.3 12.8 8 9 11.7"/>"#
    ToLeft r#"<path d="M13 8H3.2M7 4.3 3.2 8 7 11.7"/>"#
    Prompt r#"<path d="m5.5 4 4 4-4 4"/>"#
    File r#"<path d="M3.5 1.8h5.7l3.3 3.3v9.1h-9ZM9.2 1.8v3.3h3.3"/>"#
    Text r#"<path d="M3.5 1.8h5.7l3.3 3.3v9.1h-9ZM9.2 1.8v3.3h3.3"/><path d="M5.7 8.2h4.6M5.7 10.8h4.6"/>"#
    Code r#"<path d="M3.5 1.8h5.7l3.3 3.3v9.1h-9ZM9.2 1.8v3.3h3.3"/><path d="M6.8 7.6 5.3 9.4l1.5 1.8M9.2 7.6l1.5 1.8-1.5 1.8"/>"#
    Data r#"<path d="M3.5 1.8h5.7l3.3 3.3v9.1h-9ZM9.2 1.8v3.3h3.3"/><path d="M5.7 8h.1M8 8h2.3M5.7 10.8h.1M8 10.8h2.3"/>"#
    Image r#"<rect x="1.8" y="3" width="12.4" height="10" rx="1.2"/><path d="m2 11 3.4-3.2 2.7 2.5 2-1.7 3.9 3.2"/><circle cx="10.7" cy="5.9" r=".9"/>"#
    Archive r#"<path d="M3.5 1.8h5.7l3.3 3.3v9.1h-9ZM9.2 1.8v3.3h3.3"/><path d="M7.2 3.8h1M7.2 5.8h1M7.2 7.8h1M6.6 9.6h2.3v2.2H6.6Z"/>"#
    Link r#"<path d="M3.5 1.8h5.7l3.3 3.3v9.1h-9ZM9.2 1.8v3.3h3.3"/><path d="M5.6 11.6c0-2.3 1.3-3.3 3.9-3.3M7.9 6.5l1.9 1.8-1.9 1.8"/>"#
    Package r#"<path d="M2.4 5 8 2.1 13.6 5v6L8 13.9 2.4 11ZM2.4 5 8 7.9 13.6 5M8 7.9v6"/>"#
}

const FOLDER: &str = r#"<path d="M1.4 4A1.3 1.3 0 0 1 2.7 2.7h3L7.2 4.3h6.1a1.3 1.3 0 0 1 1.3 1.3v6.6a1.3 1.3 0 0 1-1.3 1.3H2.7a1.3 1.3 0 0 1-1.3-1.3Z"/>"#;

/// Serves the shapes above to GPUI, which uses them as a mask for the text color.
pub(super) struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let start =
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16""#;
        let line = r#"fill="none" stroke="black" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round""#;
        let image = if path == "Folder" {
            Some(format!("{start}>{FOLDER}</svg>"))
        } else {
            SHAPES
                .iter()
                .find(|(name, _)| *name == path)
                .map(|(_, shape)| format!("{start} {line}>{shape}</svg>"))
        };
        Ok(image.map(|image| image.into_bytes().into()))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(SHAPES.iter().map(|(name, _)| (*name).into()).collect())
    }
}

pub(super) fn icon(icon: Icon, size: f32, color: u32) -> Svg {
    svg()
        .path(icon.path())
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

pub(super) fn for_entry(kind: Kind, name: &OsStr) -> Icon {
    match kind {
        Kind::Folder => return Icon::Folder,
        Kind::Package => return Icon::Package,
        Kind::Link => return Icon::Link,
        Kind::File | Kind::Other => {}
    }
    let extension = Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match extension.as_deref().unwrap_or("") {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "tiff" | "svg" | "ico" | "icns" => {
            Icon::Image
        }
        "txt" | "md" | "rtf" | "log" | "pdf" | "doc" | "docx" | "pages" => Icon::Text,
        "rs" | "c" | "h" | "cpp" | "m" | "swift" | "go" | "py" | "rb" | "js" | "ts" | "tsx"
        | "jsx" | "java" | "kt" | "sh" | "html" | "css" | "sql" => Icon::Code,
        "json" | "yaml" | "yml" | "toml" | "xml" | "plist" | "csv" | "tsv" | "xlsx" | "lock" => {
            Icon::Data
        }
        "zip" | "gz" | "tgz" | "tar" | "bz2" | "xz" | "7z" | "rar" | "dmg" => Icon::Archive,
        _ => Icon::File,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::{tiny_skia, usvg};

    #[test]
    fn every_icon_draws_something_that_fits() {
        for name in SHAPES.iter().map(|(name, _)| *name).chain(["Folder"]) {
            let image = Icons.load(name).unwrap().expect(name);
            let tree = usvg::Tree::from_data(&image, &usvg::Options::default()).expect(name);
            assert_eq!((tree.size().width(), tree.size().height()), (16., 16.));
            let mut drawn = tiny_skia::Pixmap::new(64, 64).unwrap();
            let scale = tiny_skia::Transform::from_scale(4., 4.);
            resvg::render(&tree, scale, &mut drawn.as_mut());
            let inked = |x: u32, y: u32| drawn.pixel(x, y).unwrap().alpha() > 0;
            let count = (0..64 * 64).filter(|i| inked(i % 64, i / 64)).count();
            assert!(count > 150, "{name} is nearly empty: {count}");
            let edge = (0..64).any(|i| inked(i, 0) || inked(i, 63) || inked(0, i) || inked(63, i));
            assert!(!edge, "{name} is cut off");
        }
        assert!(Icons.load("Missing").unwrap().is_none());
    }

    #[test]
    fn files_get_an_icon_from_their_extension() {
        let icon = |kind, name| for_entry(kind, OsStr::new(name));
        assert_eq!(icon(Kind::File, "Photo.JPG"), Icon::Image);
        assert_eq!(icon(Kind::File, "main.rs"), Icon::Code);
        assert_eq!(icon(Kind::File, "Makefile"), Icon::File);
        assert_eq!(icon(Kind::File, ".gitignore"), Icon::File);
        assert_eq!(icon(Kind::Folder, "photos.png"), Icon::Folder);
        assert_eq!(icon(Kind::Link, "main.rs"), Icon::Link);
    }
}
