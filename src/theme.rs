//! Colors and sizes of the Workbench design, for light and dark mode.
use gpui::{px, App, Global, Pixels, WindowAppearance};

pub(super) struct Colors {
    /// Behind the file list and previews.
    pub(super) list: u32,
    /// Behind the toolbar, headers and the bar.
    pub(super) chrome: u32,
    pub(super) overlay: u32,
    pub(super) text: u32,
    pub(super) text2: u32,
    pub(super) separator: u32,
    pub(super) border: u32,
    pub(super) accent: u32,
    pub(super) tint: u32,
    /// Behind selected text in a field.
    pub(super) mark: u32,
    /// The selected row in the focused pane.
    pub(super) sel: u32,
    pub(super) sel_text: u32,
    pub(super) sel_text2: u32,
    /// The selected row in the other pane.
    pub(super) off: u32,
    pub(super) off_border: u32,
    /// The two colors of icons, and the back of a folder.
    pub(super) steel: u32,
    pub(super) hot: u32,
    pub(super) hot_shade: u32,
    pub(super) danger: u32,
    pub(super) danger_tint: u32,
    pub(super) warn: u32,
    pub(super) warn_tint: u32,
    pub(super) ok: u32,
}

static LIGHT: Colors = Colors {
    list: 0xffffff,
    chrome: 0xf4f4f6,
    overlay: 0xffffff,
    text: 0x1d1e24,
    text2: 0x585b67,
    separator: 0xdcdde3,
    border: 0x81848f,
    accent: 0x4147bf,
    tint: 0xe6e7f8,
    mark: 0xb9bef2,
    sel: 0x4147bf,
    sel_text: 0xffffff,
    sel_text2: 0xe4e6ff,
    off: 0xe4e5eb,
    off_border: 0x767985,
    steel: 0x4c5160,
    hot: 0xdc4d0b,
    hot_shade: 0xb5380d,
    danger: 0xa92f34,
    danger_tint: 0xfbecec,
    warn: 0x85480a,
    warn_tint: 0xfbf1e0,
    ok: 0x14704b,
};

static DARK: Colors = Colors {
    list: 0x1e1f23,
    chrome: 0x2a2b30,
    overlay: 0x232429,
    text: 0xecedf2,
    text2: 0xaeb1bd,
    separator: 0x3c3e46,
    border: 0x868a97,
    accent: 0xa9aeff,
    tint: 0x363a63,
    mark: 0x474d96,
    sel: 0x5b62da,
    sel_text: 0xffffff,
    sel_text2: 0xffffff,
    off: 0x383a42,
    off_border: 0x8a8e9b,
    steel: 0xb4bac9,
    hot: 0xff8a3c,
    hot_shade: 0xc9501a,
    danger: 0xff9c9c,
    danger_tint: 0x45292c,
    warn: 0xf2bc6b,
    warn_tint: 0x43351f,
    ok: 0x74d3a3,
};

/// Text size and row height for each step of ⌘+.
const STEPS: [(f32, f32); 5] = [(13., 24.), (14., 26.), (15., 28.), (17., 32.), (20., 38.)];
pub(super) const LARGEST: usize = STEPS.len() - 1;

#[derive(Clone, Copy, Default)]
pub(super) struct Look {
    dark: bool,
    pub(super) step: usize,
}

impl Global for Look {}

impl std::ops::Deref for Look {
    type Target = Colors;

    fn deref(&self) -> &Colors {
        if self.dark {
            &DARK
        } else {
            &LIGHT
        }
    }
}

impl Look {
    /// File names.
    pub(super) fn names(self) -> Pixels {
        px(STEPS[self.step].0)
    }

    /// Columns beside the name.
    pub(super) fn columns(self) -> Pixels {
        px(STEPS[self.step].0 - 1.)
    }

    /// Column headers and small notes.
    pub(super) fn headers(self) -> Pixels {
        px(STEPS[self.step].0 - 2.)
    }

    pub(super) fn row(self) -> f32 {
        STEPS[self.step].1
    }

    pub(super) fn icon(self) -> f32 {
        (16. * STEPS[self.step].0 / STEPS[0].0).round()
    }

    /// Widths are given for the smallest text and grow with it.
    pub(super) fn wide(self, width: f32) -> Pixels {
        px(width * STEPS[self.step].0 / STEPS[0].0)
    }
}

pub(super) fn look(cx: &App) -> Look {
    cx.try_global().copied().unwrap_or_default()
}

pub(super) fn set_appearance(appearance: WindowAppearance, cx: &mut App) {
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    cx.set_global(Look { dark, ..look(cx) });
    cx.refresh_windows();
}

/// Change the text size. Returns how much taller rows are now.
pub(super) fn set_step(step: usize, cx: &mut App) -> f32 {
    let old = look(cx);
    let new = Look {
        step: step.min(LARGEST),
        ..old
    };
    cx.set_global(new);
    cx.refresh_windows();
    new.row() / old.row()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: u32, b: u32) -> f64 {
        let luminance = |color: u32| {
            let part = |shift: u32| {
                let value = f64::from(color >> shift & 255) / 255.;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
        };
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_and_controls_stay_readable_in_both_modes() {
        assert!((contrast(0xffffff, 0x000000) - 21.).abs() < 0.01);
        for (mode, c) in [("light", &LIGHT), ("dark", &DARK)] {
            for (name, front, behind) in [
                ("text on list", c.text, c.list),
                ("text on chrome", c.text, c.chrome),
                ("text on overlay", c.text, c.overlay),
                ("text on unfocused row", c.text, c.off),
                ("text2 on list", c.text2, c.list),
                ("text2 on chrome", c.text2, c.chrome),
                ("text2 on overlay", c.text2, c.overlay),
                ("text2 on unfocused row", c.text2, c.off),
                ("selected", c.sel_text, c.sel),
                ("selected columns", c.sel_text2, c.sel),
                ("accent on list", c.accent, c.list),
                ("accent on chrome", c.accent, c.chrome),
                ("accent on tint", c.accent, c.tint),
                ("selected text", c.text, c.mark),
                ("error", c.danger, c.danger_tint),
                ("text on error", c.text, c.danger_tint),
                ("danger on list", c.danger, c.list),
                ("warning", c.warn, c.warn_tint),
                ("text on warning", c.text, c.warn_tint),
                ("warn on list", c.warn, c.list),
                ("ok on list", c.ok, c.list),
                ("ok on chrome", c.ok, c.chrome),
            ] {
                let ratio = contrast(front, behind);
                assert!(ratio >= 4.5, "{mode}: {name} is {ratio:.2}");
            }
            for (name, front, behind) in [
                ("border on list", c.border, c.list),
                ("border on chrome", c.border, c.chrome),
                ("unfocused outline", c.off_border, c.list),
                ("steel on list", c.steel, c.list),
                ("steel on chrome", c.steel, c.chrome),
                ("steel on unfocused row", c.steel, c.off),
                ("hot on list", c.hot, c.list),
                ("hot on chrome", c.hot, c.chrome),
                ("hot on overlay", c.hot, c.overlay),
                ("hot on unfocused row", c.hot, c.off),
            ] {
                let ratio = contrast(front, behind);
                assert!(ratio >= 3., "{mode}: {name} is {ratio:.2}");
            }
            // Typing replaces this text, so it has to stand out.
            for behind in [c.list, c.overlay] {
                let ratio = contrast(c.mark, behind);
                assert!(ratio >= 1.7, "{mode}: selected text is {ratio:.2}");
            }
        }
    }

    #[test]
    fn every_size_leaves_room_around_the_text() {
        for (text, row) in STEPS {
            assert!(text >= 13. && row >= 24.);
            assert!(row / text >= 1.8, "{text} in {row}");
        }
    }
}
