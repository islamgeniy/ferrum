//! What kind of item a name stands for, in words.
use crate::FileKind;
use std::{borrow::Cow, ffi::OsStr, path::Path};

const NAMES: &[(&str, &[&str])] = &[
    (
        "Archive",
        &["7z", "bz2", "gz", "rar", "tar", "tgz", "xz", "zip"],
    ),
    (
        "Audio",
        &["aac", "aiff", "flac", "m4a", "mp3", "ogg", "wav"],
    ),
    ("Disk image", &["dmg", "iso"]),
    ("Font", &["otf", "ttc", "ttf", "woff", "woff2"]),
    (
        "Image",
        &[
            "avif", "bmp", "gif", "heic", "icns", "ico", "jpeg", "jpg", "png", "psd", "raw", "svg",
            "tif", "tiff", "webp",
        ],
    ),
    ("Installer", &["pkg", "mpkg"]),
    ("Markdown", &["markdown", "md"]),
    ("PDF", &["pdf"]),
    ("Plain text", &["log", "text", "txt"]),
    ("Presentation", &["key", "odp", "ppt", "pptx"]),
    (
        "Spreadsheet",
        &["csv", "numbers", "ods", "tsv", "xls", "xlsx"],
    ),
    ("Video", &["avi", "m4v", "mkv", "mov", "mp4", "webm"]),
    ("Web page", &["htm", "html"]),
    ("Word document", &["doc", "docx"]),
    (
        "Source code",
        &[
            "c", "cc", "cpp", "cs", "css", "go", "h", "hpp", "java", "js", "jsx", "kt", "lua", "m",
            "php", "py", "rb", "rs", "scss", "sh", "sql", "swift", "ts", "tsx", "vue", "zig",
        ],
    ),
    (
        "Data",
        &["json", "lock", "plist", "toml", "xml", "yaml", "yml"],
    ),
];

pub(crate) fn describe(kind: FileKind, package: bool, name: &OsStr) -> Cow<'static, str> {
    let extension = || {
        Path::new(name)
            .extension()
            .and_then(OsStr::to_str)
            .map(str::to_lowercase)
    };
    match kind {
        FileKind::Directory if !package => "Folder".into(),
        FileKind::Directory if extension().as_deref() == Some("app") => "Application".into(),
        FileKind::Directory => "Package".into(),
        FileKind::Symlink => "Link".into(),
        FileKind::Other => "Other".into(),
        FileKind::File => {
            let Some(extension) = extension() else {
                return "File".into();
            };
            NAMES
                .iter()
                .find(|(_, list)| list.contains(&extension.as_str()))
                .map(|&(name, _)| Cow::Borrowed(name))
                .unwrap_or_else(|| {
                    // Long endings are usually part of the name.
                    if extension.chars().count() <= 5 {
                        format!("{} file", extension.to_uppercase()).into()
                    } else {
                        "File".into()
                    }
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_come_from_the_item_first_and_then_its_name() {
        let file = |name: &str| describe(FileKind::File, false, OsStr::new(name));
        assert_eq!(file("Photo.JPG"), "Image");
        assert_eq!(file("notes.txt"), "Plain text");
        assert_eq!(file("model.stl"), "STL file");
        assert_eq!(file("Makefile"), "File");
        assert_eq!(file(".gitignore"), "File");
        assert_eq!(file("release.candidate"), "File");
        let folder = |package, name: &str| describe(FileKind::Directory, package, OsStr::new(name));
        assert_eq!(folder(false, "photos.png"), "Folder");
        assert_eq!(folder(true, "Ferrum.app"), "Application");
        assert_eq!(folder(true, "Library.photoslibrary"), "Package");
        assert_eq!(
            describe(FileKind::Symlink, false, OsStr::new("a.txt")),
            "Link"
        );
    }

    #[test]
    fn no_ending_has_two_kinds() {
        let mut seen: Vec<&str> = NAMES.iter().flat_map(|(_, list)| *list).copied().collect();
        let count = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), count);
    }
}
