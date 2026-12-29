# Performance & Benchmarks

Sheet tracks two benchmark suites:

1. **Agent design benchmarks** (`benchmark/`) — end-to-end wall-clock time, token usage, tool reliability, and visual craft when an AI agent builds editable native designs over MCP.
2. **Native Rune latency & resource benchmarks** (`apps/native/scripts/`) — frame preparation, Play, GPU shaders, idle CPU, and concurrent MCP throughput.

## Agent design benchmarks

The Signal benchmark in [benchmark/](../benchmark/README.md) runs Claude Code in an isolated temporary directory with built-in tools disabled and a single stdio connection to `sheet-mcp` against a fresh `SHEET_DATA_DIR`.

### Environment

| Parameter | Value |
| --- | --- |
| **Hardware** | MacBook Air, Apple M4 (4P + 6E cores), 16 GB RAM |
| **OS** | macOS 27.0 (Build 26A428, arm64) |
| **Node.js** | v26.13.1 |
| **Rust / Cargo** | rustc 1.98.1 (workspace toolchain pinned in `apps/native/rust-toolchain.toml`) |
| **Claude Code CLI** | 2.1.353 |
| **Model & effort** | `claude-opus-5-5`, `medium` effort |
| **Transport & scope** | `sheet-mcp --stdio`, `--tools ""`, `--allowedTools mcp__sheet`, `--disable-slash-commands`, fresh SQLite catalog |
| **Measured commits** | Baseline `bd8cece9` → balanced build `aa79c2c1` → taste-refined `320929a5` |

Elapsed time starts immediately before launching Claude and ends when the final `Done` result arrives (excluding setup and review). Total tokens sum `input_tokens + output_tokens + cache_creation_input_tokens + cache_read_input_tokens` from the final result event once.

### Measured results (21 December 2026)

| Scenario | Commit | Wall time | Total tokens | Output tokens | Tool calls | Tool errors |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| **Signal** (1200×800 desktop music player, official brief) | `bd8cece9` (baseline) | 122.4s | 563,491 | 10,799 | 18 | 5 *(excluded)* |
| **Signal** (1200×800, 1-pass solo) | `aa79c2c1` | **62.0s** | **78,316** | 5,704 | 2 | 0 |
| **Signal** (1200×800, with 1 polish pass, solo) | `320929a5` | **62.9s** | **110,767** | 6,529 | 3 | 0 |
| **Ledger** (iPhone 18 Pro mobile finance screen, solo) | `bd8cece9` (baseline) | 65.4s | 197,345 | 5,108 | 7 | 0 |
| **Ledger** (iPhone 18 Pro, solo) | `320929a5` | **40.4s** | **96,578** | 3,643 | 3 | 0 |
| **Meridian** (1440×900 editorial landing page) | `bd8cece9` (baseline) | 119.4s | 428,116 | 10,389 | 15 | 0 |
| **Meridian** (1440×900) | `aa79c2c1` | — *(parallel run)* | **134,151** | 7,030 | 3 | 0 |

### Three-design Codex sample (29 December 2026)

One [fixed trio](../benchmark/README.md#three-design-codex-comparison) per build, sequentially on Linux x64 (16 vCPUs, 32 GiB, Mesa llvmpipe), with Codex CLI 0.180.0, `gpt-6.3-astra` at high effort, Node 24.24.0 and debug-profile `sheet-mcp`. The table compares `4ae109a4` → `637a6b0b` using the same prompts and launch settings. Each attempt used a fresh blank design. The two added briefs are in [trio.mjs](../benchmark/scripts/trio.mjs).

| Brief | Time | Total tokens | Output tokens | API equivalent | Sheet calls | Tool errors |
|---|---:|---:|---:|---:|---:|---:|
| Signal | 173.9 s → 177.9 s | 296,253 → 175,692 | 6,318 → 6,155 | $0.536 → $0.422 | 5 → 3 | 0 → 0 |
| Ledger | 141.6 s → 148.0 s | 221,201 → 215,645 | 4,923 → 5,142 | $0.437 → $0.393 | 6 → 6 | 0 → 0 |
| Meridian | 239.7 s → 232.4 s | 348,123 → 155,487 | 9,135 → 9,258 | $0.696 → $0.551 | 7 → 2 | 0 → 0 |
| **Total** | **555.2 s → 558.4 s** | **865,577 → 546,824** | **20,376 → 20,555** | **$1.668 → $1.367** | **18 → 11** | **0 → 0** |

**Total tokens fell 36.8%, with elapsed time up 0.6%.** Uncached input went from 67,805 to 43,969 tokens and cached input from 777,396 to 482,300. Output stayed near 20,500. Codex counts cached input inside total input, so it enters the total once. The estimate uses [standard short-context API rates](https://developers.openai.com/api/docs/models/gpt-6.3-astra) of $8 per million uncached input tokens, $0.40 cached and $40 output. The CLI reported no separate cache writes. Subscription charges can differ. Totals use unrounded values.

In each run the first Sheet call started 7–15 seconds after launching Codex. Fewer reads reduced repeated input but did little to reduce generation time. One pair per brief cannot establish a typical speedup or a change in failure rate.

All six original frames passed visual and structural review against the briefs. Each returned a full-size preview, with editable text and geometry, no external assets and no tool errors. As a separate rendering check, the final HTML and CSS of each design were reimported into both builds, preserving the phone preset and bar. The ordered layer trees apart from generated identities, CSS and all rendered pixels matched for the same inputs. Independently generated artwork differed between runs.

### MCP response sizes

`apps/native/scripts/mcp-tokens.py` builds one three-frame design (24 cards each, the same `:root` tokens sent with each frame) and counts the characters of each response. It makes no model calls. Four characters are roughly one token. Pass a second `sheet-mcp` to compare two builds:

```sh
cd apps/native
cargo build --locked --release -p sheet-server
python3 scripts/mcp-tokens.py target/release/sheet-mcp
```

Measured on Linux x64 on 24 December 2026, against `35dd1f8`:

| Read | Before | After |
| --- | ---: | ---: |
| `getWebDocument`, whole design | 94,494 | 94,494 |
| Only its stylesheets (`fields`) | 94,494 | 7,150 |
| With `maxBytes: 8192` | 94,494 *(option refused)* | 466 |
| `getWebCSS`, whole design | 3,002 | 1,096 |
| `getWebCSS` for one frame (`rootId`) | 3,002 | 532 |
| `exportDesign` TSX | 21,383 | 20,445 |
| `tools/list` | 24,418 | 24,801 |

### Authoring and lookup replay

The [local replay](../apps/native/scripts/mcp-authoring.py) compares two `sheet-mcp` executables without model calls or access to the user's library. Build one executable per revision using `cargo build --locked --release -p sheet-server --bin sheet-mcp` from `apps/native`. Keep the older executable outside the build directory.

```sh
cd apps/native
python3 scripts/mcp-authoring.py /path/to/old/sheet-mcp target/release/sheet-mcp
# Optional token counts in place of UTF-8 bytes
uv run --with tiktoken==0.14.0 scripts/mcp-authoring.py /path/to/old/sheet-mcp target/release/sheet-mcp --tokens
```

The two servers start with copies of the same temporary library. Half the 2,048 designs have content. The script checks the IDs for a duplicate and a missing name, checks 24 proposed Lucide icons, then compares a phone built in two steps to a single preset write with repeated rows. The phone must have the same node count, HTML apart from generated IDs, CSS and PNG. Read times include the stdio round trip and JSON-RPC decode. After three warmups the script alternates build order across 31 timed samples. The script counts tool arguments and text replies with `o200k_base` when requested. It excludes startup, image blocks, client instructions and model generation.

On Linux x64 with Rust 1.99.1, the medians across seven release-build runs against `4ae109a4` were as follows. Each run used a fresh library. Random IDs affect the token counts. Scheduling can dominate a short stdio call, so the duplicate-name speedup ranged from 50× to 403×.

| Local task | Before, text tokens | After, text tokens | Before, median | After, median |
|---|---:|---:|---:|---:|
| Resolve two exact matches | 116,403 | 75 | 13.152 ms | 0.192 ms |
| Resolve a missing name | 116,403 | 16 | 12.844 ms | 0.040 ms |
| Check 24 icon names | 756 | 72 | 2.161 ms | 0.078 ms |

These are targeted tasks. With `compact:true`, a name lookup sends only the matching design records. The original lookup still returns the full list on ambiguity or a miss. An icon batch reports missing names in place of separate searches for the first candidate for each icon. For the 12-row phone, the HTML went from 447 to 239 tokens with the same 104 nodes and identical output. Model clients that already generate rows with loops may see less change.

The [three-design Codex series](../benchmark/README.md#three-design-codex-comparison) measures end-to-end time and actual model usage separately.

### Reproduce the Signal benchmark

```sh
(cd apps/native && cargo build --locked -p sheet -p sheet-server)
cd benchmark
npm test                 # offline verification (no model calls)
npm run plan             # print the exact brief and model settings
npm run record -- sheet  # run one live measured attempt (interactive confirmation)
npm run review -- <ID>   # inspect and record checklist review
npm run summary          # compute series medians
```

---

## Native latency & resource benchmarks

The [12 December 2026 comparison](../apps/native/benchmarks/2026-12-12/README.md) covers 20 workloads, including concurrent MCP edits, input replay, Play, memory after disconnect, and the tradeoffs measured against the previous performance pass.

These fixtures run against temporary catalogs using the local Rust toolchain, Python 3.9+, SQLite, and a GPU for rendering. They never touch personal designs. Run all commands below from `apps/native` on macOS or Linux with a clean checkout.

### 100,000 frames across a library and on one canvas

The [large library report](../apps/native/benchmarks/2026-12-28/README.md) compares `5a932eec` with the optimized app. It separates action time, time through the following Rune frame, process memory, and CPU in a desktop window.

To reproduce the release measurements from `apps/native`, use a clone with the baseline commit and enough temporary space for 104,000 project files. Each build has its own Cargo target directory. The scripts use disposable catalogs and keep the result logs.

```sh
out=$(mktemp -d)
python3 scripts/bench-scale.py "$out/builds" "$out/results" --build --rounds 4 --samples 32 --motion --desktop
```

- On macOS, omit `--desktop`. Linux uses GNU time (`/usr/bin/time`) for peak RSS. The window tests also require Xvfb, xauth, xdotool, the native X11 libraries and an available Vulkan device. They run in a separate X server.
- `--motion` builds the Rune tooling executable and the server test binary, then checks six settled screens and 96 replayed frames. With existing builds, run `python3 scripts/check-scale-motion.py "$out/builds" "$out/visuals"` to repeat just that check.
- For a shorter run with the same binaries, use `python3 scripts/bench-scale.py "$out/builds" "$out/quick" --only canvas mcp --rounds 1 --samples 8`. Use a new output directory for each run.

The primary catalog has 1,000 different cover colors. A second catalog holds 1,000 designs with identical covers. Window runs check the number of distinct PNGs and compare the saved images across builds. The scale suite also checks editor selection, camera centering, tab identity, computed style sources and the frame written by every project edit. Linux window runs check the persisted camera after real wheel input and confirm that a frame replaced on disk reaches the editor's library after the idle interval.

To repeat the accompanying control workloads, keep the same build directories. Both commands run one workload at a time and alternate which build goes first. The second keeps each round’s log in `$out/controls/<round>-<build>-<case>.log` and returns a failure status if any run failed.

```sh
python3 scripts/bench-native.py "$out/builds/base" "$out/builds/head" "$out/native" --rounds 3 \
  --only editor_latency editing library motion shader_frames server editor burst writers play thumbnails
mkdir -p "$out/controls"
n=0 failed=0
for round in 1 2 3 4; do
  for case in zoomed_out_500_frames added_page_500_frames grouped_500_frames material_page_500_frames \
              flat_page_navigation scale_10k play_hover corner_resize; do
    if [ $(((round + n) % 2)) -eq 1 ]; then first=base second=head; else first=head second=base; fi
    for side in "$first" "$second"; do
      SHEET_BENCH_SAMPLES=100 "$out/builds/$side/sheet-test" --test-threads=1 --ignored --exact --nocapture \
        "benchmarks::$case" > "$out/controls/$round-$side-$case.log" 2>&1 ||
        { echo "$round $side $case failed" >&2; failed=$((failed + 1)); }
    done
    n=$((n + 1))
  done
done
[ "$failed" -eq 0 ]
```

## Reproduce the December 12 comparison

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
| `live_screens` | Phone screens on several added pages, plain, with sibling selectors, and with container queries: startup, opening, each page's first and later visit, and every Live hover, press, release and transition frame through the frame that shows it. `SHEET_BENCH_PAGES` and `SHEET_BENCH_FRAMES` size it. |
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

### Motion inspector

From `apps/native`, measure selection of a frame with 500 and 1,000 buttons that animate on hover.

```sh
SHEET_BENCH_SAMPLES=5 cargo test --locked -p sheet --lib benchmarks::motion_selection -- --ignored --exact --nocapture
```

Each size runs with and without a separate `:nth-child(even)` rule. The benchmark reports the median time in milliseconds to select the frame and populate its inspector. It excludes import, deselection and rendering. After each selection it checks that Motion lists every button’s animation.

### Large designs

From `apps/native`, run the same 500 screens on Page 1, on an added page and in a single section on an added page. A fourth case, `material_page_500_frames`, uses 3,000 translucent panels with CSS backdrop filters and Liquid Glass and vibrancy presets. Expect 1,500 nonzero blurs on CSS-only builds and 2,500 on builds with native materials. The other 500 panels use clear glass with an explicit zero blur.

```sh
cargo test --locked --release -p sheet --lib 500_frames -- --ignored --nocapture --test-threads=1
cargo test --locked --release -p sheet --lib flat_page_navigation -- --ignored --nocapture
cargo test --locked -p sheet-db --lib large_design_reopens_at_the_limit -- --ignored
```

Each screen contains six cards, giving about 15,500 nodes. The tests report median and p95 times in microseconds for panning across frame boundaries at 100% (`pan_across`), pinching near 100% (`zoom_in`) and pinching around the fit-to-page view (`zoom_out`). Each step includes input handling and a headless Rune frame, excluding display presentation. The tests discard eight warmups and measure 100 steps per gesture by default. Use the same benchmark source, window size and `SHEET_BENCH_SAMPLES` on both builds.

`flat_page_navigation` puts 250,001 rectangles directly on one added page. It measures hover, pan and zoom near actual size, panning with a distant selection and zooming around the fitted overview. Zoomed-out views can draw consecutive plain fills in a single shape. Below 1%, the editor can sample dense groups of tiny opaque rectangles into images with a combined 16 MiB pixel budget per mounted overview. Selected layers, effects, media and text keep their individual paint paths. Hit testing and exports always use the design geometry.

The SQLite test saves a design with one million nodes across 50 added pages, checks that the next layer is rejected, and reopens the file from disk.

The editor keeps up to 64 page layouts with a combined estimated budget of 256 MiB. After opening a design, and once edits pause for a quarter of a second, it also lays out the pages nobody has opened yet, one at a time on the background workers and only while they fit, so the first switch to a page only draws it. An edit keeps the other pages' layouts unless it changes rules, components or something outside the current page. Laying a page out ahead reads image sizes from file headers and never downloads anything. The estimate covers the main style, box and index entries. It excludes the open document, active layout, variable-length data, images and renderer resources. Measure process memory separately.

## Apple Silicon frame preparation and idle checks

The worker comparison runs on macOS and Linux. It builds the release test executable once, starts a new process per configuration, and writes the actual worker count, per-round results and medians to CSV. Run it outside other builds and measurements.

```sh
out=$(mktemp -d)
python3 scripts/bench-workers.py "$out/workers" --rounds 4 --samples 32
```

The two scenes contain the same 48 frames and 864 cards. One puts 18 cards in every frame. The other concentrates 824 cards in eight neighboring frames. One worker uses serial page preparation. The other runs alternate the old equal-count split and the new cost estimate in the same binary. Requested counts are limited by available parallelism. `foreground` and `background` use the actual platform defaults. The overrides exist only in the render crate's test build.

From `apps/native` on macOS, with an awake display and the test window visible:

```sh
SHEET_BENCH_SAMPLES=32 cargo test --locked -p sheet-render tests::frame_pipeline -- --ignored --exact --nocapture
cargo test --locked -p sheet benchmarks::scale_10k -- --ignored --exact --nocapture
cargo test --locked -p sheet-shaders tests::gallery_submissions -- --ignored --exact --nocapture
cargo build --locked -p sheet --features rune/frame-profile
python3 scripts/bench-macos.py target/debug/sheet --seconds 45
```

`frame_pipeline` measures 48 independently positioned frames (6,960 nodes, including mixed-script text). `prepare` includes cascade, layout, text measurement and display-list recording. `through_view` adds replay into Rune elements, **not** GPU completion or presentation. Set `SHEET_BENCH_BACKGROUND=1` to sample the background pool instead. Small pages, in-flow roots, sibling-dependent selectors and container queries use the whole-page path.

`bench-macos.py` creates a temporary catalog and opens real windows. Leave the mouse and keyboard alone. It replays six seconds of pan/zoom in the editor, waits seven seconds after the last input, then measures the whole process (100% = one CPU core). It also checks Home. Any redraw, focus heartbeat or ≥0.5% CPU fails the idle check. Use `--scene editor` or `--scene home-light` to isolate a case. Interrupt wakeups are OS counters, not redraws. This test disables automatic update checks and uses no animated content.

On macOS the app watches SQLite WAL changes, uses the editor process's start time to validate idle selections, and schedules one-shot deadlines for transient UI. If the watch or process identity is unavailable it falls back to polling. For a zero-heartbeat measurement, start the editor before any standalone MCP servers: Sheet renews focus every 10 seconds while another Sheet process that already had the same catalog open at launch is still running, because that process may use the old 30-second expiry. Camera, folded-layer and named-version saves can use the background pool; revision-checked document transactions still return synchronously.

### M4 measurements

MacBook Air, Apple M4 (4 performance + 6 efficiency cores), 16 GB, macOS 27.0, Xcode 27.2. These are optimized dev/test builds (workspace opt-level 1, dependencies 2), not release numbers.

Medians of six alternating process pairs against `ed1c639a`, using the same workload with the old layout/paint calls on the baseline. The frame test discards four warmups and measures 32 iterations per process.

| Work | Before | After |
| --- | ---: | ---: |
| 6,960 nodes through Rune view construction | 9.22 ms | 5.10 ms |
| Same, median of per-run p95 | 10.22 ms | 6.21 ms |
| 10,164 nodes, warm layout | 13.23 ms | 9.87 ms |
| 10,164 nodes, paint-only recolor | 6.78 ms | 4.70 ms |
| 10,164 nodes, pan frame | 2.23 ms | 2.24 ms |

- **Allocations:** across eight identical frame iterations including warmup, process heap allocations fell from 2.36 million to 1.34 million (535 MB to 394 MB cumulative). The persistent pool trades less churn for more retained memory: heap at trace end rose from 2.2 MB to 7.4 MB, and reserved stack VM from 21 MB to 36 MB. Neither measure is peak RSS.
- **Time Profiler:** 4,990 of 5,577 sampled `sheet-frame-*` stacks ran on performance cores and all 16,698 sampled `sheet-bg-*` stacks on efficiency cores during separate pipeline runs. QoS biases scheduling; it does not pin a thread to a core.
- **Metal System Trace:** the 19-shader gallery went from 19 command buffers to 3 per pass (572 total over 26 paired passes, no buffer errors). Median gallery time including readback was 8.11 ms individually versus 2.77 ms batched across five runs. Different dimensions or reuse of the same program split a batch to avoid overwriting uniforms.
- **Display:** animation requests follow Rune's display link rather than a fixed 16 ms delay. The six-second camera replay logged 360 Rune frames (median gap 16.667 ms, p95 16.711 ms). The physical panel supports 60 Hz only; 120 input events per second do not demonstrate 120 Hz presentation.
- **Idle:** Home measured 0.014% over 35 seconds, with no frames or focus writes. The editor measured 0.0054% over 45 seconds with no frames or focus writes before the final CSS reuse change. The final editor runs received external input (2 and 140 events, 1 and 3 redraws respectively), so neither qualified as a static sample. Both stayed below 0.5% CPU.
- **Power:** this Xcode's Power Profiler rejected macOS targets. Activity Monitor, process CPU time, wakeups and frame logs provide the idle checks instead.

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
