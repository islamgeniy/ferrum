//! How the window divides its width. All of these rules are in one place.
use super::theme::Look;
use gpui::{px, Pixels};

const SIDEBAR: f32 = 152.;
/// Over a list it can be wider, since it takes no room from it.
const SIDEBAR_OVER: f32 = 200.;
/// What a list keeps next to a docked sidebar.
const ONE_PANE: f32 = 440.;
const EACH_PANE: f32 = 340.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Arrangement {
    /// The sidebar has a place beside the lists.
    pub(super) docked: bool,
    /// How wide it is there, or over a list.
    pub(super) sidebar: f32,
    /// How wide each pane is.
    pub(super) pane: f32,
}

impl Arrangement {
    /// `scale` is 1 for the smallest text. The widths grow with it.
    fn of(window: f32, scale: f32, split: bool, sidebar: bool) -> Self {
        let width = (SIDEBAR * scale).round();
        let fits = if split {
            (window - width) / 2. >= EACH_PANE * scale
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
            pane: if split {
                ((free - 1.) / 2.).floor()
            } else {
                free
            },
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
        // Over a list it takes nothing away.
        let narrow = Arrangement::of(480., 1., false, true);
        assert_eq!((narrow.pane, narrow.sidebar), (480., 200.));
    }
}
