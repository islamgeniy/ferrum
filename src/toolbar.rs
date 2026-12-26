//! Parts shared by the toolbar, pane headers and the bar.
use super::{
    commands::{Id, State},
    icons::{icon, painted, Icon},
    theme::{look, Look},
    *,
};
use gpui::{AnyElement, AnyView, Div, ShapedLine, SharedString, Stateful, TextRun};

/// A name and shortcut that appear when the pointer rests on a control.
struct Tip {
    text: SharedString,
    key: SharedString,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        div()
            .flex()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(look.border))
            .bg(rgb(look.overlay))
            .text_color(rgb(look.text))
            .text_size(px(12.))
            .child(self.text.clone())
            .child(div().text_color(rgb(look.text2)).child(self.key.clone()))
    }
}

/// What a control does, or why it cannot do it now.
pub(super) fn tip(id: Id, state: &State) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let command = id.command();
    let text: SharedString = match id.blocked(state) {
        Some(reason) => id.refusal(reason).into(),
        None => command.title.trim_end_matches('…').into(),
    };
    let key: SharedString = command.shortcut().into();
    move |_, cx| {
        let (text, key) = (text.clone(), key.clone());
        cx.new(|_| Tip { text, key }).into()
    }
}

pub(super) enum Face {
    Icon(Icon),
    Text(&'static str),
    /// A word with an arrow to the left or right pane.
    Toward(&'static str, Icon),
}

/// A toolbar button. A command that cannot run is dimmed but still explains itself.
pub(super) fn tool(id: Id, face: Face, on: bool, state: &State, look: Look) -> Stateful<Div> {
    let dim = id.blocked(state).is_some();
    let text = matches!(face, Face::Text(_) | Face::Toward(..));
    let color = match (dim, on) {
        (true, _) if text => look.text2,
        (true, _) => look.border,
        (_, true) => look.accent,
        _ => look.text,
    };
    div()
        .id(id.command().title)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(28.))
        .h(px(26.))
        .when(text, |d| d.px_2())
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(if on { look.accent } else { look.chrome }))
        .when(on, |d| d.bg(rgb(look.tint)))
        .when(!dim, |d| {
            d.hover(|s| s.bg(rgb(look.list)).border_color(rgb(look.border)))
        })
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(color))
        .child(match face {
            Face::Icon(shape) if dim || on => icon(shape, 16., color).into_any_element(),
            Face::Icon(shape) => painted(shape, 16., look).into_any_element(),
            Face::Text(text) => text.into_any_element(),
            Face::Toward(text, arrow) => {
                let arrow_first = arrow == Icon::ToLeft;
                let arrow = icon(arrow, 14., color);
                let line = div().flex().items_center().gap(px(4.));
                if arrow_first {
                    line.child(arrow).child(text)
                } else {
                    line.child(text).child(arrow)
                }
                .into_any_element()
            }
        })
        .tooltip(tip(id, state))
}

/// A bordered text button, for the bar and other views.
pub(super) fn button(id: &'static str, text: &'static str, look: Look) -> Stateful<Div> {
    still_button(id, text, look).hover(|s| {
        s.border_color(rgb(look.accent))
            .text_color(rgb(look.accent))
    })
}

/// The same button without an answer to the pointer.
pub(super) fn still_button(id: &'static str, text: &'static str, look: Look) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .h(px(24.))
        .px_2()
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(look.border))
        .bg(rgb(look.list))
        .text_color(rgb(look.text))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(text)
}

/// The last `max` folders on the way to `path`. The home folder is `~` and
/// starts the path.
pub(super) fn crumbs(path: &Path, home: Option<&Path>, max: usize) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for folder in path.ancestors() {
        if found.len() == max {
            break;
        }
        let at_home = home == Some(folder);
        let name = if at_home {
            "~".into()
        } else {
            display(folder.file_name().unwrap_or(folder.as_os_str()))
        };
        found.push((name, folder.to_owned()));
        if at_home {
            break;
        }
    }
    found.reverse();
    found
}

/// Split a name so that a narrow column can shorten the middle and keep the end,
/// which holds the extension. The end has at most 16 characters.
pub(super) fn shorten(name: &str) -> (&str, &str) {
    let marks = |c: char| matches!(c, '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}');
    let extension = name
        .rfind('.')
        .filter(|&dot| dot > 0)
        .map_or(0, |dot| name[dot..].chars().count());
    let keep = if extension > 12 { 6 } else { extension + 4 };
    if name.chars().count() < keep + 8 {
        return (name, "");
    }
    // Never separate an accent or a joined emoji from its base character.
    let at = name
        .char_indices()
        .rev()
        .skip(keep - 1)
        .find(|&(_, c)| !marks(c))
        .map_or(0, |(at, _)| at);
    name.split_at(at)
}

fn shape(text: &str, size: Pixels, weight: FontWeight, window: &Window) -> ShapedLine {
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.to_owned().into(), size, &[run], None)
}

/// How wide `text` is on one line.
pub(super) fn width(text: &str, size: Pixels, weight: FontWeight, window: &Window) -> Pixels {
    shape(text, size, weight, window).width
}

/// `text`, or as much of its start and end as fits in `room`. GPUI can only cut
/// the end, and measures before it knows how much room there is.
pub(super) fn fit(
    text: &str,
    room: Pixels,
    size: Pixels,
    weight: FontWeight,
    window: &Window,
) -> String {
    let line = shape(text, size, weight, window);
    if line.width <= room {
        return text.into();
    }
    let (head, tail) = shorten(text);
    let end = format!("…{tail}");
    let left = room - width(&end, size, weight, window);
    let cut = line
        .index_for_x(left.max(px(0.)))
        .unwrap_or(0)
        .min(head.len());
    // Text that runs right to left can point into the middle of a character.
    format!("{}{end}", text.get(..cut).unwrap_or("").trim_end())
}

/// A centered note where the list would be.
pub(super) fn empty(title: impl Into<SharedString>, note: &'static str, look: Look) -> Div {
    let title = title.into();
    div()
        .flex_1()
        .flex()
        .flex_col()
        .gap_2()
        .items_center()
        .justify_center()
        .px_4()
        .text_color(rgb(look.text2))
        .child(
            div()
                .text_color(rgb(look.text))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .when(!note.is_empty(), |d| d.child(note))
}

/// How many crumbs to leave out at the start so that the rest fit. The last one,
/// which is the open folder, always stays.
fn skipped(widths: &[Pixels], room: Pixels) -> usize {
    let mut used = px(0.);
    for (i, &width) in widths.iter().enumerate().rev() {
        used += width;
        if used > room {
            return (i + 1).min(widths.len() - 1);
        }
    }
    0
}

impl Explorer {
    /// The folders on the way to this one, as many as fit. Each opens on a click.
    /// With `asks`, a click beside them opens Go to Folder.
    pub(super) fn path_view(
        &self,
        max: usize,
        room: Pixels,
        focused: bool,
        asks: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const SIZE: Pixels = px(13.);
        const PADDING: Pixels = px(10.);
        let look = look(cx);
        let home = std::env::home_dir();
        let mut crumbs = crumbs(self.path(), home.as_deref(), max);
        let weight = if focused {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        };
        let last = crumbs.len() - 1;
        let widths: Vec<_> = crumbs
            .iter()
            .enumerate()
            .map(|(i, (text, _))| {
                if i == last {
                    width(text, SIZE, weight, window) + PADDING
                } else {
                    width(text, SIZE, FontWeight::NORMAL, window) + PADDING + px(8.)
                }
            })
            .collect();
        crumbs.drain(..skipped(&widths, room));
        let last = crumbs.len() - 1;
        let mut view = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .px_1()
            .id("path")
            .text_size(SIZE)
            .whitespace_nowrap()
            // The other folders stop a click on them.
            .when(asks, |d| {
                d.on_click(cx.listener(|this, _, window, cx| this.click(Id::GoTo, window, cx)))
            });
        for (i, (text, folder)) in crumbs.into_iter().enumerate() {
            let crumb = div().id(("crumb", i)).flex_none().px(PADDING / 2.);
            view = if i == last {
                view.child(
                    crumb
                        .text_color(rgb(if focused { look.text } else { look.text2 }))
                        .font_weight(weight)
                        .child(fit(&text, room - PADDING, SIZE, weight, window)),
                )
            } else {
                view.child(
                    crumb
                        .text_color(rgb(look.text2))
                        .hover(|s| s.text_color(rgb(look.accent)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_overlay(cx);
                            this.act(Action::Jump(folder.clone()), cx)
                        }))
                        .child(text),
                )
                .child(div().flex_none().text_color(rgb(look.text2)).child("›"))
            };
        }
        view.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_start_at_home_and_keep_the_nearest_folders() {
        let home = Some(Path::new("/Users/me"));
        let names = |path: &str, max| {
            crumbs(Path::new(path), home, max)
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(names("/Users/me", 5), "~");
        assert_eq!(names("/Users/me/Work/ferrum", 5), "~ Work ferrum");
        assert_eq!(names("/Users/me/Work/ferrum/src", 2), "ferrum src");
        assert_eq!(names("/Users/other/x", 5), "/ Users other x");
        assert_eq!(names("/", 3), "/");
        let crumbs = crumbs(Path::new("/Users/me/Work"), home, 5);
        assert_eq!(crumbs[0].1, Path::new("/Users/me"));
    }

    #[test]
    fn long_names_keep_their_extension_and_every_character() {
        assert_eq!(shorten("notes.txt"), ("notes.txt", ""));
        assert_eq!(
            shorten("quarterly-report-2026-final.xlsx"),
            ("quarterly-report-2026-f", "inal.xlsx")
        );
        for name in [
            "a-long-name-without-any-extension",
            ".a-hidden-file-with-a-long-name",
            "archive.with-a-very-long-last-part",
            "Отчёт за четвёртый квартал и\u{306}.docx",
            "family-👨\u{200d}👩\u{200d}👧\u{200d}👦-holiday-pictures.jpeg",
        ] {
            let (head, tail) = shorten(name);
            assert_eq!(format!("{head}{tail}"), name);
            assert!(tail.chars().count() <= 17, "{tail}");
            assert!(!tail.starts_with(['\u{306}', '\u{200d}']), "{tail}");
        }
    }

    #[test]
    fn crumbs_give_way_from_the_start() {
        let widths = [50., 60., 70., 80.].map(px);
        assert_eq!(skipped(&widths, px(300.)), 0);
        assert_eq!(skipped(&widths, px(260.)), 0);
        assert_eq!(skipped(&widths, px(220.)), 1);
        assert_eq!(skipped(&widths, px(100.)), 3);
        // The open folder stays even when it does not fit.
        assert_eq!(skipped(&widths, px(10.)), 3);
        assert_eq!(skipped(&[px(500.)], px(10.)), 0);
    }
}
