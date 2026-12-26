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
    ("OpenDocument text", &["odt"]),
    ("Pages document", &["pages"]),
    ("PDF", &["pdf"]),
    ("Rich text", &["rtf"]),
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

/// What people look for when they search by kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Folders,
    Images,
    Pdfs,
    Documents,
    Sheets,
    Slides,
    Audio,
    Video,
    Code,
    Archives,
    Apps,
}

impl Group {
    pub const ALL: [(Self, &'static str); 11] = [
        (Self::Folders, "Folders"),
        (Self::Images, "Images"),
        (Self::Pdfs, "PDF"),
        (Self::Documents, "Documents"),
        (Self::Sheets, "Spreadsheets"),
        (Self::Slides, "Presentations"),
        (Self::Audio, "Audio"),
        (Self::Video, "Video"),
        (Self::Code, "Code and data"),
        (Self::Archives, "Archives"),
        (Self::Apps, "Applications"),
    ];

    pub fn title(self) -> &'static str {
        let mut all = Self::ALL.into_iter();
        all.find(|(group, _)| *group == self)
            .map_or("", |(_, title)| title)
    }

    fn words(self) -> &'static [&'static str] {
        match self {
            Self::Folders | Self::Apps => &[],
            Self::Images => &["Image"],
            Self::Pdfs => &["PDF"],
            Self::Documents => &[
                "Word document",
                "Pages document",
                "OpenDocument text",
                "Rich text",
                "Plain text",
                "Markdown",
                "PDF",
            ],
            Self::Sheets => &["Spreadsheet"],
            Self::Slides => &["Presentation"],
            Self::Audio => &["Audio"],
            Self::Video => &["Video"],
            Self::Code => &["Source code", "Data", "Web page"],
            Self::Archives => &["Archive", "Disk image", "Installer"],
        }
    }

    /// How the names of these files end, without the dot.
    pub fn endings(self) -> impl Iterator<Item = &'static str> {
        let words = self.words();
        let known = NAMES.iter().filter(move |(name, _)| words.contains(name));
        known.flat_map(|(_, endings)| endings.iter().copied())
    }

    pub fn holds(self, kind: FileKind, package: bool, name: &OsStr) -> bool {
        match self {
            Self::Folders => kind.is_dir() && !package,
            Self::Apps => describe(kind, package, name) == "Application",
            // Some documents are packages, which are folders on the disk.
            _ if kind.is_file() || package => {
                let ending = Path::new(name).extension().and_then(OsStr::to_str);
                let ending = ending.map(str::to_lowercase);
                ending.is_some_and(|ending| self.endings().any(|known| known == ending))
            }
            _ => false,
        }
    }
}

/// The kind in words, such as "Image" or "Folder".
pub fn describe(kind: FileKind, package: bool, name: &OsStr) -> Cow<'static, str> {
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
    fn groups_hold_what_their_names_say() {
        let file = |group: Group, name: &str| group.holds(FileKind::File, false, OsStr::new(name));
        assert!(file(Group::Pdfs, "Plan.PDF") && file(Group::Documents, "Plan.pdf"));
        assert!(file(Group::Documents, "a.docx") && !file(Group::Documents, "a.xlsx"));
        assert!(file(Group::Sheets, "a.csv") && !file(Group::Images, "png"));
        let folder = |group: Group, package, name: &str| {
            group.holds(FileKind::Directory, package, OsStr::new(name))
        };
        assert!(folder(Group::Folders, false, "a.png") && !folder(Group::Images, false, "a.png"));
        assert!(folder(Group::Apps, true, "Mail.app") && !folder(Group::Folders, true, "Mail.app"));
        assert!(folder(Group::Documents, true, "old.pages"));
        for (group, title) in Group::ALL {
            assert_eq!(group.title(), title);
            let named = matches!(group, Group::Folders | Group::Apps);
            assert_eq!(group.endings().count() == 0, named, "{title}");
        }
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
