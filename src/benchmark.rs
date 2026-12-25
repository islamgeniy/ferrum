//! Opt-in release benchmark. Run via scripts/benchmark.py.
use gpui::{App, ScrollStrategy, UniformListScrollHandle, Window};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSWindowOcclusionState};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

const FRAMES: usize = 180;
const HEARTBEAT: Duration = Duration::from_millis(10);
thread_local! {
    static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
}

struct Run {
    start: Instant,
    warm: bool,
    ready: bool,
    first_row: bool,
    last: Option<Instant>,
    intervals: Vec<f64>,
    /// The last heartbeat, and whether the window was visible then.
    beat: Option<(Instant, bool)>,
    /// The window was hidden at some point since the last render.
    hidden: bool,
    hidden_gaps: usize,
    hidden_ms: f64,
    /// Longest wait between heartbeats while the window stayed visible.
    stall_ms: f64,
}

impl Run {
    fn new(warm: bool) -> Self {
        Self {
            start: Instant::now(),
            warm,
            ready: false,
            first_row: false,
            last: None,
            intervals: Vec::with_capacity(FRAMES),
            beat: None,
            hidden: false,
            hidden_gaps: 0,
            hidden_ms: 0.,
            stall_ms: 0.,
        }
    }

    fn heartbeat(&mut self, now: Instant, visible: bool) {
        self.hidden |= !visible;
        if let Some((previous, true)) = self.beat.replace((now, visible)) {
            if visible {
                self.stall_ms = self.stall_ms.max(ms(now - previous));
            }
        }
    }

    /// GPUI stops rendering while macOS reports the window as fully covered, so
    /// an interval that includes such a period says nothing about scrolling.
    fn rendered(&mut self, now: Instant) {
        let hidden = std::mem::take(&mut self.hidden);
        if let Some(previous) = self.last.replace(now) {
            let interval = ms(now - previous);
            if hidden {
                self.hidden_gaps += 1;
                self.hidden_ms += interval;
            } else {
                self.intervals.push(interval);
            }
        }
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

pub fn start() {
    if std::env::var_os("FERRUM_BENCH").is_some() {
        RUN.set(Some(Run::new(false)));
    }
}

fn window_visible() -> bool {
    MainThreadMarker::new().is_some_and(|mtm| {
        NSApplication::sharedApplication(mtm)
            .windows()
            .iter()
            .any(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible))
    })
}

/// Beat on the main thread during scrolling. A long render interval with steady
/// beats means frames were not requested. Missing beats mean the app stalled.
pub fn watch(cx: &mut App) {
    if RUN.with_borrow(Option::is_none) {
        return;
    }
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(HEARTBEAT).await;
        let visible = window_visible();
        RUN.with_borrow_mut(|state| {
            if let Some(run) = state.as_mut().filter(|run| run.last.is_some()) {
                run.heartbeat(Instant::now(), visible);
            }
        });
    })
    .detach();
}

pub fn loaded() {
    RUN.with_borrow_mut(|state| {
        if let Some(run) = state {
            run.ready = true;
            eprintln!("listing_ready_ms={:.3}", ms(run.start.elapsed()));
        }
    });
}

pub fn row() {
    RUN.with_borrow_mut(|state| {
        if let Some(run) = state {
            if run.ready && !run.first_row {
                run.first_row = true;
                eprintln!("first_row_ms={:.3}", ms(run.start.elapsed()));
            }
        }
    });
}

// Sample the interval between renders, not GPU presentation time.
pub fn frame(window: &mut Window, scroll: &UniformListScrollHandle, count: usize) -> bool {
    RUN.with_borrow_mut(|state| {
        let Some(run) = state else { return false };
        if !run.ready {
            return false;
        }
        assert_eq!(count, 100_000);
        if run.first_row {
            run.rendered(Instant::now());
            if run.intervals.len() == FRAMES {
                let times = &mut run.intervals;
                times.sort_unstable_by(f64::total_cmp);
                eprintln!(
                    "phase={} frames={} median_ms={:.3} p95_ms={:.3} max_ms={:.3} \
                     main_thread_gap_ms={:.3} hidden_gaps={} hidden_ms={:.3}",
                    if run.warm { "warm" } else { "first" },
                    FRAMES,
                    times[FRAMES / 2],
                    times[FRAMES * 95 / 100 - 1],
                    times[FRAMES - 1],
                    run.stall_ms,
                    run.hidden_gaps,
                    run.hidden_ms
                );
                run.ready = false;
                if run.warm {
                    window.on_next_frame(|_, cx| cx.quit());
                    window.request_animation_frame();
                    return false;
                }
                scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                *run = Run::new(true);
                return true;
            }
            scroll.scroll_to_item_strict(4 * (run.intervals.len() + 1), ScrollStrategy::Top);
        }
        window.request_animation_frame();
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_hidden_windows_from_main_thread_stalls() {
        let mut run = Run::new(false);
        let start = run.start;
        let at = |ms| start + Duration::from_millis(ms);
        run.rendered(at(0));
        run.heartbeat(at(5), true);
        run.rendered(at(16));

        // Covered for ten seconds. App Nap may also delay the heartbeat.
        run.heartbeat(at(20), false);
        run.heartbeat(at(9_000), false);
        run.heartbeat(at(10_010), true);
        run.rendered(at(10_016));
        assert_eq!((run.hidden_gaps, run.hidden_ms), (1, 10_000.));
        assert_eq!((run.intervals.as_slice(), run.stall_ms), (&[16.][..], 0.));

        // Blocked for a second in full view.
        run.heartbeat(at(11_010), true);
        run.rendered(at(11_016));
        assert_eq!(
            (run.intervals.as_slice(), run.stall_ms),
            (&[16., 1_000.][..], 1_000.)
        );
        assert_eq!(run.hidden_gaps, 1);
    }
}
