# Signal benchmark for Sheet

This is a Sheet-only adaptation of the [upstream runner at b8c82bc](https://github.com/heroui-inc/design-tools-benchmark/tree/b8c82bc6d45894df8a6519edc73cf64adbc21a1e) under its [MIT license](LICENSE). It keeps the [original brief](prompt.txt), Claude Code model `claude-opus-5-5`, medium effort, timing, usage accounting, optional recording and manual review. Each invocation measures one attempt. There are no comparison targets.

## Offline preparation

Use Node.js 24 or newer. No package install is needed. From this folder, `npm run plan` prints the brief and `npm test` uses simulated streams, Sheet responses and recordings. Neither command calls a model or edits a design.

For live use, build the local debug executables from the repository root with `(cd apps/native && cargo build --locked -p sheet -p sheet-server)`. Use a signed-in Claude Code CLI with access to the requested model. Record the commit, hardware and account conditions for the series.

## Live attempt only when authorized

From this folder, use `npm run record -- sheet` for one attempt without video. The runner checks `claude auth status` in its filtered environment, then waits for **ready** before creating a blank Signal document or sending the prompt. Return cancels. The live attempt consumes account usage.

Claude runs in a temporary working directory with built-in tools disabled and a single stdio connection to the checkout's `sheet-mcp`. The runner uses a fresh `SHEET_DATA_DIR` under `runs/<id>/sheet`. It checks that only the original blank design exists before starting and verifies that Main gained content afterward. The regular Sheet library and HTTP server are outside this workflow.

Add `--profile opus-5.6` for Claude Opus 5.6 at medium effort, or `--profile astra` for GPT-6.3 Astra at high effort through a signed-in Codex CLI. Put it before any video option. Without it the runner uses the original Opus 5.5 series. Codex support and `--window`, which records only the Sheet Dev window, come from [upstream at 88b888f](https://github.com/heroui-inc/design-tools-benchmark/tree/88b888f). See [result.md](result.md) for the latest run.

For optional silent macOS video, use `npm run record -- sheet --video`. This requires `ffprobe` and screen recording access. After **ready**, open the attempt in another terminal using the command below. Select Signal, specify the capture region in screen points or pick corners with Swift, then type **start**. Bring the canvas forward during the countdown. Leave it untouched until completion.

For an external window recorder such as Cue, use `npm run record -- sheet --window-video`. Open the isolated Sheet window after **ready** and start capturing only that window with audio and key logging off. Confirm the recorder is running before typing **start**. Keep it running until prompted, then stop and paste the absolute path of the original silent MP4 or MOV. The runner uses `ffprobe` and the final write time to estimate coverage and saves a private copy. Inspect the actual frames during review. External and region recordings belong to separate series.

## Inspect and review

To open an attempt during video setup or after measurement, replace `ATTEMPT_ID` with the printed ID and run from this folder.

```sh
SHEET_DATA_DIR="$PWD/runs/ATTEMPT_ID/sheet" SHEET_MCP_ADDR=127.0.0.1:0 ../apps/native/target/debug/sheet
```

Inspect the original design before editing it. Run `npm run review -- ATTEMPT_ID` and mark unverified requirements as no. Check the frame dimensions, editable layers, fonts, playback information, art, waveform, controls, queue and asset restrictions. Record interventions and failures even after recovery.

`npm run summary` checks every attempt. For multiple series in one folder use `npm run summary -- ATTEMPT_ID` to include every attempt with that build and recording mode. Only reviewed, accepted attempts contribute to medians. Keep the same build, CLI, settings and recording mode within a series. Preserve failed and interrupted attempts. Keep `runs/` private. Always open the `sheet` subfolder so app preferences cannot replace the attempt's `settings.json`.

Elapsed time starts immediately before launching Claude and ends when the final result arrives. Setup, video preparation, post-run inspection and review are excluded. Usage sums input, output, cache creation and cache read tokens from the final result once. The total includes repeated reads and does not represent cost.

## Three-design Codex comparison

This separate series keeps the Signal prompt and adds two fixed briefs inspired by the documented Ledger and Meridian scenarios. From this folder, `node scripts/trio.mjs` prints all three without starting a model. The series uses the same isolated Codex Astra profile, timer, usage meter and tool error checks as the Signal runner. The CLI reports cached input as part of input, so total tokens equal input plus output. Argument and reply sizes are separate diagnostics. Images count as image blocks.

For an authorized live comparison, build the debug `sheet-mcp` for one revision, then run `node scripts/trio.mjs --live` and confirm once. This spends quota on three sequential attempts. Each starts in a fresh directory with one original blank design. Repeat with the other revision, the same CLI and account, and the same environment. Keep the runner and prompts fixed. Keep private catalogs and measurements under `runs/trio/` out of Git. The series stays separate from `npm run summary`.

Review the original documents and full-size previews before comparing. Record every failure and rejection. Check one editable frame, native text and geometry, system fonts, no remote assets, no clipping and no manual corrections. Then check each brief.

- **Signal** needs a 1200 × 800 player, specified title, artist and timing, original cover art, waveform progress, controls and three upcoming tracks.
- **Ledger** needs an iPhone 18 Pro frame, legible status bar, exact balance, seven days of spending, both actions, three transactions and navigation.
- **Meridian** needs a 1440 × 900 editorial page, masthead and navigation, titled cover story, original landscape, reading action and three further categorized stories.

One pair per brief is a sample. Model decisions, cache hits and service load can change both time and tokens. Use the [local MCP comparison](../docs/performance.md#authoring-and-lookup-replay) to isolate Sheet's own behavior without additional model calls.
