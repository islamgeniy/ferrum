//! How the window divides its width. All of these rules are in one place.
use super::theme::Look;
use gpui::{px, Pixels};

const SIDEBAR: f32 = 152.;
/// Over a list it can be wider, since it takes no room from it.
const SIDEBAR_OVER: f32 = 200.;
/// What a list keeps next to a docked sidebar.
const ONE_PANE: f32 = 440.;
const EACH_PANE: f32 = 340.;
/// Two panes in a narrower window show both headers and one list.
const STACKED: f32 = 600.;

/// How wide a preview is beside its list. None puts it below, where the list is
/// too narrow to share its width.
fn preview_width(pane: f32, scale: f32) -> Option<f32> {
    let width = (pane * 0.45).clamp(280. * scale, 420. * scale);
    (pane >= 600. * scale).then(|| width.round())
}

pub(super) fn preview(pane: Pixels, look: Look) -> Option<Pixels> {
    preview_width(pane.into(), look.wide(1.) / px(1.)).map(px)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Arrangement {
    /// The sidebar has a place beside the lists.
    pub(super) docked: bool,
    /// How wide it is there, or over a list.
    pub(super) sidebar: f32,
    /// How wide each pane is.
    pub(super) pane: f32,
    /// Only the focused list is on screen, below the headers of both.
    pub(super) stacked: bool,
}

impl Arrangement {
    /// `scale` is 1 for the smallest text. The widths grow with it.
    fn of(window: f32, scale: f32, split: bool, sidebar: bool) -> Self {
        let width = (SIDEBAR * scale).round();
        let stacked = split && window < STACKED * scale;
        let fits = if split {
            !stacked && (window - width) / 2. >= EACH_PANE * scale
        } else {
            window - width >= ONE_PANE * scale
        };
        let docked = sidebar && fits;
        let free = window - if docked { width } else { 0. };
        Self {
            docked,
            sidebar: if docked {
                width
            } else {
                width.max(SIDEBAR_OVER)
            },
            pane: if split && !stacked {
                ((free - 1.) / 2.).floor()
            } else {
                free
            },
            stacked,
        }
    }

    pub(super) fn new(window: Pixels, look: Look, split: bool, sidebar: bool) -> Self {
        Self::of(window.into(), look.wide(1.) / px(1.), split, sidebar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_goes_beside_a_wide_list_and_below_a_narrow_one() {
        assert_eq!(preview_width(599., 1.), None);
        assert_eq!(preview_width(600., 1.), Some(280.));
        assert_eq!(preview_width(708., 1.), Some(319.));
        assert_eq!(preview_width(1_600., 1.), Some(420.));
        // Two panes in the usual window are narrow.
        assert_eq!(
            preview_width(Arrangement::of(860., 1., true, true).pane, 1.),
            None
        );
        assert_eq!(preview_width(860., 20. / 13.), None);
    }

    #[test]
    fn the_sidebar_docks_only_where_lists_keep_their_room() {
        let docked = |window, split| Arrangement::of(window, 1., split, true).docked;
        assert!(docked(592., false) && !docked(591., false));
        assert!(docked(832., true) && !docked(831., true));
        // The usual window has room for all of it.
        let usual = Arrangement::of(860., 1., true, true);
        assert_eq!((usual.docked, usual.pane), (true, 353.));
        assert_eq!(Arrangement::of(860., 1., false, true).pane, 708.);
        assert_eq!(Arrangement::of(860., 1., false, false).pane, 860.);
        // Larger text needs a wider window.
        assert!(!Arrangement::of(860., 20. / 13., false, true).docked);
        // Below 600 there is one list, with all of the width.
        let stacked = |window| Arrangement::of(window, 1., true, true);
        assert!(stacked(599.).stacked && !stacked(600.).stacked);
        assert_eq!((stacked(480.).pane, stacked(480.).docked), (480., false));
        assert!(!Arrangement::of(480., 1., false, true).stacked);
        assert!(Arrangement::of(860., 20. / 13., true, true).stacked);
        // Over a list it takes nothing away.
        let narrow = Arrangement::of(480., 1., false, true);
        assert_eq!((narrow.pane, narrow.sidebar), (480., 200.));
    }
}
