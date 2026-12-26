//! How the window divides its width. All of these rules are in one place.
use super::theme::Look;
use gpui::{px, Pixels};

/// The sidebar until somebody drags its edge.
pub(super) const SIDEBAR: f32 = 152.;
/// Narrower than this, names are hard to read.
pub(super) const SIDEBAR_LEAST: f32 = 110.;
pub(super) const SIDEBAR_MOST: f32 = 480.;
/// Over a list it can be wider, since it takes no room from it.
const SIDEBAR_OVER: f32 = 200.;
/// What a list keeps next to a docked sidebar.
const ONE_PANE: f32 = 440.;
const EACH_PANE: f32 = 340.;
/// Two panes in a narrower window show both headers and one list.
const STACKED: f32 = 600.;

/// How wide a preview is beside its list. None puts it below, where the list is
/// too narrow to share its width.
fn preview_width(pane: f32, scale: f32, wished: Option<f32>) -> Option<f32> {
    let width = match wished {
        // The list keeps enough of its width to stay a list.
        Some(wished) => {
            (wished * scale).clamp(200. * scale, (pane - 260. * scale).max(200. * scale))
        }
        None => (pane * 0.45).clamp(280. * scale, 420. * scale),
    };
    (pane >= 600. * scale).then(|| width.round())
}

pub(super) fn preview(pane: Pixels, look: Look, wished: Option<f32>) -> Option<Pixels> {
    preview_width(pane.into(), look.wide(1.) / px(1.), wished).map(px)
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
    /// `scale` is 1 for the smallest text. The widths grow with it. `sidebar` is
    /// how wide it should be, or None if it is hidden.
    fn of(window: f32, scale: f32, split: bool, sidebar: Option<f32>) -> Self {
        let wished = sidebar.unwrap_or(SIDEBAR) * scale;
        let lists = if split { 2. * EACH_PANE } else { ONE_PANE } * scale;
        // In a small window a wide one gives way before it leaves.
        let width = wished.min((window - lists).max(SIDEBAR * scale)).round();
        let stacked = split && window < STACKED * scale;
        let fits = if split {
            !stacked && (window - width) / 2. >= EACH_PANE * scale
        } else {
            window - width >= ONE_PANE * scale
        };
        let docked = sidebar.is_some() && fits;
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

    pub(super) fn new(window: Pixels, look: Look, split: bool, sidebar: Option<f32>) -> Self {
        Self::of(window.into(), look.wide(1.) / px(1.), split, sidebar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_goes_beside_a_wide_list_and_below_a_narrow_one() {
        assert_eq!(preview_width(599., 1., None), None);
        assert_eq!(preview_width(600., 1., None), Some(280.));
        assert_eq!(preview_width(708., 1., None), Some(319.));
        assert_eq!(preview_width(1_600., 1., None), Some(420.));
        // Somebody dragged its edge. The list keeps its part.
        assert_eq!(preview_width(1_600., 1., Some(900.)), Some(900.));
        assert_eq!(preview_width(1_000., 1., Some(900.)), Some(740.));
        assert_eq!(preview_width(1_000., 1., Some(20.)), Some(200.));
        assert_eq!(preview_width(599., 1., Some(300.)), None);
        // Two panes in the usual window are narrow.
        assert_eq!(
            preview_width(
                Arrangement::of(860., 1., true, Some(SIDEBAR)).pane,
                1.,
                None
            ),
            None
        );
        assert_eq!(preview_width(860., 20. / 13., None), None);
    }

    #[test]
    fn the_sidebar_docks_only_where_lists_keep_their_room() {
        let docked = |window, split| Arrangement::of(window, 1., split, Some(SIDEBAR)).docked;
        assert!(docked(592., false) && !docked(591., false));
        assert!(docked(832., true) && !docked(831., true));
        // The usual window has room for all of it.
        let usual = Arrangement::of(860., 1., true, Some(SIDEBAR));
        assert_eq!((usual.docked, usual.pane), (true, 353.));
        assert_eq!(Arrangement::of(860., 1., false, Some(SIDEBAR)).pane, 708.);
        assert_eq!(Arrangement::of(860., 1., false, None).pane, 860.);
        // Larger text needs a wider window.
        assert!(!Arrangement::of(860., 20. / 13., false, Some(SIDEBAR)).docked);
        // Below 600 there is one list, with all of the width.
        let stacked = |window| Arrangement::of(window, 1., true, Some(SIDEBAR));
        assert!(stacked(599.).stacked && !stacked(600.).stacked);
        assert_eq!((stacked(480.).pane, stacked(480.).docked), (480., false));
        assert!(!Arrangement::of(480., 1., false, Some(SIDEBAR)).stacked);
        assert!(Arrangement::of(860., 20. / 13., true, Some(SIDEBAR)).stacked);
        // Over a list it takes nothing away.
        let narrow = Arrangement::of(480., 1., false, Some(SIDEBAR));
        assert_eq!((narrow.pane, narrow.sidebar), (480., 200.));
    }

    #[test]
    fn a_wide_sidebar_gives_way_before_it_leaves() {
        let of = |window, width| Arrangement::of(window, 1., false, Some(width));
        assert_eq!(
            (of(1000., 300.).sidebar, of(1000., 300.).pane),
            (300., 700.)
        );
        assert_eq!((of(700., 300.).sidebar, of(700., 300.).pane), (260., 440.));
        assert!(of(592., 300.).docked && !of(591., 300.).docked);
        // A narrow one stays as it is.
        assert_eq!(of(1000., 120.).sidebar, 120.);
    }
}
