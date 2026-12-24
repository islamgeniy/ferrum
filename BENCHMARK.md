# Ferrum • 100,000 entries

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

**Open performance question.** The two longest intervals were over 10 seconds. These wall-clock gaps between application renders include periods when macOS may pause frame delivery. The measurement cannot distinguish application stalls from scheduling or window visibility changes. Recheck in a continuously visible window with a trace before drawing conclusions about worst-case scrolling.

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

Run `python3 scripts/benchmark.py` from the repository on macOS with Rust and Command Line Tools installed. Keep the window visible and leave it untouched until it closes. The script builds the release binary, creates 100,000 empty files in a fresh temporary folder in seeded random order, measures the GUI with `/usr/bin/time -l`, and removes the fixture.

The first pass starts at entry to main in a new process. The second starts when the same window requests a refresh. File creation can warm filesystem caches. Neither pass flushes the operating system cache. For the v0.1 baseline only one pair of passes was measured, so the slower warm scan alone does not establish a regression.

First row measures when GPUI first requests a nonempty row range for layout. Physical display latency is outside this measurement. Each pass scrolls four rows per frame for 180 intervals measured between application renders. GPU presentation times are not measured.
