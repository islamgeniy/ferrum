//! Opt-in release benchmark. Run via scripts/benchmark.py.
use gpui::{ScrollStrategy, UniformListScrollHandle, Window};
use std::{cell::RefCell, time::Instant};

const FRAMES: usize = 180;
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
}

pub fn start() {
    if std::env::var_os("FERRUM_BENCH").is_some() {
        RUN.set(Some(Run {
            start: Instant::now(),
            warm: false,
            ready: false,
            first_row: false,
            last: None,
            intervals: Vec::with_capacity(FRAMES),
        }));
    }
}

pub fn loaded() {
    RUN.with_borrow_mut(|state| {
        if let Some(run) = state {
            run.ready = true;
            eprintln!(
                "listing_ready_ms={:.3}",
                run.start.elapsed().as_secs_f64() * 1000.
            );
        }
    });
}

pub fn row() {
    RUN.with_borrow_mut(|state| {
        if let Some(run) = state {
            if run.ready && !run.first_row {
                run.first_row = true;
                eprintln!(
                    "first_row_ms={:.3}",
                    run.start.elapsed().as_secs_f64() * 1000.
                );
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
            let now = Instant::now();
            if let Some(previous) = run.last.replace(now) {
                run.intervals
                    .push(now.duration_since(previous).as_secs_f64() * 1000.);
            }
            if run.intervals.len() == FRAMES {
                let times = &mut run.intervals;
                times.sort_unstable_by(f64::total_cmp);
                eprintln!(
                    "phase={} frames={} median_ms={:.3} p95_ms={:.3} max_ms={:.3}",
                    if run.warm { "warm" } else { "first" },
                    FRAMES,
                    times[FRAMES / 2],
                    times[FRAMES * 95 / 100 - 1],
                    times[FRAMES - 1]
                );
                run.ready = false;
                if run.warm {
                    window.on_next_frame(|_, cx| cx.quit());
                    window.request_animation_frame();
                    return false;
                }
                times.clear();
                run.warm = true;
                run.first_row = false;
                run.last = None;
                scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                run.start = Instant::now();
                return true;
            }
            scroll.scroll_to_item_strict(4 * (run.intervals.len() + 1), ScrollStrategy::Top);
        }
        window.request_animation_frame();
        false
    })
}
