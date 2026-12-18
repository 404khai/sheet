# Sheet native benchmarks, 12 December 2026

This comparison starts with the build that included [the first performance pass](https://github.com/DeepanshuMishraa/sheet/pull/6).
It tests an active editor, interactions, concurrent agents, rendered output and memory after the clients leave.

[Reproduce the workloads](../../../../docs/performance.md) · [Every metric](summary.csv) · [Individual runs](rounds.csv) · [Pooled tail latencies](tails.csv) · [Memory samples](residency.csv) · [Editor revisions and deadlines](sample-checks.csv)

With eight MCP clients sending 160 requests per second to a moving 2,904-node design, the updated build used **70% less process CPU time and 75% less peak resident memory** over two minutes. The median run missed 12 of 7,200 headless frame deadlines, down from 1,354. At the 95th percentile, agents received a response in 4.29 ms, down from 10.21 ms.

## Test setup

Tests ran on a 10-core Apple M4 with 16 GiB of memory, macOS 27.0 (26A428) and Rust 1.99.1. Both builds used locked release dependencies and temporary synthetic catalogs. The baseline is [`08d9b59`](https://github.com/DeepanshuMishraa/sheet/commit/08d9b59063939791aad3e2c1ed5ebd4477bf2fab), including PR #6. The candidate uses the production code at [`d1dfa50`](https://github.com/DeepanshuMishraa/sheet/commit/d1dfa5057a9cce53c6d2901484d230fe65eba9f5). The [comparison scripts](https://github.com/DeepanshuMishraa/sheet/tree/d908c9c7d11a2160fdca296e6197d2088a88315c/apps/native/scripts) cover all workloads in this report, including opening a tile, double-rate traffic, serial calls and memory after disconnect.

For latency each entry shows **p50 / p95** in milliseconds. For CPU time, resident memory and late frames, each entry shows a single measurement. Each value is the median of three runs with alternating build order. Negative percentages indicate reductions. Process CPU is user plus system time including setup and warmup except in the idle check. RSS excludes the Python load generator and may omit GPU allocations.

A headless frame ends when Rune completes its CPU work. Frame completion includes the delay from the scheduled tick. The pan, pinch and Home click replays include offscreen GPU submission. These tests do not measure physical display presentation or keystroke-to-screen latency.

The 10-second editor workload runs 160 requests per second on a moving 2,904-node design. The double-rate test schedules 320 requests per second against the same design. The two-minute test uses 160 requests per second and takes roughly one resident memory sample per second. The eight-writer editor test schedules 32 edits per second, plus retries and verification calls. The library and large-file cases use different catalogs, described in the [methodology](../../../../docs/performance.md).

For latency, the CSV `base` and `head` columns give each build’s median p50 and the `_p95` columns give its median p95. The `_max` columns retain the slowest observed sample across the three runs. The percentage changes below use the values before rounding. Each test uses the same machine, so results can vary with scheduling and GPU activity.

The [release binaries](builds.csv) are larger. The macOS arm64 executable grew from 52.9 to 58.6 MiB and the standalone MCP executable from 37.4 to 42.0 MiB. File size and process residency measure different things. Both release test builds retained symbols after a local `rust-objcopy` warning. The shipping and tooling executables on both sides were stripped.

One attempt to run the Home click, serial and idle suite stopped when SQLite reported a full volume while seeding the first idle catalog. We freed disk space and repeated that whole suite from scratch. Only the complete three-round set is included. The sustained and editor suites completed independently.

## Two minutes with eight agents on a moving canvas

| Measure | Before | After | Change |
| --- | ---: | ---: | ---: |
| Frame completion (ms) | 12.64 / 18.82 | 7.05 / 13.40 | −44% / −29% |
| Headless frame work (ms) | 11.25 / 15.85 | 4.25 / 8.45 | −62% / −47% |
| Late frames out of 7,200 | 1,354 | 12 | −99% |
| All agent calls (ms) | 8.24 / 10.21 | 1.27 / 4.29 | −85% / −58% |
| Total CPU time (s) | 173.3 | 51.86 | −70% |
| Peak memory (MiB) | 384.9 | 96.0 | −75% |
| RSS · 10–25 s (MiB) | 316.2 | 92.6 | −71% |
| RSS · 40–55 s (MiB) | 348.4 | 94.4 | −73% |
| RSS · 70–85 s (MiB) | 366.0 | 94.9 | −74% |
| RSS · 100–115 s (MiB) | 377.7 | 95.5 | −75% |

Across three two-minute runs, each build processed 57,600 scheduled calls and ran 21,600 editor ticks after warmup. The baseline missed 4,052 CPU deadlines (18.8%). The updated build missed 38 (0.18%). The number finishing more than two 60 Hz intervals after their scheduled tick fell from 437 to 0. All six runs reached revision 2,409.

| Pooled observations | Before p99 | After p99 | Before p99.9 | After p99.9 | Before worst | After worst |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Tick to completion | 113.93 ms | 15.30 ms | 263.71 ms | 17.04 ms | 358.69 ms | 21.19 ms |
| Frame work | 20.12 ms | 9.69 ms | 40.53 ms | 11.52 ms | 188.72 ms | 16.72 ms |
| Agent call | 16.46 ms | 5.49 ms | 27.07 ms | 18.47 ms | 58.38 ms | 33.33 ms |

A slow frame can delay later ticks. The fixed-rate test keeps overdue ticks in the sample. A real compositor may skip frames, so these figures describe the test’s scheduling backlog.

Across the three shorter runs, the editor missed 256 of 1,800 deadlines before and one after. With all eight clients scheduled together, the corresponding counts were 367 and three. With eight competing writers the counts were 516 and 16. The last test includes retrying stale edits. The updated build finished all 1,800 ticks within two 60 Hz intervals in each of these scenarios.

At 320 calls per second, the baseline missed 716 of 1,800 deadlines. The updated build missed none, with a worst completion of 16.566 ms. This ten-second test ran separately from the 160-call workload. Compare the two builds within each workload. We tested each rate at a different time on a shared machine.

## Changes worth watching

- In the staggered standalone test the median `listPages` call improved (0.77 → 0.63 ms), but p95 increased (0.99 → 2.44 ms). With one call in flight the same tool measured 0.64 → 0.43 ms at the median and 1.095 → 0.529 ms at p95.
- In an eight-call burst, p95 increased for `listDesigns` (6.58 → 10.05 ms) and `listPages` (7.72 → 9.88 ms). Across the entire burst workload, call p95 improved (20.19 → 10.56 ms). The load generator’s p95 delay before sending rose from 0.825 to 1.355 ms.
- Opening the 1,005-page fixture directly, before Home draws, took longer (7.2 → 9.2 ms median). This timer starts after the app initializes, which excludes the baseline’s scan of the library’s canvas JSON. A separate test clicks a tile after rendering Home and includes submission of the first editor frame (20.42 → 19.21 ms median, 21.67 → 21.57 ms p95).
- Timings include scheduling, transport and any backlog in the ordered writer. The third standalone baseline run had up to 2,188 ms of delay before sending. Its slowest call took 2,238 ms from the scheduled time. All runs are included in the [individual results](rounds.csv). Variation between runs limits how precisely these differences can be attributed to code.
- With the editor moving for two minutes, `listPages` took 0.837 → 0.916 ms at the median and 1.445 → 1.533 ms at p95. The median for the full mix went from 8.235 to 1.268 ms. At 320 calls per second, `listPages` p95 was 1.170 → 1.369 ms. The load generator also recorded slightly higher p95 start delays in all five scheduled mixes.

## Workload results

### Editor + MCP

| Measure | Before | After | Change |
| --- | ---: | ---: | ---: |
| Frame completion (ms) | 12.10 / 17.52 | 6.55 / 13.05 | −46% / −26% |
| Headless frame work (ms) | 11.14 / 15.49 | 3.65 / 7.96 | −67% / −49% |
| All agent calls (ms) | 8.18 / 9.69 | 1.16 / 3.95 | −86% / −59% |
| Process CPU time (s) | 14.69 | 3.89 | −74% |
| Peak memory (MiB) | 304.8 | 93.1 | −69% |
| Late frames out of 600 | 76 | 0 | −100% |
| Eight-call burst · frame (ms) | 13.60 / 59.86 | 8.92 / 13.36 | −34% / −78% |
| Eight-call burst · calls (ms) | 12.48 / 20.19 | 6.13 / 10.56 | −51% / −48% |
| Eight writers · frame (ms) | 12.46 / 19.98 | 7.05 / 11.38 | −43% / −43% |
| Eight writers · all commits (ms) | 122.1 / 153.6 | 41.19 / 53.56 | −66% / −65% |
| Eight writers · late frames | 89 | 6 | −93% |

### Interactions

| Measure | Before | After | Change |
| --- | ---: | ---: | ---: |
| Select frame (ms) | 8.10 / 8.71 | 3.00 / 3.20 | −63% / −63% |
| Resize preview (ms) | 6.01 / 6.67 | 2.80 / 3.05 | −53% / −54% |
| Save resize (ms) | 12.73 / 17.98 | 3.59 / 3.87 | −72% / −78% |
| Load an agent edit (ms) | 10.91 / 11.82 | 2.87 / 3.07 | −74% / −74% |
| Switch back to tab (ms) | 15.95 / 17.03 | 3.34 / 4.03 | −79% / −76% |
| Update text buffer (ms) | 2.60 / 2.77 | 0.695 / 0.747 | −73% / −73% |
| Commit text (ms) | 11.40 / 17.49 | 1.88 / 2.44 | −84% / −86% |
| Undo (ms) | 10.98 / 16.95 | 1.80 / 2.29 | −84% / −87% |
| Redo (ms) | 10.81 / 16.65 | 1.81 / 2.29 | −83% / −86% |
| Wheel pan (ms) | 3.50 / 3.77 | 3.13 / 3.53 | −11% / −6% |
| Pinch zoom (ms) | 11.66 / 13.19 | 2.11 / 3.29 | −82% / −75% |
| Refresh library (ms) | 29.05 / 31.03 | 0.488 / 0.504 | −98% / −98% |
| Open command palette (ms) | 29.44 / 32.14 | 0.916 / 0.928 | −97% / −97% |
| Cold image library (ms) | 178.1 / 191.1 | 158.4 / 167.1 | −11% / −13% |
| Cold library peak RSS (MiB) | 369.5 | 227.4 | −38% |

### Agents

| Measure | Before | After | Change |
| --- | ---: | ---: | ---: |
| Mixed calls (ms) | 7.78 / 9.08 | 1.04 / 4.83 | −87% / −47% |
| Server CPU time (s) | 8.37 | 1.30 | −85% |
| Peak memory (MiB) | 235.3 | 56.2 | −76% |
| Eight competing writes (ms) | 114.1 / 157.7 | 10.59 / 15.77 | −91% / −90% |
| 16 short sessions (ms) | 18.60 / 28.23 | 9.31 / 15.14 | −50% / −46% |
| Eight identical captures (ms) | 16.19 / 21.14 | 9.31 / 9.63 | −43% / −54% |
| Repeated captures (ms) | 15.75 / 22.29 | 2.88 / 3.17 | −82% / −86% |
| Eight distinct captures (ms) | 15.65 / 21.81 | 15.31 / 16.88 | −2% / −23% |
| RSS after disconnect · 1–5 s (MiB) | 163.7 | 70.8 | −57% |
| RSS after disconnect · 16–20 s (MiB) | 163.5 | 70.5 | −57% |

### Play + GPU

| Measure | Before | After | Change |
| --- | ---: | ---: | ---: |
| Open Play (ms) | 3.03 / 6.18 | 0.810 / 0.930 | −73% / −85% |
| HTML frame (ms) | 5.34 / 9.51 | 1.81 / 1.93 | −66% / −80% |
| Confirm write (ms) | 4.24 / 6.49 | 0.970 / 1.12 | −77% / −83% |
| Receive revision (ms) | 90.57 / 103.4 | 0.940 / 1.10 | −99% / −99% |
| Receive updated HTML (ms) | 97.94 / 106.8 | 2.79 / 3.15 | −97% / −97% |
| Mesh gradient (ms) | 0.560 / 0.825 | 0.550 / 0.755 | −2% / −8% |
| Shader gallery (ms) | 6.75 / 7.01 | 6.56 / 6.70 | −3% / −4% |

### Large file

| Measure | Before | After | Change |
| --- | ---: | ---: | ---: |
| Open 1,005-page file (ms) | 7.20 / 7.90 | 9.20 / 9.80 | +28% / +24% |
| Open from Home at 2× (ms) | 20.42 / 21.67 | 19.21 / 21.57 | −6% / ≈0% |
| First editor frame (ms) | 7.30 / 7.40 | 6.20 / 6.70 | −15% / −9% |
| Layers → Assets (ms) | 2.60 / 2.70 | 1.70 / 1.80 | −35% / −33% |
| Assets → Layers (ms) | 2.60 / 2.60 | 1.70 / 1.70 | −35% / −35% |
| Switch page (ms) | 0.900 / 4.40 | 0.300 / 2.90 | −67% / −34% |
| Back to layers again (ms) | 2.10 / 2.20 | 1.10 / 1.10 | −48% / −50% |
| Go to page 1,005 (ms) | 3.80 / 3.90 | 2.40 / 2.70 | −37% / −31% |
| Jump to component (ms) | 5.60 / 6.00 | 2.80 / 3.30 | −50% / −45% |
| Peak memory (MiB) | 74.8 | 71.0 | −5% |

### Tool calls

| Measure | Before | After | Change |
| --- | ---: | ---: | ---: |
| Staggered · all (ms) | 7.78 / 9.08 | 1.04 / 4.83 | −87% / −47% |
| One at a time · all (ms) | 7.54 / 10.30 | 0.544 / 1.21 | −93% / −88% |
| Staggered · setText (ms) | 3.59 / 9.64 | 1.39 / 5.09 | −61% / −47% |
| One at a time · setText (ms) | 3.80 / 9.23 | 1.14 / 1.59 | −70% / −83% |
| Staggered · listPages (ms) | 0.773 / 0.990 | 0.628 / 2.44 | −19% / +146% |
| One at a time · listPages (ms) | 0.641 / 1.10 | 0.431 / 0.529 | −33% / −52% |
| Staggered · listDesigns (ms) | 1.41 / 1.69 | 0.645 / 1.32 | −54% / −22% |
| One at a time · listDesigns (ms) | 1.31 / 2.22 | 0.422 / 0.484 | −68% / −78% |
| Burst · listDesigns (ms) | 4.79 / 6.58 | 4.27 / 10.05 | −11% / +53% |
| Burst · listPages (ms) | 5.36 / 7.72 | 4.38 / 9.88 | −18% / +28% |

### 320 calls/s

| Measure | Before | After | Change |
| --- | ---: | ---: | ---: |
| Frame completion (ms) | 13.66 / 18.76 | 6.50 / 10.73 | −52% / −43% |
| Headless frame work (ms) | 11.74 / 17.03 | 2.20 / 6.31 | −81% / −63% |
| Late frames out of 600 | 208 | 0 | −100% |
| Process CPU time (s) | 24.97 | 3.79 | −85% |
| Peak memory (MiB) | 333.2 | 95.0 | −71% |
| All agent calls (ms) | 7.14 / 10.67 | 0.934 / 2.66 | −87% / −75% |
| Set text (ms) | 3.82 / 8.85 | 1.63 / 3.59 | −57% / −59% |
| Scoped outline (ms) | 8.48 / 9.71 | 1.17 / 2.44 | −86% / −75% |
| Read 20 styles (ms) | 10.14 / 11.62 | 0.774 / 1.27 | −92% / −89% |
| Read scoped document (ms) | 2.88 / 4.07 | 0.765 / 1.14 | −73% / −72% |
| List designs (ms) | 1.46 / 1.97 | 0.605 / 0.892 | −59% / −55% |
| List pages (ms) | 0.776 / 1.17 | 0.652 / 1.37 | −16% / +17% |

### CPU and resident memory

| Workload | CPU before (s) | CPU after (s) | Peak RSS before (MiB) | Peak RSS after (MiB) |
| --- | ---: | ---: | ---: | ---: |
| Standalone server | 8.372 | 1.296 | 235.3 | 56.2 |
| One request at a time | 8.616 | 0.462 | 160.1 | 49.7 |
| Moving editor | 14.693 | 3.892 | 304.8 | 93.1 |
| Moving editor at 320 calls/s | 24.972 | 3.787 | 333.2 | 95.0 |
| Eight-call bursts | 22.133 | 6.925 | 368.7 | 98.0 |
| Competing writers | 5.739 | 1.45 | 57.5 | 35.9 |
| Writers and moving editor | 9.396 | 5.107 | 138.4 | 89.3 |
| Session churn | 6.399 | 3.009 | 172.8 | 65.2 |
| Screenshots | 21.101 | 8.775 | 232.6 | 126.0 |
| Gesture replay | 5.443 | 2.66 | 374.8 | 179.4 |
| Image library | 1.807 | 1.368 | 369.5 | 227.4 |
| Large design | 1.246 | 0.657 | 74.8 | 71.0 |
| Home tile click | 2.275 | 2.015 | 152.8 | 152.1 |
| Two-minute run | 173.342 | 51.857 | 384.9 | 96.0 |

The server, editor and capture tests run in one measured process apiece. The camera replay, cold library, page switches and Home click tests include CPU from a separate seed server and all test processes. Those rows report the highest individual RSS.

After the last of 100 waves of 16 sessions disconnected, median standalone server RSS during seconds 16–20 was 163.5 MiB before and 70.5 MiB after. Both builds used 0.00 seconds of CPU at the median over 20 seconds. One run of each build recorded 0.01 seconds, the sampling resolution on this machine. Idle CPU excludes startup and traffic.

### Remaining CPU work

A separate six-second macOS sample of the updated release editor under MCP traffic found waiting threads, memory copies, JSON string escaping, socket writes and Rune's tree building and painting. The sample includes blocked threads. It was collected outside the runs used for the tables, and stack counts do not represent CPU percentages. These measurements cover the local app and server, excluding any external model or agent process.

### Whole editor processes

The [432 launches](process.csv) alternate the two release builds and rotate through three design sizes. Each process includes fixture creation, opening the design, eight warmup cycles, two measured cycles of the editor benchmark and shutdown. These [process totals](process-summary.csv) include all ten cycles. The separate Home tile click measures opening an existing design.

| Design size | Build | Wall median (ms) | Wall p95 (ms) | CPU median (ms) | Median peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: | ---: |
| 121 nodes | Before | 129.9 | 146.3 | 129.1 | 59.3 |
| 121 nodes | After | 116.6 | 136.5 | 110.7 | 54.1 |
| 968 nodes | Before | 316.3 | 377.6 | 308.7 | 73.8 |
| 968 nodes | After | 175.3 | 209.3 | 165.4 | 59.4 |
| 2,904 nodes | Before | 833.4 | 935.3 | 817.8 | 114.0 |
| 2,904 nodes | After | 291.0 | 359.6 | 277.1 | 79.9 |

### Minimized windows

In three [visibility replays](visibility.csv) the animated mesh gradient published 51–52 updates in the first two seconds, zero in the next two seconds with the hidden signal, and 51–53 in two seconds after restoration. The first new pixels took 6.0–9.6 ms after the restore signal. This measures the shader worker with a simulated window state. It excludes the operating system’s minimize and restore animations. A backend with no minimized-state information can still pause when Rune reports the window hidden.

### How the capture settings were chosen

These were separate development experiments. The release screenshot workload above is the end-to-end comparison.

- [Concurrent capture trials](capture-trials.csv) used a 968-node design with eight frames, 16 measured cycles per run and three runs per configuration. In the development build, eight distinct captures took a median 24.16 ms with one slot, 18.24 ms with three and 18.10 ms with four. Four raised peak RSS from 123.8 to 133.5 MiB compared with three. Large images consume multiple slots. The overlap variants serialized readback while admitting the next submission.
- [Base64 trials](base64-trials.csv) measured four input sizes with the earlier codec and the block codec. At 1 MiB, mean encoding time went from 1,356 to 432 µs and decoding from 3,090 to 552 µs.
- [PNG filter trials](png-trials.csv) measured fast compression with five filters on four inputs. Every compressed result decoded to the original pixels. One 936 × 792 example went from 3,317 µs and 59,789 bytes with adaptive filtering to 732 µs and 63,231 bytes with Paeth. The codec trials used an optimized test program with development dependencies.

## Correctness

The workspace passed 338 tests with 15 ignored. The optimized app, server and shader suites passed 179 tests with 13 ignored. The workload driver runs the relevant ignored benchmarks separately. The page and component switching tests use the same synthetic design on both builds.

### Output checks

- The release servers produced the same 32 JSON results on a shared synthetic design. Across three more designs with plain styles, sibling selectors and container queries, 144 edits produced 636 matching read results. The comparison sorted object keys and excluded `updatedAt` from the changing designs.
- The [eight exported PNGs](pngs.csv) matched pixel for pixel at 1× and 2×. Their combined size went from 283,019 to 297,749 bytes (+5.2%). Fixed Paeth prediction trades compressed size for encoding time on demand. Persisted library tiles still use adaptive filtering.
- The [five app scenes](scenes.csv) were 2,880 × 1,800. Between 19 and 1,561 of 5,184,000 pixels changed per scene. The largest change was 2 out of 255 in any channel. The shader and thumbnail benchmarks compared hashes between builds.
- Every contested write test checked all eight commits per batch, the final text, and a second submission of an already applied transaction. Editor runs checked for monotonic revisions and verified the expected revision after the last scheduled frame. When several edits land between frames, the editor draws the latest revision. With eight competing writers, each run committed all 320 timed edits. The 600 timed ticks showed 243–249 distinct revisions before and 78–84 after. All runs reached the same final revision.

## Review verification

After the snapshot fix, we repeated the Play test on [`d6abb4d`](https://github.com/DeepanshuMishraa/sheet/commit/d6abb4d0630c7b39bef7c96c604e513416e41295) against the same [`08d9b59`](https://github.com/DeepanshuMishraa/sheet/commit/08d9b59063939791aad3e2c1ed5ebd4477bf2fab) baseline. The [six release runs](review-play.csv) alternated build order and each covered four linked frames with 1,232 layers, eight warmups and 100 measured samples per operation. Values are the medians of each build’s three p50 and p95 measurements in milliseconds.

| Play operation | Before p50 / p95 | After p50 / p95 |
| --- | ---: | ---: |
| Open Play | 3.96 / 5.70 | 0.72 / 0.82 |
| Fetch HTML frame | 6.72 / 9.91 | 1.69 / 1.79 |
| Confirm MCP write | 4.70 / 6.44 | 0.86 / 0.97 |
| MCP write to revision event | 86.63 / 103.16 | 0.83 / 0.94 |
| MCP write to updated HTML | 97.23 / 106.19 | 2.54 / 2.73 |

The [baseline server test executable](builds.csv) retained its symbols. The new release server test executable was stripped (SHA-256 `849bc3213216f62e1324613d1ae441a8a21feb1dc16de982ee4fa8fca1679dee`). Timings start after startup. These runs verify Play separately and leave the original 20-workload comparison unchanged.

We also replayed the editor workloads on the same commit to check revision ordering, write retries and final state. The disk filled while linking the updated release editor and shader tests, so these checks used the optimized development profile. Each row is a single run on 2,904 nodes. The two-minute run covers 7,200 measured ticks and the others cover 600 each. CPU and peak RSS cover the editor and server process, including setup.

| Workload | Measured operations | Final revision | Late ticks | CPU (s) | Peak RSS (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Eight clients at 160 calls/s | 19,200 calls | 2,409 | 39 | 55.26 | 97.9 |
| Eight clients at 320 calls/s | 3,200 calls | 409 | 0 | 5.53 | 105.7 |
| Eight concurrent writers | 320 edits in 1,314 attempts | 385 | 1 | 5.39 | 91.2 |

Revisions include warmup edits. All three runs reached the expected final revision without moving backward. The workspace passed 347 tests with 15 ignored, the release server passed 34 with two ignored and six Python driver tests passed.

## Rune updates

This build moves from [4ea92d0 to 4bc140b](https://github.com/anomalyco/rune/compare/4ea92d0092fa1d66170972f195e9e79dc9bad460...4bc140b2710847b29f66b175ecc4600e63d363f1) with 796 intervening commits. We removed the temporary frame latency override because Rune now [keeps three Metal drawables on 60 Hz macOS windows](https://github.com/anomalyco/rune/commit/e6beda393b1d478d8d1e9c448df796ebd52bda0c). The dependency also includes [incremental image uploads](https://github.com/anomalyco/rune/commit/235bd0b1f95ba84b9982e5062fdf6c3ab01f4557), [scroll updates](https://github.com/anomalyco/rune/commit/16f02685e875a707d0e72101943b43cb04d819ed) and [GPU reclamation](https://github.com/anomalyco/rune/commit/386995af3ec3495e8a0aacd69f60d6b0a72396cf). Sheet now uses [Rune’s minimized-window state](https://github.com/anomalyco/rune/commit/53699b843cde8ac790d3693d36ad5758c3eb02bf) to stop background shader rendering when the platform can report it.

Rune advanced while the first benchmark set was running. The [earlier summary](rune-9370c30/summary.csv), [rounds](rune-9370c30/rounds.csv), [tails](rune-9370c30/tails.csv) and [process measurements](rune-9370c30/process.csv) preserve the comparison against the same baseline with Sheet at [166955a](https://github.com/DeepanshuMishraa/sheet/commit/166955a10298da1fe72568dc2e20ca034bd172b1) on Rune 9370c30. Its launch measurements used 72 paired launches at 24 frames, then separate candidate-only runs with one measured cycle per launch. Build order, hardware load and shader behavior can vary between experiments. The main tables compare the full changes together. In the earlier comparison the baseline retained symbols in its release test executables and the candidate stripped them. Use the primary comparison above for matched builds.
