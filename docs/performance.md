# Native Latency & Resource Benchmarks

The [12 December 2026 comparison](../apps/native/benchmarks/2026-12-12/README.md) covers 20 workloads, including concurrent MCP edits, input replay, Play, memory after disconnect, and the tradeoffs measured against the previous performance pass.

These fixtures run against temporary catalogs using the local Rust toolchain, Python 3.9+, SQLite, and a GPU for rendering. They never touch personal designs. Run all commands below from `apps/native` on macOS or Linux with a clean checkout.

## Reproduce the comparison

The checkout must contain the baseline commit `08d9b59`. In a shallow clone, run `git fetch --unshallow origin main` before building. The builder verifies the commit before exporting the fixture.

```sh
out=$(mktemp -d)
python3 scripts/build-bench.py "$out" --motion
python3 scripts/bench-native.py "$out/base" "$out/head" "$out/results" --motion
```

The builder exports [08d9b59](https://github.com/DeepanshuMishraa/sheet/commit/08d9b59063939791aad3e2c1ed5ebd4477bf2fab) from Git into a temporary directory. That revision already includes the previous performance pass and the browser capture change. Only the ignored editor tests and their `tempfile` dev dependency are added to the baseline. Both builds use their own Cargo lockfile, `--release`, and the same test code. The driver's `--motion` option requires a separate build with Rune's `tooling` feature; omit the flag on **both** commands for a quicker run without gesture replay or the cold image catalog.

The driver alternates which version runs first across cases and rounds. By default it saves three rounds. Pass `--only editor burst writers` with a fresh output directory to narrow a run, or pass `--summarize` with the original case selection to regenerate the CSVs without rerunning workloads.

For longer and auxiliary checks, use separate directories (the `sustained` case takes ~4 minutes per pair; `idle` lets the server settle after all agents disconnect; both require `ps` on the host; omit `open_tile` if you built without `--motion`):

```sh
python3 scripts/bench-native.py "$out/base" "$out/head" "$out/sustained" --only sustained
python3 scripts/bench-native.py "$out/base" "$out/head" "$out/double" --only double_rate
python3 scripts/bench-native.py "$out/base" "$out/head" "$out/extra" --only open_tile serial idle
```

Output artifacts:

- `results/<round>/<version>/` — per-case logs and timings.
- `rounds.csv` — each run separately (millisecond columns use nearest-rank percentiles; CPU, peak RSS, and late frames have one value per run).
- `summary.csv` — median across the three runs per column and the worst maximum across all runs.
- `tails.csv` — pooled individual frame and mixed-call samples across all rounds (p99, p99.9 for ≥ 1,000 samples, worst case, and counts over 1/60, 2/60, and 3/60 s, i.e., ~16.67, 33.33, and 50 ms). Only frame completion is a frame deadline.

For a process-level comparison (72 fresh launches per build at 1, 8, and 24 frames, covering startup, catalog setup, eight warmup and two measured `editor_latency` cycles, and shutdown via `wait4`):

```sh
python3 scripts/bench-process.py "$out/base" "$out/head" "$out/process.csv"
```

## Editor and rendering workloads

The main catalog is a 24-frame grid of 2,904 nodes (including 576 cards; each frame 960 × 800 CSS px) in a 1,440 × 900 editor window. Where a case has both an `action` row and a bare action name, the first times the state update alone and the second includes the following headless Rune frame (both timers start together and exclude display presentation).

| Case | Measured work |
| --- | --- |
| `editor_latency` | Select a frame, preview resizing, commit a resize, reload a text edit from another SQLite connection, open Assets and Layers, and switch to a small document and back. |
| `editing` | Change pan and zoom, hit-test and select, enter text editing, replace the text buffer, commit, undo, redo (excludes keyboard/IME latency). |
| `library` | Refresh 100 designs of 968 nodes each, then open the command palette (warm navigation, excluding import and cold thumbnail creation). |
| `shader_frames` | Submit a 640 × 360 mesh gradient and, separately, the entire gallery at 104 × 78 pt and 2× (includes synchronous readback and alpha conversion; hashes verified outside the timer). |
| `switches` | Run PR #6's `bench_switches` in ten fresh processes on a synthetic 1,005-page design (6 populated pages + 999 empty pages, plus 6 component clicks; times to 0.1 ms). |
| `open_tile` | From an already rendered Home screen on the 1,005-page fixture, render 8 Home frames and click the design tile by Rune key across 20 fresh tooling processes; time through offscreen 2× submission. |
| `thumbnails` | Launch ten fresh tooling processes with twelve 2,048 × 1,536 embedded PNGs and no saved tiles; time startup through a settled Home screenshot and verify matching thumbnail hashes. |
| `motion` | Replay wheel and magnify events through the tooling executable at 2× (48 warmup frames discarded, 120 pan + 120 zoom frames at virtual 60 Hz; includes offscreen prep and submission). |

The first four cases run eight warmups and 100 measured iterations. For a quick standalone check:

```sh
cargo test --locked --release -p sheet benchmarks::editing -- --ignored --exact --nocapture
```

## Native Play benchmarks

On Apple M4, a native Play script with three linked frames, hover states, a form, and animation sampled 840 frames on a 120 Hz virtual clock at 1440 × 900 pt and 2× scale: during active Play, CPU p95 was **4.14 ms** and p99 was **6.11 ms** (74.1 frames per wall-clock second with GPU completion waits, exercising form typing and value restoration across navigation).

### Native Play hover

```sh
cargo test --locked -p sheet benchmarks::play_hover -- --ignored --exact --nocapture
```

Opens Play on a 96-card inventory screen and moves the pointer between 40 visible cards (8 warmups, 100 recorded moves per case; override with `SHEET_BENCH_SAMPLES`). `first_frame_us` times pointer dispatch through the next Rune CPU frame (including Sheet's normal poll); `through_transition_us` adds eight frames on a virtual 60 Hz clock for a 120 ms linear CSS transition and verifies hits and resulting colors. These measure CPU work, not display presentation latency.

### Shader player visibility (GPU)

```sh
cargo test --release --locked -p sheet-shaders tests::bench_player_visibility -- --exact --ignored --nocapture
```

Runs a 640 × 360 animated mesh gradient across three two-second windows (visible, hidden, restored) and counts pixel updates.

## Loopback and concurrency workloads

The load driver starts a fresh server on an ephemeral port, checks response contents and revisions, warms up for eight cycles, and reports process CPU (user + system seconds) and peak RSS (MiB, excluding the Python load generator and some GPU allocations).

| Case | Measured work per round |
| --- | --- |
| `play` | Four linked screens (1,232 layers): 100 loopback Play shell/HTML loads, compare-and-swap writes, SSE revision delivery, and updated HTML reads. |
| `server` | Eight MCP sessions, 200 cycles × 8 calls at 160 req/s (text edit, scoped outline, two 20-node style reads, scoped doc, design list, deep outline, page list). |
| `serial` | Same 8 sessions and 1,600 calls as `server`, issued strictly one at a time. |
| `editor` | Same traffic as `server` with an open editor in the server process polling edits, panning, zooming, changing selection every 30 ticks, and advancing Rune frames. |
| `burst` | Same editor and rate with all 8 clients scheduled simultaneously every 50 ms. |
| `double_rate` | Same 8 sessions, 2,904 nodes, and 600 editor frames at 320 req/s for 10 s (40 ordered edits/s). |
| `sustained` | Two minutes of staggered editor traffic (19,200 calls, 7,200 frames) with ~1 Hz external RSS sampling (reported in four 15 s medians). |
| `writers` | 100 synchronized batches of 8 writers editing separate text nodes from the same revision with stale-revision retry and idempotent replay verification. |
| `editor_writers` | Eight writers race on the open editor's design every 250 ms (40 batches, 320 edits, 600 frames). |
| `sessions` | 100 waves of 16 fresh clients across four 968-node designs (initialize, read/edit, disconnect). |
| `idle` | Repeat `sessions`, stop traffic, and sample standalone server RSS and cumulative CPU every second for 20 s (comparing medians at 1–5 s vs. 16–20 s). |
| `screenshots` | Eight frames (968 nodes), 72 cycles × 8 PNG captures (repeats and distinct frames) verifying dimensions, revision, target, and image hashes. |

Client latency starts at scheduled send time (including client delay, which is also logged separately). A late frame finishes more than 16.67 ms after its scheduled tick (CPU deadline count over 600 frames, or 7,200 for `sustained`; display delivery is outside the test). Play's in-process edits signal the event stream on commit; a 100 ms timed check covers standalone process writes.

### Quick standalone verification commands

```sh
cargo test --workspace --locked
cargo test --release --locked -p sheet-server play_and_mcp_latency -- --ignored --nocapture
python3 scripts/mcp-load.py "$out/head/sheet-mcp" --writers --cycles 100 > "$out/writes.csv"
```
