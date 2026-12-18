# Sheet, native

Sheet in Rust on [Rune](https://github.com/anomalyco/rune): no webview, no Node, no Tauri.
The TypeScript app this replaced is gone; the SQLite file and the document JSON keep its
shape, so databases it wrote open unchanged.

```sh
cargo run -p sheet          # the app
cargo test --workspace      # every crate's tests
scripts/bundle-macos.sh 1.2.0  # Sheet.app and a DMG from the release build
cargo run -p sheet-server --bin sheet-mcp            # the MCP server alone, for agents while the window is closed
cargo run -p sheet-server --bin sheet-mcp -- --stdio # MCP over stdio, for clients that spawn it
```

From the extracted Linux release, run `./Sheet/install-desktop.sh` to add Sheet and its icon to your app menu.

## macOS updates

Use **Sheet → Check for Updates…** or **Settings → About**. Installed Apple Silicon
builds check GitHub after launch and every ten minutes while active. By default Sheet
downloads and verifies new versions in the background, then installs on quit without
reopening. Choose **Restart now** to switch immediately, or turn off **Automatic
updates** for manual checks and restarts only. Run Sheet from a writable Applications
folder, not the DMG. Debug and unbundled builds keep the manual release link;
headless runs never start the updater.

Publish a stable `vX.Y.Z` release to distribute an update. The release workflow
packages `Sheet.app` once, verifies its macOS code signature, and signs updates with
the existing `TAURI_SIGNING_PRIVATE_KEY` GitHub secret (and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if set). The private key must match the
Minisign public key in `crates/sheet-updates/src/lib.rs`. It is used only by the
packager, not the app build. This is update signing, not Apple notarization.

- Rune reads `sheet-macos.json` and verifies the Ed25519 signature, release sequence
  and SHA-256 of `Sheet-macos-arm64.tar.zst` before installing the matching bundle.
- Older Tauri clients use `latest.json` and the signed `Sheet_aarch64.app.tar.gz`
  to move to the native app. The DMG remains the standalone download.

`cargo test -p sheet-updates` uses a disposable signing key and temporary bundles.
Pull requests that change release tooling, native dependencies or the Rust toolchain
run all three packaging jobs without publishing. Only published releases sign and
upload artifacts. Direct pushes do not start the workflow.

## Headless tooling (debug builds)

```sh
target/debug/sheet --snap home.png --settle --size 1440x900
SHEET_SCENE_DESIGN="Crypto Profile Card" target/debug/sheet --snap editor.png --scene editor --settle
target/debug/sheet --script drag.json --scene editor --snap after.png --at 2
```

`SHEET_DATA_DIR` points the app and server at another database folder (use a copy when
scripting edits). Headless runs never start the server. Add `--realtime` when a snapshot
should show live shaders. Their frames come from a worker on the wall clock.

## Play and MCP latency

On macOS, replay Play in a real window against a **temporary copy** of the review
database. The script expects the `system` design and its Desktop frame.

```sh
SHEET_DATA_DIR=/path/to/temp-copy SHEET_SCENE_DESIGN=system \
  target/debug/sheet --scene editor --window-script scripts/play-window-smoke.json
```

The script selects Desktop by its canvas label, then enters and exits Play
twice. Rune prints `rune-script-done` when the replay completes. The window
should still be open in the editor.


Run the [local latency benchmark](LATENCY.md) to measure how fast saved edits reach browser Play.
On Apple M4, a native Play script with three linked frames, hover states, a form
and animation sampled 840 frames on a 120 Hz virtual clock at 1440 × 900 pt and
2× scale. During active Play, CPU p95 was 4.14 ms and p99 was 6.11 ms.
The headless run delivered 74.1 frames per wall-clock second with GPU completion
waits. It exercised typing into both form fields and restoring their values
after navigation.

## Crates

| Crate | What it does |
| --- | --- |
| `crates/sheet-model` | The web document (nodes, stylesheets, pages, frames) with the TS JSON shape; typed transactions with inverses; HTML/CSS export |
| `crates/sheet-jsx` | Parses named JSX/TSX functions and locates source ranges without executing JavaScript |
| `crates/sheet-css` | Our CSS engine: values (colours, lengths, `calc()`, gradients, shadows, transforms), selectors with specificity, the cascade with `!important`, custom properties and `var()`, media queries, a UA sheet, computed styles |
| `crates/sheet-layout` | CSS layout on Taffy: block, flex, grid, absolute, two-pass `calc()`, replaced elements, and an inline formatting context that turns text and inline elements into styled paragraphs |
| `crates/sheet-db` | The SQLite schema the TS server migrated; designs, versions, comments, assets; compare-and-swap saves; an idempotent transaction log |
| `crates/sheet-render` | Laid-out boxes painted as Rune elements (canvas, thumbnails, icon previews), and offscreen PNG/JPG captures of a page or node on the GPU |
| `crates/sheet-icons` | Hugeicons (6,990) and Lucide (2,100) as compressed data: search, the svg nodes an icon becomes, restyling |
| `crates/sheet-figma` | Figma clipboard, .fig files, and REST import into editable layers |
| `crates/sheet-shaders` | The 19 Paper shaders: params and uniforms, GLSL rewritten and translated to WGSL by naga, a GPU renderer and a live player thread |
| `crates/sheet-server` | MCP over Streamable HTTP on `127.0.0.1:4100` and over stdio (HTML in; HTML and React out, with Tailwind or CSS; selection and tree reads), agent sessions and presence, `/ready`, `/api/asset/:id` |
| `crates/sheet-updates` | macOS update feed, verification policy and release packager |
| `apps/sheet` | The Rune app: design browser with live thumbnails, editor with layers, canvas, inspector, undo/redo; starts the server and reloads when agents write |

The canvas is drawn by `crates/sheet-render/src/paint.rs`: every laid-out box becomes a Rune element
with fills, per-side borders, radii, shadows, gradients (tiled when `background-size` asks),
opacity layers, clipping, transforms, blur, inline SVG as vector shapes, rich text with horizontally padded
inline boxes (badges, chips), and live shader frames. Inline boxes
use the text line height and do not draw top or bottom padding. `@container` rules apply after a first
layout measures each query container.

## What the app does

The design browser (search, new, duplicate, archive, restore, delete for good); pages (add,
rename, page colour); the layers tree with drag to nest or reorder; selection one level deeper
per click; moving and resizing (eight handles, Shift keeps the ratio); the frame size list;
inspector and on-canvas text editing; copy, paste, duplicate, group, restack; components and
instances; images and the Assets tab; Icons and Shaders tabs; branches with conflict-by-conflict
review; undo and redo through inverses; comments, history and export panels; hand-off links;
settings (appearance, accents, agents, shortcuts, updates); a Motion section for `transition`
and `animation` (menus for property, easing, keyframes and repeat, drag-to-scrub times,
animation presets saved as `@keyframes`, and Play to watch it on the canvas, a transition
playing to its `:hover` look and back, whether the motion is inline or class CSS);
a CSS list that shows the rules styling the selection, `:hover` looks and keyframes included;
agents editing live over MCP with avatars.

MCP is available over Streamable HTTP and stdio.

### Code components

Copy one named JSX or TSX function and choose **Components → + → Paste JSX or
TSX**. Sheet creates the definition and its first instance in one undo step,
without running the code. Paste dependencies first. A pasted component starts
on the canvas only. Right-click its library row for **Copy as TSX**.

Drag a component from the library or use its insert button. Expand an instance
in Layers to edit text, styles or a slot. Duplicate keeps the component link
but never copies a call-site link. Detach removes just the outer link. Reset
one slot or the whole instance without moving it.

Ask an agent to bring a component from the project into Sheet. `importComponent`
compiles the supported JSX into native nodes, props and expression bindings.
`linkComponentUsage` associates one placed instance with an unambiguous call
site. In the inspector, **Connect to code** or **Copy sync request** copies
instructions for your agent. Choose **This usage only**, **Shared component**
or **New variant**. `previewComponentSync` proposes scoped edits. After you
review and approve them, the agent applies the patch in the source project;
`confirmComponentSync` verifies the supplied updated files before recording
the change in Sheet. No runtime, source watcher or automatic repository writes.
[Workflow and limits](../../skills/sheet-design-guide/references/web-authoring.md#linked-code-components).

## Play, review, and canvas materials

- Select one interactive layer or frame. **Play** (⌘↩) appears in the titlebar
  for native controls, prototype interactions, CSS states and playable animations.
  Nested controls play in their own screen. JSX imports use the same native
  layers as HTML; Play doesn't run JavaScript. Choose **Browser** for a browser preview
  that refreshes as Sheet or an agent saves edits. Pick a preview size and use
  **Compare** to see the native capture alongside the browser at the same size.
  Press Escape to leave native Play.
- Press **C** to pin a review thread. Click a layer or a blank part of the canvas,
  or drag over a region. Use the Comments panel to reply, add markup, or assign
  threads to a connected agent. Assign several pins together when they belong
  in one draft. Use the per-thread before and after crops to review the whole
  proposal and apply the branch.

Backups of designs with large assets should include both `sheet.db` and the
adjacent `assets` directory.

## Import from Figma or HTML

- **Figma selection.** Copy layers in Figma and paste in the Sheet canvas. For missing
  image fills, bring in the local file or import a Figma link.
- **Figma file.** Save a local `.fig` copy in Figma, then drop it on the Sheet canvas or
  choose **File → Import Figma File…**. Figma pages become Sheet pages.
- **Figma link.** Choose **File → Import Figma Link…** and paste a Figma design or layer
  URL. Enter a Figma personal access token with `file_content:read` scope, or leave
  the field empty if `FIGMA_TOKEN` is set. Sheet sends the token directly to Figma
  and uses it for that import. [Figma’s token setup](https://developers.figma.com/docs/rest-api/personal-access-tokens/)
- **Import destination.** From the design browser, File imports open a new design.
  With a design open, they add to the current design or draft.
- **HTML.** Paste HTML on the canvas, choose **File → Import HTML…**, or open `.html`
  files from the Export panel. Agents write HTML with `writeHtml` and get React back
  with `exportCode`.

Figma auto layout comes in as flex, text stays editable, and vector path geometry
comes in as SVG. The import report shows the layout count, any missing resources,
and approximations. Figma component definitions are also available in Sheet's library.
Instances stay linked when Sheet can reproduce their content and overrides. Other
instances become editable layers. Bound fill colors can use imported CSS modes
when a `.fig` file or Figma's Variables API includes their values.
The layer import is one undo step per file or selection.
The [Figma acceptance checks](crates/sheet-figma/ACCEPTANCE.md) cover a large source
file with images, editable auto layout, and reference geometry.

To run the clipboard compatibility tests against a frame and a component instance
copied from Figma, run these commands from `apps/native`. These fixtures come from Grida's
test corpus and stay outside the repo.

```sh
figma_fixture_dir=$(mktemp -d)
curl -fsSL https://raw.githubusercontent.com/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/clipboard/frame-with-r-g-b-rect.clipboard.html \
  -o "$figma_fixture_dir/frame.html"
curl -fsSL https://raw.githubusercontent.com/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/clipboard/component-component-instance-blue.clipboard.html \
  -o "$figma_fixture_dir/component.html"
SHEET_TEST_FIGMA_CLIPBOARD="$figma_fixture_dir/frame.html" \
SHEET_TEST_FIGMA_COMPONENT="$figma_fixture_dir/component.html" \
  cargo test -p sheet-figma figma_clipboard -- --ignored
```

The same corpus includes a Figma-authored `.fig` with a saved 400 × 125 thumbnail.
To compare Sheet's PNG export against it, run this from `apps/native` on a system
with a GPU. The check composites the reference on white to match Sheet's export,
counts pixels where any channel is off by more than eight levels, and allows up to
1% of the image to differ. The recorded result was 250 of 50,000 pixels (0.5%) on
this basic layout and fills fixture.

```sh
figma_fixture_dir=$(mktemp -d)
curl -fsSL https://media.githubusercontent.com/media/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/L0/frame.fig \
  -o "$figma_fixture_dir/frame.fig"
unzip -p "$figma_fixture_dir/frame.fig" thumbnail.png > "$figma_fixture_dir/thumbnail.png"
SHEET_TEST_FIGMA_FILE="$figma_fixture_dir/frame.fig" \
SHEET_TEST_FIGMA_THUMBNAIL="$figma_fixture_dir/thumbnail.png" \
  cargo test -p sheet figma_frame_matches_its_saved_thumbnail -- --ignored --nocapture
```
