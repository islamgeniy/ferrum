//! The few things that Ferrum lets people choose once. ⌘, opens them.
use super::{theme::Look, *};
use gpui::AnyElement;

/// Sizes to start with, in points.
const SIZES: [(&str, (f32, f32)); 3] = [
    ("Small", (860., 570.)),
    ("Medium", (1_100., 700.)),
    ("Large", (1_400., 900.)),
];

fn chip(
    id: &'static str,
    title: String,
    note: String,
    on: bool,
    look: Look,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(12.))
        .py(px(7.))
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(if on { look.accent } else { look.border }))
        .bg(rgb(if on { look.tint } else { look.list }))
        .hover(|s| s.border_color(rgb(look.accent)))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if on { look.accent } else { look.text }))
                .child(title),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(rgb(look.text2))
                .child(note),
        )
}

impl Explorer {
    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = true;
        cx.notify();
    }

    pub(super) fn settings_view(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let saved = state::get(cx);
        let opens = saved.opens;
        let moved = saved.sidebar_width.is_some()
            || saved.preview_width.is_some()
            || saved.preview_height.is_some();
        let now = window.viewport_size();
        let now = (f32::from(now.width).round(), f32::from(now.height).round());
        let measure = |(width, height): (f32, f32)| format!("{width} × {height}");
        let mut sizes = div().flex().flex_wrap().gap_2().child(
            chip(
                "size-last",
                "As I left it".into(),
                "The size when it closed".into(),
                opens.is_none(),
                look,
            )
            .on_click(cx.listener(|_, _, _, cx| {
                state::change(cx, |saved| saved.opens = None);
                cx.notify();
            })),
        );
        for (title, size) in SIZES {
            sizes = sizes.child(
                chip(
                    title,
                    title.into(),
                    measure(size),
                    opens == Some(size),
                    look,
                )
                .on_click(cx.listener(move |_, _, window, cx| {
                    state::change(cx, |saved| saved.opens = Some(size));
                    window.resize(gpui::size(px(size.0), px(size.1)));
                    cx.notify();
                })),
            );
        }
        // A size of their own, which none of the others is.
        let own = opens.filter(|size| SIZES.iter().all(|(_, other)| other != size));
        sizes = sizes.child(
            chip(
                "size-own",
                "This window".into(),
                measure(own.unwrap_or(now)),
                own.is_some(),
                look,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                state::change(cx, |saved| saved.opens = Some(now));
                cx.notify();
            })),
        );
        let heading = |title: &'static str, note: &'static str| {
            div()
                .mb(px(8.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(look.text2))
                        .child(note),
                )
        };
        let reset = toolbar::still_button("reset-sizes", "Reset", look);
        let reset = if moved {
            reset
                .hover(|s| s.border_color(rgb(look.accent)))
                .on_click(cx.listener(|_, _, _, cx| {
                    state::change(cx, |saved| {
                        saved.sidebar_width = None;
                        saved.preview_width = None;
                        saved.preview_height = None;
                    });
                    cx.notify();
                }))
        } else {
            reset.text_color(rgb(look.text2))
        };
        vec![
            div()
                .flex()
                .items_center()
                .h(px(40.))
                .pl(px(16.))
                .pr_2()
                .rounded_t(px(9.))
                .bg(rgb(look.chrome))
                .border_b_1()
                .border_color(rgb(look.separator))
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Settings"),
                )
                .child(
                    button("close-settings", "Esc", look)
                        .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx))),
                )
                .into_any_element(),
            div()
                .p(px(16.))
                .child(heading(
                    "Window size when Ferrum opens",
                    "A smaller screen makes the window smaller too.",
                ))
                .child(sizes)
                .child(div().my(px(16.)).h(px(1.)).bg(rgb(look.separator)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(
                            heading(
                                "Sidebar and preview",
                                "Drag their edges to change how large they are.",
                            )
                            .mb_0()
                            .flex_1(),
                        )
                        .child(reset),
                )
                .into_any_element(),
        ]
    }
}
