use super::{
    transfer::{Source, Transfer},
    *,
};
use gpui::{Div, ExternalPaths, Stateful, WeakEntity};
use std::{cell::OnceCell, fs, os::unix::fs::MetadataExt, sync::Arc};

type Id = (u64, u64);

#[derive(Clone)]
pub(super) struct Destination {
    pub(super) path: PathBuf,
    pub(super) id: Id,
}

impl Source {
    /// An item that another app gave us.
    fn external(path: &Path) -> io::Result<Self> {
        let name = path
            .file_name()
            .filter(|_| path.is_absolute())
            .ok_or(io::ErrorKind::InvalidInput)?;
        let parent = path.parent().unwrap().canonicalize()?;
        let meta = parent.metadata()?;
        let path = parent.join(name);
        let item = fs::symlink_metadata(&path)?;
        if !(item.is_file() || item.is_dir() || item.is_symlink()) || item.dev() != meta.dev() {
            let name = commands::folder_name(&path);
            return Err(io::Error::other(format!("{name} cannot be copied")));
        }
        Ok(Self {
            path,
            parent: (meta.dev(), meta.ino()),
            inode: item.ino(),
        })
    }

    /// All of them, or none.
    pub(super) fn all_external(paths: &[PathBuf]) -> io::Result<Arc<[Self]>> {
        if paths.is_empty() {
            return Err(io::Error::other("There is nothing to copy"));
        }
        paths.iter().map(|path| Self::external(path)).collect()
    }
}

pub(super) enum Incoming {
    Internal(Arc<[Source]>),
    External(Vec<PathBuf>),
}

/// What a drag from a row takes along.
struct Dragged {
    item: Source,
    /// The list to take the whole selection from, if the row is part of it.
    list: Option<WeakEntity<Explorer>>,
    /// Filled when the drag begins, so that nothing can join it on the way.
    all: OnceCell<Arc<[Source]>>,
}

impl Dragged {
    fn all(&self, cx: &App) -> Arc<[Source]> {
        let all = || {
            let list = self.list.as_ref().and_then(|list| list.upgrade());
            let all = list.map(|list| list.read(cx).sources());
            let all = all.filter(|all| all.contains(&self.item));
            all.map_or_else(|| [self.item.clone()].into(), Into::into)
        };
        self.all.get_or_init(all).clone()
    }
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
        .drag_over::<Dragged>(|s, _, _, cx| s.border_2().border_color(rgb(look(cx).accent)))
        .drag_over::<ExternalPaths>(|s, _, _, cx| s.border_2().border_color(rgb(look(cx).accent)))
        .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
            let sources = dragged.all(cx);
            this.receive("Drop", Incoming::Internal(sources), folder.clone(), cx);
        }))
        .on_drop(cx.listener(move |this, source: &ExternalPaths, _, cx| {
            let paths = source.paths().to_vec();
            this.receive("Drop", Incoming::External(paths), to.clone(), cx);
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
        let dragged = Dragged {
            item: Source {
                path: path.clone(),
                parent: folder.directory_id,
                inode: entry.inode,
            },
            list: self.several.has(index).then(|| cx.weak_entity()),
            all: OnceCell::new(),
        };
        let element = element.on_drag(dragged, |dragged, _, _, cx| {
            let name = match &dragged.all(cx)[..] {
                [source] => source.name(),
                sources => bar::items(sources.len()),
            };
            cx.new(|_| DragLabel(format!("Copy  {name}")))
        });
        if entry.package {
            // Consume a package-row drop so it cannot fall through to the pane.
            element
                .on_drop(cx.listener(|this, _: &Dragged, _, cx| this.reject_package_drop(cx)))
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

    /// Items were dropped or pasted. Show the second step of a copy.
    pub(super) fn receive(
        &mut self,
        what: &'static str,
        incoming: Incoming,
        to: Destination,
        cx: &mut Context<Self>,
    ) {
        if self.mutations_disabled() {
            return;
        }
        // The question needs an answer, so bring it to the front.
        cx.emit(Ask::Focus);
        cx.activate(true);
        self.close_overlay(cx);
        self.stop_naming(cx);
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let folder = to.path.clone();
        let worker = cx.background_executor().spawn(async move {
            let sources = match incoming {
                Incoming::Internal(sources) => sources,
                Incoming::External(paths) => Source::all_external(&paths)?,
            };
            // Another folder may have taken its place since it was read.
            let meta = to.path.metadata()?;
            if (meta.dev(), meta.ino()) != to.id {
                return Err(io::Error::other("The folder changed. Reload it first."));
            }
            Ok(sources)
        });
        cx.spawn(async move |view, cx| {
            let sources = worker.await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match sources {
                    Ok(sources) => {
                        let transfer = Transfer {
                            sources,
                            moves: false,
                        };
                        this.confirm(transfer, folder, String::new(), cx);
                    }
                    Err(error) => this.error = Some(recovery::describe(what, &error)),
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
    fn dropped_items_keep_their_identities() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-drops-{}", std::process::id()));
        fs::create_dir(&root)?;
        let file = root.join("source");
        fs::write(&file, "original")?;
        symlink("source", root.join("shortcut"))?;
        symlink(&root, root.join("around"))?;
        let one = |path: PathBuf| Source::external(&path);
        let source = one(file.clone())?;
        assert_eq!(source.inode, file.metadata()?.ino());
        // The way there may have links. The item itself is never followed.
        assert_eq!(one(root.join("around/source"))?, source);
        let link = one(root.join("shortcut"))?;
        assert_eq!(
            link.inode,
            fs::symlink_metadata(root.join("shortcut"))?.ino()
        );
        // Several come together, in the order they were given, or not at all.
        let all = Source::all_external(&[root.join("shortcut"), file.clone()])?;
        assert_eq!(all[..], [link, source.clone()]);
        assert!(Source::all_external(&[file.clone(), root.join("missing")]).is_err());
        assert!(Source::all_external(&[]).is_err());
        assert!(one("relative".into()).is_err() && one("/".into()).is_err());
        fs::rename(&file, root.join("moved"))?;
        assert!(one(file.clone()).is_err());
        fs::write(&file, "replacement")?;
        assert_ne!(one(file)?, source);
        fs::remove_dir_all(root)
    }
}
