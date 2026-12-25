//! Rename in the list. The name of an item turns into a text field in its row.
//! The new name belongs to that item, wherever the selection or the row goes.
use super::{
    commands::Kind,
    field::{self, TextField},
    theme::Look,
    transfer::Source,
    work::{Claim, Request, Step},
    *,
};
use ferrum::operations::Operation;
use gpui::{Div, Entity, Subscription, Task};

pub(super) struct Naming {
    item: Source,
    field: Entity<TextField>,
    _watch: [Subscription; 2],
    /// The name as the field showed it first.
    before: String,
    /// The last name that was tried cannot be used. The bar says why.
    wrong: bool,
    _check: Option<Task<()>>,
}

impl Naming {
    fn is_for(&self, entry: &Entry) -> bool {
        self.item.inode == entry.inode && self.item.path.file_name() == Some(&entry.name)
    }
}

/// How much of a name is selected at first: all but the extension. A folder has
/// none, even if there is a dot in its name.
fn stem(name: &str, kind: Kind) -> usize {
    let stem = match kind {
        Kind::Folder | Kind::Other => None,
        Kind::File | Kind::Package | Kind::Link => Path::new(name).file_stem(),
    };
    stem.map_or(name.len(), OsStr::len)
}

/// Why nothing can have this name.
fn refused(name: &str) -> Option<&'static str> {
    match name {
        "" => Some("Type a name, or press Esc to keep the old one."),
        "." | ".." => Some("macOS uses this name for folders. Type another one."),
        _ if name.contains('/') => Some("A name cannot have a slash. Type another one."),
        _ if name.contains('\0') => Some("This name has a character that no file can have."),
        // What APFS takes, in bytes.
        _ if name.len() > 255 => Some("This name is too long. Type a shorter one."),
        _ => None,
    }
}

fn step(item: &Source, name: &str) -> Step {
    Step {
        operation: Operation::Rename(item.path.clone(), item.path.with_file_name(name)),
        directory_id: item.parent,
        inode: Some(item.inode),
    }
}

impl Explorer {
    /// Turn the name of the selected item into a text field.
    pub(super) fn start_naming(&mut self, cx: &mut Context<Self>) {
        if self.naming.is_some() || self.mutations_disabled() || self.has_several() {
            return;
        }
        let (Some(folder), Some(entry)) = (self.browser.current(), self.selected_entry()) else {
            return;
        };
        let item = Source::listed(folder, entry);
        let name = entry.name.to_string_lossy().into_owned();
        let kind = Kind::of(entry);
        self.clear_letters(cx);
        let (field, watch) = overlay::field(cx, |this, _| {
            // Another name gets another chance.
            if let Some(naming) = this.naming.as_mut().filter(|naming| naming.wrong) {
                naming.wrong = false;
                this.error = None;
            }
        });
        let before = field.update(cx, |field, cx| {
            field.set_text(&name, cx);
            // Characters that a field cannot show are gone.
            let shown = field.text().to_owned();
            field.select(0..stem(&shown, kind), cx);
            shown
        });
        self.naming = Some(Naming {
            item,
            field,
            _watch: watch,
            before,
            wrong: false,
            _check: None,
        });
        self.scroll_to_selected(ScrollStrategy::Center);
        cx.notify();
    }

    /// Leave the name as it is. True if one was being typed.
    pub(super) fn stop_naming(&mut self, cx: &mut Context<Self>) -> bool {
        let naming = self.naming.take();
        if naming.as_ref().is_some_and(|naming| naming.wrong) {
            self.error = None;
        }
        if naming.is_some() {
            cx.notify();
        }
        naming.is_some()
    }

    /// The listing changed. Stop if the item is not there any more.
    pub(super) fn keep_naming(&mut self, cx: &mut Context<Self>) {
        let entries = self.browser.current().map_or(&[][..], Browser::entries);
        let gone = self.naming.as_ref().filter(|naming| {
            let mut entries = entries.iter();
            !entries.any(|entry| naming.is_for(entry))
        });
        if let Some(name) = gone.map(|naming| naming.item.name()) {
            self.stop_naming(cx);
            let text = format!("{name} changed in the meantime. It was not renamed.");
            self.notice = Some(Notice::note(text));
        }
    }

    /// Keys while a name is typed. False leaves them to the input system, which
    /// writes into the field.
    pub(super) fn naming_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.naming.as_ref().map(|naming| naming.field.clone()) else {
            return false;
        };
        if field.read(cx).composing() {
            return false;
        }
        // Text goes only into a field that is on screen.
        self.scroll_to_selected(ScrollStrategy::Center);
        let key = &event.keystroke;
        match key.key.as_str() {
            "escape" => {
                self.stop_naming(cx);
            }
            "enter" if !key.modifiers.modified() && !menu::held(event) => self.accept_name(cx),
            "enter" | "tab" | "up" | "down" | "pageup" | "pagedown" => {}
            _ => return field.update(cx, |field, cx| field.key(key, cx)),
        }
        true
    }

    /// Return. The name is checked first, and the field stays if it is taken.
    fn accept_name(&mut self, cx: &mut Context<Self>) {
        let Some(naming) = &self.naming else {
            return;
        };
        let name = naming.field.read(cx).text().to_owned();
        if name == naming.before {
            self.stop_naming(cx);
            return;
        }
        let step = step(&naming.item, &name);
        let clash = || self.work.read(cx).clash(&Claim::of([&step.operation]));
        let why = refused(&name).map(str::to_owned).or_else(clash);
        let why = why.or_else(|| {
            let stale = self.browser.stale();
            stale.then(|| "The folder is unavailable. Reload it first.".into())
        });
        if let Some(why) = why {
            return self.refuse_name(why, cx);
        }
        let worker = cx.background_executor().spawn(async move {
            let check = step.operation.check_to(step.directory_id, step.inode, None);
            check.map(|()| step)
        });
        let check = cx.spawn(async move |view, cx| {
            let result = worker.await;
            let _ = view.update(cx, |this, cx| match result {
                Ok(step) => {
                    this.stop_naming(cx);
                    let request = Request {
                        steps: vec![step],
                        destination_id: None,
                    };
                    this.answered("Rename", Ok(Some(request)), cx);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let name = display(OsStr::new(&name));
                    let why = format!("There is already an item named {name}. Type another name.");
                    this.refuse_name(why, cx);
                }
                Err(error) => this.refuse_name(recovery::describe("Rename", &error), cx),
            });
        });
        if let Some(naming) = &mut self.naming {
            naming._check = Some(check);
        }
    }

    fn refuse_name(&mut self, why: String, cx: &mut Context<Self>) {
        if let Some(naming) = &mut self.naming {
            naming.wrong = true;
            self.error = Some(why);
            cx.notify();
        }
    }

    /// The field in place of the name, in the row of its item.
    pub(super) fn name_field(
        &self,
        entry: &Entry,
        active: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let naming = self.naming.as_ref().filter(|naming| naming.is_for(entry))?;
        let edge = if naming.wrong {
            look.danger
        } else {
            look.accent
        };
        let field = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h(px(look.row() - 4.))
            // The name stays where it was.
            .ml(px(-5.))
            .px(px(4.))
            .rounded(px(3.))
            .border_1()
            .border_color(rgb(edge))
            .bg(rgb(look.list))
            .text_color(rgb(look.text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.stop_naming(cx);
            }))
            // The row must not take this for a click or a drag.
            .on_any_mouse_down(|_, _, cx| {
                cx.set_global(Clicked(None));
                cx.stop_propagation();
            })
            .child(field::view(
                &naming.field,
                &self.focus,
                !self.has_overlay(),
                "Name",
                look,
            ));
        Some(columns::icon_and(entry, active, look, field))
    }

    /// The field that the Edit menu acts on.
    pub(super) fn naming_field(&self) -> Option<&Entity<TextField>> {
        self.naming.as_ref().map(|naming| &naming.field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::atomic::AtomicUsize};

    #[test]
    fn the_extension_is_left_alone() {
        for (name, kind, selected) in [
            ("report.txt", Kind::File, "report"),
            ("archive.tar.gz", Kind::File, "archive.tar"),
            ("Отчёт 1.md", Kind::File, "Отчёт 1"),
            ("README", Kind::File, "README"),
            (".gitignore", Kind::File, ".gitignore"),
            ("Demo.app", Kind::Package, "Demo"),
            ("version 1.2", Kind::Folder, "version 1.2"),
        ] {
            assert_eq!(&name[..stem(name, kind)], selected);
        }
    }

    #[test]
    fn some_names_are_never_possible() {
        let long = "é".repeat(128);
        for name in ["", ".", "..", "a/b", "a\0b", long.as_str()] {
            assert!(refused(name).is_some(), "{name:?}");
        }
        for name in [" ", "...", "a:b", "東京", &long[2..]] {
            assert!(refused(name).is_none(), "{name:?}");
        }
    }

    #[test]
    fn a_new_name_is_only_for_the_item_it_was_typed_for() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-naming-{}", std::process::id()));
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        for name in ["sample", "taken"] {
            fs::write(root.join(name), name)?;
        }
        let listing = Browser::open(root.clone())?;
        let item = Source::listed(&listing, &listing.entries()[0]);
        let run = |name: &str| {
            let request = Request {
                steps: vec![step(&item, name)],
                destination_id: None,
            };
            format!("{:?}", request.run(&AtomicUsize::new(0))).contains("failure: None")
        };
        let check = |name: &str| {
            let step = step(&item, name);
            step.operation.check_to(step.directory_id, step.inode, None)
        };
        let taken = check("taken").unwrap_err();
        assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists);
        assert!(!run("taken"));
        // Another spelling of its own name is free.
        check("Sample")?;
        fs::rename(root.join("sample"), root.join("saved"))?;
        fs::write(root.join("sample"), "replacement")?;
        assert!(check("other").is_err() && !run("other"));
        assert_eq!(fs::read(root.join("sample"))?, b"replacement");
        assert_eq!(fs::read(root.join("taken"))?, b"taken");
        assert!(!root.join("other").exists());
        fs::remove_dir_all(root)
    }
}
