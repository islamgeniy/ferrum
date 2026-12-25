use super::*;
use gpui::{img, RenderImage, Task};
use image::{Frame, ImageFormat, ImageReader, Limits};
use std::{
    fs::File,
    io::{Cursor, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    sync::Arc,
};

const TEXT_BYTES: usize = 64 * 1024;
const IMAGE_BYTES: usize = 16 * 1024 * 1024;

enum Content {
    Text(String, bool),
    Image(Arc<RenderImage>, u32, u32),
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
            return Err(io::Error::other("Unsupported image format"));
        }
        let remaining = IMAGE_BYTES + 1 - bytes.len();
        stream.take(remaining as u64).read_to_end(&mut bytes)?;
        if bytes.len() > IMAGE_BYTES {
            return Err(io::Error::other("Image exceeds 16 MiB"));
        }
        return decode(&bytes, format);
    }
    text(&bytes)
}

fn text(bytes: &[u8]) -> io::Result<Content> {
    let cut = bytes.len() > TEXT_BYTES;
    let prefix = &bytes[..bytes.len().min(TEXT_BYTES)];
    let unsupported = || io::Error::other("No preview for this binary or non-UTF-8 file");
    let value = match std::str::from_utf8(prefix) {
        Ok(value) => value,
        Err(e) if cut && e.error_len().is_none() => {
            std::str::from_utf8(&prefix[..e.valid_up_to()]).unwrap()
        }
        Err(_) => return Err(unsupported()),
    };
    if value
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(unsupported());
    }
    Ok(Content::Text(
        value.replace("\r\n", "\n").replace('\t', "    "),
        cut,
    ))
}

fn decode(bytes: &[u8], format: ImageFormat) -> io::Result<Content> {
    let reader = || ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader().into_dimensions().map_err(io::Error::other)?;
    if width.max(height) > 8192 || u64::from(width) * u64::from(height) > 16_000_000 {
        return Err(io::Error::other(
            "Image exceeds 8192 pixels per side or 16 megapixels",
        ));
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    let mut decoder = reader();
    decoder.limits(limits);
    let mut image = decoder.decode().map_err(io::Error::other)?;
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

pub(super) struct Preview {
    title: String,
    content: Option<io::Result<Content>>,
    _load: Task<()>,
}

impl Explorer {
    pub(super) fn can_preview(&self) -> bool {
        !self.loading
            && !self.busy
            && self
                .browser
                .current()
                .and_then(|b| b.entries().get(self.selected))
                .is_some_and(|e| e.kind.is_file())
    }

    pub(super) fn open_preview(&mut self, cx: &mut Context<Self>) {
        if !self.can_preview() || self.preview.is_some() {
            return;
        }
        let folder = self.browser.current().unwrap();
        let entry = &folder.entries()[self.selected];
        let title = display(&entry.name);
        let path = folder.path().join(&entry.name);
        let id = folder.directory_id;
        let inode = entry.inode;
        let worker = cx
            .background_executor()
            .spawn(async move { read(&path, id, inode) });
        let load = cx.spawn(async move |view, cx| {
            let result = worker.await;
            let _ = view.update(cx, |this, cx| {
                if let Some(preview) = &mut this.preview {
                    preview.content = Some(result);
                    cx.notify();
                }
            });
        });
        self.preview = Some(Preview {
            title,
            content: None,
            _load: load,
        });
        cx.notify();
    }

    pub(super) fn clear_preview(&mut self, window: Option<&mut Window>, cx: &mut App) {
        if let Some(Ok(Content::Image(image, ..))) = self.preview.take().and_then(|p| p.content) {
            cx.drop_image(image, window);
        }
    }

    pub(super) fn close_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_preview(Some(window), cx);
        cx.notify();
    }
}

impl Preview {
    /// A line about the file for the bar.
    pub(super) fn info(&self) -> String {
        match &self.content {
            None => "Loading preview…".into(),
            Some(Err(_)) => "Preview unavailable. ⌘Y shows Quick Look.".into(),
            Some(Ok(Content::Image(_, w, h))) => format!("{w} × {h} pixels"),
            Some(Ok(Content::Text(_, true))) => "UTF-8  ·  First 64 KiB".into(),
            Some(Ok(Content::Text(_, false))) => "UTF-8".into(),
        }
    }

    pub(super) fn render(
        &self,
        view: &Explorer,
        window: &Window,
        cx: &mut Context<Explorer>,
    ) -> impl IntoElement {
        let look = look(cx);
        let title = toolbar::fit(
            &self.title,
            view.list_width(window) - px(120.),
            look.names(),
            FontWeight::SEMIBOLD,
            window,
        );
        let center = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .overflow_hidden();
        let body = match self.content.as_ref() {
            None => center,
            Some(Err(error)) => center
                .text_color(rgb(look.text2))
                .child(recovery::describe("Preview", error)),
            Some(Ok(Content::Image(image, ..))) => center
                .bg(rgb(look.chrome))
                .child(img(image.clone()).size_full()),
            Some(Ok(Content::Text(value, _))) => div().flex_1().min_h_0().flex().flex_col().child(
                div()
                    .id("text-preview")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .px_3()
                    .py(px(10.))
                    .font_family("Menlo")
                    .text_size(look.columns())
                    .line_height(look.names() + px(5.))
                    .child(if value.is_empty() {
                        "Empty file".into()
                    } else {
                        value.clone()
                    }),
            ),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .id(("preview", cx.entity_id()))
            .track_focus(&view.focus)
            .on_key_down(cx.listener(Explorer::key_down))
            .bg(rgb(look.list))
            .text_color(rgb(look.text))
            .text_size(look.names())
            .child(
                palette::field_row(look)
                    .pl_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        button("close-preview", "Done  Esc", look)
                            .on_click(cx.listener(|this, _, w, cx| this.close_preview(w, cx))),
                    ),
            )
            .child(body)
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
        let Content::Text(value, true) = text(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(value.len(), TEXT_BYTES - 1);
        assert!(text(b"bad\x00data").is_err());
        assert!(text(b"\xff").is_err());
        assert!(matches!(
            text("Привет".as_bytes()),
            Ok(Content::Text(_, false))
        ));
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
}
