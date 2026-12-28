# Sheet at 100,000 frames

**First measurement pass.** These figures predate the later shared styles, Apple Silicon kernels and new thumbnail fixtures. Both builds used the same white covers. A fresh comparison with separate build directories is in progress. The control and desktop runs overlapped some build activity and are preliminary.

On a single page of 100,000 frames, selecting a frame and preparing the next Rune frame took **2.54 ms** on the optimized build, down from **401.32 ms** on main. Next Frame took **2.78 ms**, down from **636.70 ms**. Both cleared 100× in all four paired runs. The per-round ratios were 124–201× for selection and 174–278× for Next Frame.

The full canvas process, including opening the document and running 32 interaction cycles, went from 51.79 to 1.56 seconds, about **33×**. Opening 1,000 tabs and switching 32 times went from 33.99 to 5.75 seconds, about **5.9×**. Those workloads have different costs. Neither result supports a 100× claim for every operation in Sheet.

We compared [main at 5a932eec](https://github.com/DeepanshuMishraa/sheet/commit/5a932eec37fa256db95a95ee616c78e72318ad8f) with the changes through [3e92aa57](https://github.com/DeepanshuMishraa/sheet/commit/3e92aa57b5b1c99ca81490bc83c447849f27970e). Times include all samples, including the first interaction and the slowest outliers. See the [aggregate results](summary.csv), [per-round timing distributions](timings.csv) and [per-process measurements](processes.csv). Ratios are calculated before rounding.

## Input through the following Rune frame

| Operation | Baseline | Optimized | Speedup | Baseline p95 | Optimized p95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Open the 100,000-frame page | 7.24 s | 1.05 s | 6.87× | — | — |
| Select a frame | 401.32 ms | 2.54 ms | 158× | 491.70 ms | 3.24 ms |
| Next Frame and center the camera | 636.70 ms | 2.78 ms | 229× | 830.60 ms | 3.95 ms |
| Move the camera by eight points | 4.82 ms | 1.90 ms | 2.53× | 6.43 ms | 2.42 ms |
| Open a design while retaining previous tabs | 27.63 ms | 5.30 ms | 5.21× | 67.45 ms | 7.07 ms |
| Switch between distant open tabs | 86.42 ms | 7.38 ms | 11.70× | 108.28 ms | 8.94 ms |
| Refresh the 1,000-design list | 1.64 ms | 1.62 ms | 1.02× | 2.07 ms | 2.04 ms |
| Open the command palette | 3.13 ms | 3.06 ms | 1.02× | 3.58 ms | 3.90 ms |

## Action timers

| Operation | Baseline | Optimized | Speedup | Baseline p95 | Optimized p95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Find layers under the context menu | 1.53 ms | 8.4 µs | 182× | 1.76 ms | 13.1 µs |
| Begin a drag and find snapping targets | 278.96 ms | 24.2 µs | 11,520× | 325.36 ms | 51.7 µs |
| Selection and inspector state | 385.63 ms | 141.4 µs | 2,728× | 460.30 ms | 178.3 µs |
| Next Frame and camera state | 619.03 ms | 146.7 µs | 4,219× | 806.68 ms | 202.2 µs |
| Switch tab state | 1.26 ms | 1.51 ms | 0.84× | 1.64 ms | 2.65 ms |

The action timings stop before the Rune frame. The first two measure hit testing and preparation for dragging. They exclude displaying the menu and the rest of the gesture.

## Project files and agent reads

| Operation | Baseline | Optimized | Speedup | Baseline p95 | Optimized p95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Write 104,000 project files | 3.47 s | 3.40 s | 1.02× | — | — |
| Verify the complete mirror | 1.00 s | 677.53 ms | 1.48× | — | — |
| Change a width and sync it to disk | 36.89 ms | 2.46 ms | 15.01× | 39.51 ms | 3.56 ms |
| First style read over stdio | 1.05 s | 668.84 ms | 1.57× | — | — |
| Warm style read for one frame | 194.16 ms | 214.3 µs | 906× | 217.72 ms | 1.62 ms |
| Warm style read for 20 frames | 197.48 ms | 1.59 ms | 124× | 212.12 ms | 7.87 ms |

## Whole-process resource use

These are medians across the four runs of each version. The peak columns are median high-water marks. Times include process startup and shutdown.

| Workload | Wall, before → after | CPU seconds, before → after | Peak RSS, before → after | Highest RSS after |
| --- | ---: | ---: | ---: | ---: |
| Home list and palette | 0.23 → 0.25 s | 0.23 → 0.23 | 46.3 → 47.0 MiB | 48.6 MiB |
| All 1,000 tabs and 32 switches | 33.99 → 5.75 s | 33.09 → 6.61 | 430.9 → 85.4 MiB | 86.3 MiB |
| 100,000 frames on Page 1 | 51.79 → 1.56 s | 51.07 → 2.19 | 1119.4 → 372.6 MiB | 374.4 MiB |
| Mirror, scan and 32 file edits | 6.83 → 5.38 s | 6.07 → 4.59 | 47.5 → 21.8 MiB | 21.8 MiB |
| 65 MCP style reads | 13.71 → 0.84 s | 14.17 → 1.42 | 361.9 → 336.8 MiB | 337.2 MiB |

## Tradeoffs

- With 1,000 tabs open, median peak RSS fell **80%**, from 430.9 to 85.4 MiB. Restoring a distant tab's state took 1.51 ms instead of 1.26 ms. The full switch through the Rune frame fell from 86.42 to 7.38 ms because the tab strip builds only visible tabs and nearby ones.
- The initial project mirror, Home list refresh and palette opening changed little. Palette p95 rose from 3.58 to 3.90 ms. One optimized single-file sync took 110 ms even though its median was 2.46 ms.
- The file-only mirror, scan and sync workload stayed below 50 MB. The editor held more memory. It still keeps the active document, style tree, layout and visible UI in memory. The 100,000-frame canvas reached 374.4 MiB in its largest run.
- A single warm MCP read is much faster than the first read. The first request still has to load the page and establish which roots can be read independently. For 20 warm results the speedup ranged from 71× to 140× across the four runs.

## Desktop windows on Linux

The table reports median idle CPU and process RSS after settling. The final two columns give the highest measurements in any of the four runs, including startup. CPU is expressed as a percentage of one logical core.

| Window | Idle CPU, before → after | Settled RSS, before → after | Peak RSS, before → after | Highest one-second CPU, before → after |
| --- | ---: | ---: | ---: | ---: |
| Empty Home | 0.0759% → 0.0000% | 120.3 → 120.5 MiB | 120.6 → 120.7 MiB | 14.2% → 12.3% |
| Home with 1,000 designs | 0.0793% → 0.0000% | 181.4 → 182.2 MiB | 213.2 → 213.5 MiB | 51.3% → 53.6% |
| Editor with 100 frames | 0.2155% → 0.0149% | 156.7 → 157.3 MiB | 252.8 → 253.6 MiB | 142.1% → 140.6% |
| Project with 100,000 frame files | 31.9545% → 0.2522% | 209.9 → 185.2 MiB | 241.6 → 215.8 MiB | 123.1% → 124.8% |

The six-second wheel replay averaged 125.9% before and 131.4% after. Its highest one-second sample was 140.7% before and 141.8% after, or 8.9% of the 16-vCPU machine after optimization. Sheet processed the input and persisted a changed camera. The external frame replacement took 1.33 s before and 0.75 s after to appear in the database.

Even the empty optimized window had 93.1 MiB of file-backed resident pages and 24.6 MiB of anonymous memory. The RSS totals include both, plus shared memory. The 3 MB idle and 50 MB peak targets were not met for the complete application.

## Checks and detailed measurements

All six stills and 96 replayed pan and zoom frames matched byte for byte. The [visual hashes](visuals.csv) include 73 distinct images across the replay. The full Linux workspace run passed 1,904 tests with five software-renderer SVG differences also present on main. All ten [diagnostic images](svg-checks.csv) matched the originals. The repository’s Linux CI selection passed 1,903 tests with six filters.

The measurements are from Linux. Apple Silicon code passed target checks for the app, platform bindings, renderer, shaders, database and server. ARM emulation matched the scalar pixel results across all 65,536 channel and alpha pairs, including glow and unaligned buffers. No Mac hardware timings are available.

See [window runs](windows.csv), [navigation and Play](control-summary.csv), [navigation rounds](controls.csv), [native timings](native-summary.csv), [native rounds](native-rounds.csv) and [frame and request tails](native-tails.csv).

## How to read the measurements

We used one 16-vCPU AMD EPYC Linux VM with 31.8 GiB of RAM, Debian 13.7, Rust 1.99.1, Python 3.13.5 and Mesa 25.0.7 Lavapipe. The VM has no hardware GPU. Four paired rounds alternated which build ran first. Each side ran the same release workloads against a new copy of the same SQLite fixture. The generator ran in its own process. The two versions ran sequentially in each pair.

- The library has 1,000 designs of 100 editable Sheet frames each. The separate single-page stress case has 100,000 frames in one document. The scale fixtures use 400 × 320 CSS pixel frames in a grid, with a saved camera at 100%. These frames have no child layers or bitmap assets. The other workloads exercise text, cards, transitions and richer designs.
- Editor timers start before the action. The “through frame” column includes the following headless Rune frame with normal Sheet polling, in a 1,440 × 900 viewport at a virtual 60 Hz. It excludes GPU presentation. The library uses List view. The window measurements below include the cold thumbnail grid.
- The tab case opens every design without closing any, then jumps between distant tabs. The canvas case selects different frames across the full page and checks the frame under the camera after Next Frame. Drag setup measures the press and determination of snapping targets. The project case writes the complete mirror, scans it and applies revision-checked width changes, checking the resulting JSON files. The first mirror includes 100,000 frame files plus 4,000 metadata files.
- MCP timings are stdio request-to-reply intervals for `getComputedStyles` with declaration sources. The first read includes loading the document and building geometry. The following calls alternate one and 20 different frames. Every call checks the revision, IDs, positions, dimensions and source of the width.
- Each round includes 32 measured samples per repeating scale action, 1,000 tab opens and one of each cold operation. The tables give the median of run medians. P95 uses nearest rank within a run. The CSVs include the individual runs and their worst samples.
- Process CPU seconds include all threads and the small Linux timing wrapper. The [Linux resource counters](https://man7.org/linux/man-pages/man2/getrusage.2.html) report peak resident memory, including file-backed pages. GNU time launches the measured child so the Python driver’s earlier allocations cannot set the child’s apparent high-water mark. Process timings include initialization and shutdown. Memory and CPU of Python, Xvfb and external drivers are excluded.
- Window runs use a fresh 1,440 × 900 Xvfb display, an actual 1,120 × 660 release window, automatic update checks off and a temporary home. The app renders 12 thumbnails for the populated grid. The editor opens through a tile click. The desktop script uses the [process CPU clock](https://man7.org/linux/man-pages/man3/clock_getcpuclockid.3.html) and [Linux memory counters](https://man7.org/linux/man-pages/man5/proc_pid_status.5.html). The latter are kernel estimates. There is a five-second settling period before idle sampling. Window high-water marks include startup.
- A quiet project runs for 75 seconds to include the 60-second reconciliation walk. Other idle samples last 30 seconds. Wheel input then runs for six seconds in the editor. The script checks the saved camera after returning Home and checks that replacing a frame on disk updates the project. CPU percentages use one logical core as 100%. A six-second replay cannot establish a universal CPU ceiling.

## What changed

Sheet narrows pointer and snapping queries using conservative bounds in document order. The inspector and MCP tools reuse the current tree or geometry to check when a frame can be styled independently. Sibling selectors, dynamic states and ambiguous layouts keep their full context. The first canvas pass uses the window bounds until the real viewport arrives. Changing selection no longer rebuilds the key for every layer.

Older desktop tabs release their layouts, keeping their own camera, selection, editing state and undo history. Sheet retains the previous tab and up to two more within the existing estimated layout budget. Active interactions, in-progress saves and unsaved canvas text stay resident. The background pool compresses the prior document only when it round-trips exactly. That prior state lets an agent's later edit rebase undo and run the existing animation when the tab returns. Linux and Windows build only the visible stretch of a long tab strip plus overscan. The paired editor also uses this strip.

Project sync compares revisions and names through [SQLite covering indexes](https://www.sqlite.org/queryplanner.html#covidx) and decodes one relevant file manifest at a time. On supported local Linux disks, [inotify](https://man7.org/linux/man-pages/man7/inotify.7.html) lets an idle project skip repeated directory walks. Periodic reconciliation covers changes without a notification. Unknown and network filesystems and failed watches retain polling. The desktop also observes the SQLite write-ahead log, checks for a writer still in progress and retains the focus heartbeat for older readers.

## Reproduction

See [the scale commands](../../../../docs/performance.md#100000-frames-across-a-library-and-on-one-canvas). The benchmark driver uses the original production sources and lockfile on the baseline, adding only the ignored scale tests. Keep the same GPU driver and display configuration for both builds.
