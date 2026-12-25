use super::{
    transfer::{Source, Transfer},
    *,
};
use gpui::{Div, ExternalPaths, Stateful};
use std::{fs, os::unix::fs::MetadataExt};

type Id = (u64, u64);

#[derive(Clone)]
struct Destination {
    path: PathBuf,
    id: Id,
}

impl Source {
    /// An item that another app gave us.
    pub(super) fn external(paths: &[PathBuf]) -> io::Result<Self> {
        let [path] = paths else {
            return Err(io::Error::other("Drop one item at a time."));
        };
        let name = path
            .file_name()
            .filter(|_| path.is_absolute())
            .ok_or(io::ErrorKind::InvalidInput)?;
        let parent = path.parent().unwrap().canonicalize()?;
        let meta = parent.metadata()?;
        let path = parent.join(name);
        let item = fs::symlink_metadata(&path)?;
        if !(item.is_file() || item.is_dir() || item.is_symlink()) || item.dev() != meta.dev() {
            return Err(io::Error::other("Unsupported drop source"));
        }
        Ok(Self {
            path,
            parent: (meta.dev(), meta.ino()),
            inode: item.ino(),
        })
    }
}

enum Incoming {
    Internal(Source),
    External(Vec<PathBuf>),
}

struct DragLabel(String);
impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        div()
            .px_3()
            .py_1()
            .rounded(px(5.))
            .bg(rgb(look.sel))
            .text_color(rgb(look.sel_text))
            .text_size(px(13.))
            .max_w(px(280.))
            .truncate()
            .child(self.0.clone())
    }
}

fn target(element: Stateful<Div>, to: Destination, cx: &mut Context<Explorer>) -> Stateful<Div> {
    let folder = to.clone();
    element
        .drag_over::<Source>(|s, _, _, cx| s.border_2().border_color(rgb(look(cx).accent)))
        .drag_over::<ExternalPaths>(|s, _, _, cx| s.border_2().border_color(rgb(look(cx).accent)))
        .on_drop(cx.listener(move |this, source: &Source, _, cx| {
            this.receive_drop(Incoming::Internal(source.clone()), folder.clone(), cx);
        }))
        .on_drop(cx.listener(move |this, source: &ExternalPaths, _, cx| {
            this.receive_drop(Incoming::External(source.paths().to_vec()), to.clone(), cx);
        }))
}

impl Explorer {
    pub(super) fn pane_drop(
        &self,
        element: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(folder) = self.browser.current() else {
            return element;
        };
        if self.mutations_disabled() {
            return element;
        }
        target(
            element,
            Destination {
                path: folder.path().to_owned(),
                id: folder.directory_id,
            },
            cx,
        )
    }

    pub(super) fn draggable(
        &self,
        element: Stateful<Div>,
        index: usize,
        entry: &Entry,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.mutations_disabled()
            || !(entry.kind.is_file() || entry.kind.is_dir() || entry.kind.is_symlink())
        {
            return element;
        }
        let folder = self.browser.current().unwrap();
        let path = folder.path().join(&entry.name);
        let source = Source {
            path: path.clone(),
            parent: folder.directory_id,
            inode: entry.inode,
        };
        // A drag takes one item, so it must not start on one of several.
        let element = element.when(!self.several.has(index), |d| {
            d.on_drag(source, |item, _, _, cx| {
                cx.new(|_| DragLabel(format!("Copy  {}", display(item.path.file_name().unwrap()))))
            })
        });
        if entry.package {
            // Consume a package-row drop so it cannot fall through to the pane.
            element
                .on_drop(cx.listener(|this, _: &Source, _, cx| this.reject_package_drop(cx)))
                .on_drop(cx.listener(|this, _: &ExternalPaths, _, cx| this.reject_package_drop(cx)))
        } else if entry.kind.is_dir() {
            target(
                element,
                Destination {
                    path,
                    id: (folder.directory_id.0, entry.inode),
                },
                cx,
            )
        } else {
            element
        }
    }

    fn reject_package_drop(&mut self, cx: &mut Context<Self>) {
        self.error = Some("Show package contents first to copy into a package.".into());
        cx.notify();
    }

    fn receive_drop(&mut self, incoming: Incoming, to: Destination, cx: &mut Context<Self>) {
        if self.mutations_disabled() {
            return;
        }
        // The question needs an answer, so bring it to the front.
        cx.emit(Ask::Focus);
        cx.activate(true);
        self.close_overlay(cx);
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let folder = to.path.clone();
        let worker = cx.background_executor().spawn(async move {
            let source = match incoming {
                Incoming::Internal(source) => source,
                Incoming::External(paths) => Source::external(&paths)?,
            };
            // Another folder may have taken its place since it was read.
            let meta = to.path.metadata()?;
            if (meta.dev(), meta.ino()) != to.id {
                return Err(io::Error::other("The folder changed. Reload it first."));
            }
            Ok(source)
        });
        cx.spawn(async move |view, cx| {
            let source = worker.await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match source {
                    Ok(source) => {
                        let transfer = Transfer {
                            sources: [source].into(),
                            moves: false,
                        };
                        this.confirm(transfer, folder, String::new(), cx);
                    }
                    Err(error) => this.error = Some(recovery::describe("Drop", &error)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_dropped_item_keeps_its_identity() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-drops-{}", std::process::id()));
        fs::create_dir(&root)?;
        let file = root.join("source");
        fs::write(&file, "original")?;
        symlink("source", root.join("shortcut"))?;
        symlink(&root, root.join("around"))?;
        let one = |path: PathBuf| Source::external(&[path]);
        let source = one(file.clone())?;
        assert_eq!(source.inode, file.metadata()?.ino());
        // The way there may have links. The item itself is never followed.
        assert_eq!(one(root.join("around/source"))?, source);
        let link = one(root.join("shortcut"))?;
        assert_eq!(
            link.inode,
            fs::symlink_metadata(root.join("shortcut"))?.ino()
        );
        assert!(Source::external(&[file.clone(), root.clone()]).is_err());
        assert!(Source::external(&[]).is_err());
        assert!(one("relative".into()).is_err() && one("/".into()).is_err());
        fs::rename(&file, root.join("moved"))?;
        assert!(one(file.clone()).is_err());
        fs::write(&file, "replacement")?;
        assert_ne!(one(file)?, source);
        fs::remove_dir_all(root)
    }
}
