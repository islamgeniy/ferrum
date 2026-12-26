# Ferrum • 100,000 entries

## Against what macOS uses

On December 26, 2026, `python3 scripts/compare.py` timed Ferrum's code against the tools of macOS on the same new files. The ways took turns, and every way had to find the same number of items.

macOS 27.2.1, Apple M3, 8 GB, load 2.6, 7 runs each in turn.

**This is not a race against the Finder window.** FileManager is Apple's own way to read a folder for any app, sorted here with the comparison that Finder uses for names. What Finder does around it, such as icons and its window, was not measured. The files were in the cache of the system.

**Spotlight is missing.** Its index was read-only on this Mac, and it knew none of the new files. A comparison would say more about that than about Spotlight. Run the script again on a Mac where `mdutil -s /` says that indexing is enabled.

### Read and sort the names of 50,000 files in one folder

| | Median | Fastest | Slowest | Items |
| --- | ---: | ---: | ---: | ---: |
| Ferrum | 35.4 ms | 34.7 ms | 64.5 ms | 50,000 |
| FileManager | 326.5 ms | 325.1 ms | 355.1 ms | 50,000 |

### The same with sizes and dates, sorted by size

| | Median | Fastest | Slowest | Items |
| --- | ---: | ---: | ---: | ---: |
| Ferrum | 64.5 ms | 57.5 ms | 68.8 ms | 50,000 |
| FileManager | 1,443.9 ms | 1,408.0 ms | 1,560.8 ms | 50,000 |

### Get to know 50,000 new files in 1,200 folders

Spotlight does not index new files on this Mac now (`Index is read-only.`), so it is left out.

Ferrum reads all of it when a search starts: 90 ms (89 to 95).

### Find a name (`report 1`)

| | Median | Fastest | Slowest | Items |
| --- | ---: | ---: | ---: | ---: |
| Ferrum, first search | 91.5 ms | 91.2 ms | 97.2 ms | 1,407 |
| Ferrum, next search | 1.9 ms | 1.9 ms | 1.9 ms | 1,407 |
| find | 94.3 ms | 92.6 ms | 97.2 ms | 1,407 |

### Find every PDF (`.pdf`)

| | Median | Fastest | Slowest | Items |
| --- | ---: | ---: | ---: | ---: |
| Ferrum, first search | 92.7 ms | 92.4 ms | 98.4 ms | 5,091 |
| Ferrum, next search | 3.1 ms | 3.0 ms | 3.1 ms | 5,091 |
| find | 95.7 ms | 94.6 ms | 97.6 ms | 5,091 |

### Notice a new file while a search is open

| | Median | Fastest | Slowest |
| --- | ---: | ---: | ---: |
| Ferrum | 1,535 ms | 1,521 ms | 1,547 ms |

### Search the whole Mac

`ferrum-compare mac report .pdf` read the 431,000 names that a search on this Mac covers in 2.0 s, the median of 5 runs. A search in them then took 12 ms for `report` and 21 ms for `.pdf`. A file made a moment before was found. Spotlight, whose index was read-only, did not know it.

## Sidebar, saved state and two-step copy

On December 25, 2026, two runs of this version and two of the version before ([0695f36](https://github.com/islamgeniy/ferrum/commit/0695f36)) took turns on the same Mac with the same 100,000-file folder. The release builds ran in a window that floated above others and could not take the keyboard or mouse. The one-minute load average was 7.0 at the start. All timings are in milliseconds, for the launch of each run.

| Measurement | Before 1 | Before 2 | Now 1 | Now 2 |
| --- | ---: | ---: | ---: | ---: |
| First row construction | 234.349 | 232.953 | 522.801 | 234.210 |
| Names read and sorted | 69.170 | 71.275 | 71.284 | 65.021 |
| Median scrolling interval | 16.663 | 16.662 | 16.674 | 16.668 |
| 95th percentile interval | 17.449 | 17.724 | 17.678 | 17.395 |
| Longest interval | 17.919 | 18.217 | 18.977 | 18.291 |

After a refresh, the first row took 99 to 101 ms in all four runs. The slow first row belongs to the very first run of the series. It did not come back in the second run of the same build.

## Columns and Finder order

On December 25, 2026, one run on the same Mac measured the list with sizes, dates and names in Finder order. The release build ran in a window that floated above others and could not take the keyboard or mouse. It used the same 100,000-file folder and scrolling as the runs below. All timings are in milliseconds.

| Measurement | Launch | Refresh |
| --- | ---: | ---: |
| Names read and sorted | 70.855 | 112.984 |
| Sort alone | 22.264 | 26.547 |
| Median scrolling interval | 16.668 | 16.657 |
| 95th percentile interval | 17.612 | 17.599 |
| Longest interval | 17.770 | 25.842 |

In the recorded runs below, reading and sorting took 52 to 72 ms with names in byte order and no sizes or dates. The first row appeared 771 ms after launch here, and after 218 to 529 ms in those runs. That includes opening the window. The cause of the difference was not measured. The refresh had one interval in which macOS reported the window as covered.

A folder with more than 2,048 items shows names before it reads sizes and dates. Measured without a window, with the files out of the cache and 5 runs each, the median was 66 ms until the names and 366 ms until the sizes and dates. The version before took 45 ms for names alone. Opening the folder sorted by date took 302 ms, because every date is needed first. Adding the sizes and dates to the listing took 0.5 ms on the main thread.

## v0.6 scrolling recheck

On December 25, 2026, two more local runs on the same Mac and toolchain also recorded window visibility and a 10 ms heartbeat on the main thread. The code was [9d6a43c](https://github.com/islamgeniy/ferrum/commit/9d6a43c) with that instrumentation added. The one-minute load average was 7.3 before the first run and 6.4 before the second, on 8 cores. All timings are in milliseconds.

| Measurement | Launch 1 | Refresh 1 | Launch 2 | Refresh 2 |
| --- | ---: | ---: | ---: | ---: |
| First row construction | 232.894 | 82.456 | 254.142 | 83.069 |
| Median scrolling interval | 16.665 | 16.666 | 16.668 | 16.663 |
| 95th percentile interval | 17.785 | 17.487 | 17.689 | 17.380 |
| Longest interval | 35.082 | 17.987 | 26.733 | 17.698 |
| Longest main thread gap | 36.257 | 16.886 | 20.225 | 17.607 |
| Intervals with a hidden window | 0 | 0 | 0 | 0 |

Maximum resident memory was 114.5 MiB and 114.8 MiB. Peak memory footprint was 113.0 MiB and 113.3 MiB.

**The 10 second intervals.** They did not recur in any run with the window visible. GPUI stops requesting frames while macOS reports the window as fully covered, and the first affected run used 2.3 seconds of CPU time in 17.3 seconds. A covered window is therefore the likely cause. The earlier runs did not record visibility, so this cannot be confirmed for them. Hiding the window on purpose for 3 seconds produced the same kind of gap, which the benchmark now reports separately.

**Under load.** Runs right after a build, with the load average near 17, had intervals of up to 123 ms with matching main thread gaps. Expect dropped frames on a busy Mac.

## v0.6 distribution check

On December 25, 2026, two local runs of [9a991c7](https://github.com/islamgeniy/ferrum/commit/9a991c7) used Mac15,12, Apple M3, 8 GiB RAM, macOS 27.2.1 (26B131), Rust 1.100.1 and GPUI 0.2.2. Each process opened a fresh 100,000-file folder, scrolled, refreshed and scrolled again. The window measured 860 × 570 points. All timings below are in milliseconds.

| Measurement | Launch 1 | Refresh 1 | Launch 2 | Refresh 2 |
| --- | ---: | ---: | ---: | ---: |
| First row construction | 529.008 | 83.332 | 218.035 | 66.618 |
| Sorted listing received | 507.037 | 73.546 | 208.026 | 63.969 |
| Directory scan including sort | 54.833 | 72.154 | 66.038 | 62.419 |
| Sort alone | 7.640 | 6.488 | 7.540 | 6.408 |
| Median scrolling interval | 16.663 | 16.665 | 16.667 | 16.664 |
| 95th percentile interval | 17.669 | 17.663 | 17.636 | 17.665 |
| Longest interval | 10,316.753 | 17.775 | 17.674 | 19,889.706 |

Maximum resident memory across each pair was 124.25 MiB and 115.25 MiB respectively. Peak memory footprint was 114.8 MiB and 113.7 MiB.

The two longest intervals, over 10 seconds, are explained below.

## v0.1 baseline

On 2026-12-22 the release build ran on Mac15,12 with an Apple M3, 8 GiB RAM, macOS 27.2.1 (26B131), Rust 1.100.1 and GPUI 0.2.2. The window measured 860 × 570 points.

| Measurement | Cold launch | Warm refresh |
| --- | ---: | ---: |
| First row construction | 442.253 ms | 84.294 ms |
| Sorted listing received | 430.658 ms | 72.081 ms |
| Directory scan including sort | 51.875 ms | 70.982 ms |
| Sort alone | 6.664 ms | 5.950 ms |
| Median scrolling interval | 16.663 ms | 16.667 ms |
| 95th percentile interval | 17.657 ms | 17.646 ms |
| Longest interval | 41.644 ms | 26.807 ms |

Across both passes the process peaked at 104,579,072 bytes of resident memory (99.7 MiB). macOS reported a peak memory footprint of 115,311,576 bytes (110.0 MiB).

## Reproduce

Run `python3 scripts/benchmark.py` from the repository on macOS with Rust and Command Line Tools installed. Let other work finish first. Keep the window uncovered and leave it untouched until it closes. The script gives up after 60 seconds without a result. The script builds the release binary, creates 100,000 empty files in a fresh temporary folder in seeded random order, measures the GUI with `/usr/bin/time -l`, and removes the fixture.

The first pass starts at entry to main in a new process. The second starts when the same window requests a refresh. File creation can warm filesystem caches. Neither pass flushes the operating system cache. For the v0.1 baseline only one pair of passes was measured, so the slower warm scan alone does not establish a regression.

First row measures when GPUI first requests a nonempty row range for layout. Physical display latency is outside this measurement. Each pass scrolls four rows per frame for 180 intervals measured between application renders. GPU presentation times are not measured.

Each `phase` line ends with three diagnostics. `main_thread_gap_ms` is the longest wait between heartbeats while the window was visible. A value close to `max_ms` means the main thread was held up, by Ferrum or by other processes. `hidden_gaps` and `hidden_ms` count the intervals in which the window was covered. Those are left out of the frame times.
