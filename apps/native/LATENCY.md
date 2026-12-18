# Native latency and resource use

The [12 December 2026 comparison](benchmarks/2026-12-12/README.md) covers 20 workloads,
including concurrent MCP edits, input replay, Play, memory after disconnect and the
tradeoffs measured against the previous performance pass.

These fixtures run against temporary catalogs. They use the local Rust toolchain,
Python 3.9 or newer, SQLite, and a GPU for rendering. They use no personal designs.
Run the commands below from `apps/native` on macOS or Linux with a clean checkout.

## Reproduce the comparison

The checkout must contain the baseline commit `08d9b59`. In a shallow clone, run
`git fetch --unshallow origin main` before building. The builder checks for the
commit before exporting the fixture.

```sh
out=$(mktemp -d)
python3 scripts/build-bench.py "$out" --motion
python3 scripts/bench-native.py "$out/base" "$out/head" "$out/results" --motion
```

The builder exports [08d9b59](https://github.com/DeepanshuMishraa/sheet/commit/08d9b59063939791aad3e2c1ed5ebd4477bf2fab)
from Git into a temporary directory. That revision already includes the previous
performance pass and the browser capture change. Only the ignored editor tests
and their `tempfile` dev dependency are added to the baseline. Both builds
use their own Cargo lockfile, `--release` and the same test code. The driver's
`--motion` option needs a separate build with Rune's `tooling` feature. Omit the
flag on **both** commands for a quicker run without gesture replay or the
cold image catalog.

The driver alternates which version runs first across cases and rounds. By default
it saves three rounds. To narrow the run, pass `--only editor burst writers`
and use a fresh output directory. Pass `--summarize` with the original case
selection to regenerate the CSVs without rerunning the workloads.

For a longer check, use a separate directory. This optional case takes about
four minutes per pair. The separate `idle` case lets the server settle after all
agents disconnect. Both cases need `ps` on the host. Omit `open_tile` if you built without `--motion`.

```sh
python3 scripts/bench-native.py "$out/base" "$out/head" "$out/sustained" --only sustained
python3 scripts/bench-native.py "$out/base" "$out/head" "$out/double" --only double_rate
python3 scripts/bench-native.py "$out/base" "$out/head" "$out/extra" --only open_tile serial idle
```

- `results/<round>/<version>/` holds the per-case logs and timings.
- `rounds.csv` reports each run separately. Millisecond columns use nearest-rank
  percentiles. CPU, peak RSS and late frames have one value per run.
- `summary.csv` reports the median of each column's three run values and the
  worst maximum across all runs. Percentiles describe the sampled workloads.
  Use the individual rounds to check their variability.
- `tails.csv` pools individual frame and mixed-call samples from all rounds for
  each build. It gives p99, p99.9 (at least 1,000 samples), worst case and
  counts over 1/60, 2/60 and 3/60 of a second. These thresholds correspond
  to roughly 16.67, 33.33 and 50 ms. Only frame completion is a frame deadline.

For a process-level comparison, run the following additional command. The default
is 72 fresh launches per build at each of 1, 8 and 24 frames. This alternates the
builds and rotates the order of the document sizes. The clock covers launching
the test binary, setting up the catalog, eight warmup and two measured cycles of
`editor_latency`, and shutdown. Each cycle performs eight actions. The process
timer includes all ten cycles. `wait4` reports CPU time and peak RSS per child.

```sh
python3 scripts/bench-process.py "$out/base" "$out/head" "$out/process.csv"
```

### Editor and rendering

The main catalog is a 24-frame grid of 2,904 nodes, including 576 cards. Each
frame is 960 × 800 CSS pixels. The editor uses a 1,440 × 900 window. Where a
case has both an `action` row and a bare action name, the first times the state
update alone and the second includes the following headless Rune frame.
The two timers start together. These intervals exclude display presentation.

| Case | Measured work |
| --- | --- |
| `editor_latency` | Select a frame, preview resizing, commit a resize, reload a text edit from another SQLite connection, open Assets and Layers, and switch to a small document and back. The agent's write precedes the reload timer. |
| `editing` | Change pan and zoom, hit-test and select, enter text editing, replace the text buffer, commit, undo, redo. The buffer replacement excludes keyboard and IME latency. |
| `library` | Refresh 100 designs of 968 nodes each, then open the command palette. The catalog is seeded after application startup. This measures warm navigation, excluding import and cold thumbnail creation. |
| `shader_frames` | Submit a 640 × 360 mesh gradient and, separately, the entire gallery at 104 × 78 points and 2×. Timings include synchronous readback and alpha conversion. Frame hashes are compared between builds outside the timed interval. |
| `switches` | Run PR #6's `bench_switches` in ten fresh processes on a synthetic 1,005-page design. The first six pages each contain three catalog frames and a different component instance. The remaining 999 pages are empty. Time both passes through the first six pages and the last page, plus six component clicks. This fixture has no imported assets. The older test records times to 0.1 ms. |
| `open_tile` | Use the same 1,005-page fixture, this time from an already rendered Home screen. Create its thumbnail in one unmeasured process. In each of 20 fresh tooling processes, render eight Home frames and click the design by its Rune key. Time the frame that handles the click through offscreen submission at 2× and verify that the editor camera first appears in this frame. |
| `thumbnails` | Launch ten fresh tooling processes, each with a copy of a catalog containing twelve different 2,048 × 1,536 embedded PNGs and no saved tiles. Time startup through writing a settled Home screenshot. Check that the twelve thumbnail hashes match across runs and builds. This includes PNG encoding and waiting for all tiles. A live window shows the grid before those tiles are ready. |
| `motion` | Replay wheel and magnify events through the tooling executable at 2×. Discard 48 warmup frames and take 120 frames each of pan and zoom. The trace must show camera movement for both gestures. The reported Rune CPU timings include offscreen render preparation and submission. The clock advances at a virtual 60 Hz. |

The first four cases run eight warmups and 100 measured iterations. For a quick
standalone check, use `cargo test --locked --release -p sheet benchmarks::editing -- --ignored --exact --nocapture`.

### Native Play hover

```sh
cargo test --locked -p sheet benchmarks::play_hover -- --ignored --exact --nocapture
```

This standalone test opens Play on a 96-card inventory screen, then moves the
pointer between 40 visible cards. After eight warmups it records 100 moves per
case (`SHEET_BENCH_SAMPLES` overrides the count). `first_frame_us` times pointer
dispatch through the next Rune CPU frame, including Sheet's normal poll. For a
120 ms linear CSS transition, `through_transition_us` includes eight more frames
on a virtual 60 Hz clock. The test checks the hit and the resulting colors. These
are CPU work measurements, not wall-clock transition duration or display latency.

The shader player has a separate visibility check. The following test needs a GPU.
It runs a 640 × 360 animated mesh gradient. The test supplies the visibility
signal normally read from Rune, and counts pixel updates during three two-second
windows (visible, hidden, restored). Timing the first restored pixel includes
device initialization. This exercises the player without controlling the OS window.

```sh
cargo test --release --locked -p sheet-shaders tests::bench_player_visibility -- --exact --ignored --nocapture
```

### Loopback and concurrency

The load driver starts a fresh server on an ephemeral port. It checks response
contents and revisions, and rejects unexpected errors. The HTTP workloads warm
up for eight cycles. The reported process CPU is user plus system time in seconds.
Peak RSS is the process high-water mark in MiB. Both include setup and warmups,
exclude the Python load generator, and do not account for all GPU allocations.
For motion, switches, opening a tile and thumbnails, CPU covers the seed server and all test or tooling processes.
RSS is the largest individual peak.

| Case | Measured work per round |
| --- | --- |
| `play` | Four linked screens with 1,232 layers. After eight warmups, time 100 loopback Play shell and HTML loads, compare-and-swap writes, delivery of the matching revision via SSE, and receipt of HTML containing the change. Event and updated HTML times start at the write. |
| `server` | Eight MCP sessions, 200 cycles of eight calls each at 160 scheduled requests/s. One text edit, a scoped outline, two 20-node style reads, a scoped document, the design list, a deep outline and the page list. |
| `serial` | Repeat the same eight sessions and 1,600 calls as `server`, issuing the next request only after checking the previous response. This isolates each tool from overlapping work and the arrival schedule. |
| `editor` | Same traffic with an open editor in the server process. Each tick polls for edits, pans, zooms, changes selection every 30 ticks and advances a Rune frame. The observed revision must never go backwards and must catch up after the last edit. |
| `burst` | Same editor and request rate with eight clients scheduled together every 50 ms. |
| `double_rate` | Keep the same eight sessions, 2,904 nodes and 600 scheduled editor frames as `editor`. Double the rate to 320 calls per second for 10 seconds, including 40 ordered edits per second. The eight warmup cycles occupy 12 earlier ticks. |
| `sustained` | Two minutes of staggered editor traffic, 19,200 calls and 7,200 scheduled frames. An external sampler records the editor process's resident memory about once per second. The four RSS values per run are medians of 15-second windows, measured from load driver launch. |
| `writers` | 100 synchronized batches of eight writers editing separate text nodes from the same revision. Each writer retries its own transaction on a stale revision. Verify all eight commits, idempotent replay, and final text after every batch. |
| `editor_writers` | Eight writers race on the open editor's design every 250 ms. Measure 40 batches, 320 committed edits and 600 editor frames after eight warmups. Use the same correctness checks as `writers`. Completion times start at the scheduled batch time so retries and backlog count. |
| `sessions` | 100 waves of 16 new clients over four designs of 968 nodes. Each client initializes, edits or reads once, then disconnects. Timings include all three requests. Readers verify they received the right design at the reported revision. |
| `idle` | Repeat `sessions` and stop sending traffic. Sample standalone server RSS and cumulative CPU every second for 20 seconds after the last disconnect. Compare the medians at 1–5 and 16–20 seconds. The CPU delta excludes the sampler. `ps` time is quantized to 0.01 seconds on this Mac and can be coarser on Linux. |
| `screenshots` | Eight frames, 968 nodes. Each of 72 cycles requests eight PNGs of a freshly edited frame, eight repeats and eight distinct frames. Check dimensions, revision, target and image hashes. |

Client latency starts at the scheduled send time, including client delay. The
driver also records that delay separately. The single writer issues its edits
in order, so any backlog counts towards latency. Readers can overlap. For standalone synchronized
writes and captures, timing starts at barrier release and includes retries. `frame work` measures the
editor update and headless frame. `frame completion` adds scheduling delay.
A late frame finishes more than 16.67 ms after its scheduled tick. This is a
CPU deadline count over 600 frames, or 7,200 for `sustained`. Actual display delivery is outside this test.
Play's in-process edits signal the event stream after commit. A 100 ms timed
check still covers writes made by standalone processes.

```sh
cargo test --workspace --locked
cargo test --release --locked -p sheet-server play_and_mcp_latency -- --ignored --nocapture
python3 scripts/mcp-load.py "$out/head/sheet-mcp" --writers --cycles 100 > "$out/writes.csv"
```
