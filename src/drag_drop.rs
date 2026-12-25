use super::*;
use ferrum::operations::Operation;
use gpui::{Div, ExternalPaths, PromptLevel, Stateful};
use std::{fs, os::unix::fs::MetadataExt};

type Id = (u64, u64);

#[derive(Clone)]
struct Source {
    path: PathBuf,
    parent: Id,
    inode: u64,
}

#[derive(Clone)]
struct Destination {
    path: PathBuf,
    id: Id,
}

impl Source {
    fn external(paths: &[PathBuf]) -> io::Result<Self> {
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

    fn copy(self, to: Destination, confirmed: bool) -> io::Result<Option<PathBuf>> {
        if !confirmed {
            return Ok(None);
        }
        let target = to
            .path
            .join(self.path.file_name().ok_or(io::ErrorKind::InvalidInput)?);
        Operation::Copy(self.path, target.clone()).run_checked_to(
            self.parent,
            Some(self.inode),
            Some(to.id),
        )?;
        Ok(Some(target))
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
        .on_drop(cx.listener(move |this, source: &Source, w, cx| {
            this.receive_drop(Incoming::Internal(source.clone()), folder.clone(), w, cx);
        }))
        .on_drop(cx.listener(move |this, source: &ExternalPaths, w, cx| {
            this.receive_drop(
                Incoming::External(source.paths().to_vec()),
                to.clone(),
                w,
                cx,
            );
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
        let element = element.on_drag(source, |item, _, _, cx| {
            cx.new(|_| DragLabel(format!("Copy  {}", display(item.path.file_name().unwrap()))))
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

    fn receive_drop(
        &mut self,
        incoming: Incoming,
        to: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mutations_disabled() {
            return;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        let handle = window.window_handle();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let result: io::Result<Option<PathBuf>> = async {
                let source = match incoming {
                    Incoming::Internal(source) => source,
                    Incoming::External(paths) => {
                        executor
                            .spawn(async move { Source::external(&paths) })
                            .await?
                    }
                };
                if source.parent == to.id {
                    return Err(io::Error::other("That item is already in this folder."));
                }
                let detail = format!(
                    "From  {}\nTo  {}",
                    display(source.path.as_os_str()),
                    display(to.path.as_os_str())
                );
                let prompt = handle
                    .update(cx, |_, w, cx| {
                        w.prompt(
                            PromptLevel::Info,
                            "Copy this item?",
                            Some(&detail),
                            &["Cancel", "Copy"],
                            cx,
                        )
                    })
                    .map_err(|_| io::Error::other("Window closed"))?;
                let confirmed = prompt.await.ok() == Some(1);
                executor
                    .spawn(async move { source.copy(to, confirmed) })
                    .await
            }
            .await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Some(path)) => {
                        this.reveal = Some(path);
                        this.act(Action::Refresh, cx);
                        this.notice = Some("Copied".into());
                    }
                    Ok(None) => (),
                    Err(e) => this.error = Some(recovery::describe("Drop", &e)),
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
    fn dropped_items_require_confirmation_and_both_identities() -> io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("ferrum-drops-{}", std::process::id()));
        fs::create_dir(&root)?;
        let folder = root.join("target");
        fs::create_dir(&folder)?;
        let meta = folder.metadata()?;
        let to = Destination {
            path: folder.clone(),
            id: (meta.dev(), meta.ino()),
        };
        let file = root.join("source");
        fs::write(&file, "original")?;
        let source = Source::external(std::slice::from_ref(&file))?;
        assert!(Source::external(&[file.clone(), folder.clone()]).is_err());
        assert!(source.clone().copy(to.clone(), false)?.is_none());
        assert!(!folder.join("source").exists());
        fs::rename(&folder, root.join("saved"))?;
        fs::create_dir(&folder)?;
        assert!(source.clone().copy(to.clone(), true).is_err());
        fs::remove_dir(&folder)?;
        fs::rename(root.join("saved"), &folder)?;
        fs::rename(&file, root.join("orig"))?;
        fs::write(&file, "replacement")?;
        assert!(source.copy(to.clone(), true).is_err());
        let source = Source::external(&[file])?;
        let copy = source.clone().copy(to.clone(), true)?.unwrap();
        assert_eq!(fs::read_to_string(&copy)?, "replacement");
        fs::write(&copy, "keep")?;
        assert_eq!(
            source.copy(to.clone(), true).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(copy)?, "keep");
        let link = root.join("shortcut");
        symlink("source", &link)?;
        let copied = Source::external(&[link])?.copy(to, true)?.unwrap();
        assert_eq!(fs::read_link(copied)?, Path::new("source"));
        fs::remove_dir_all(root)
    }
}
