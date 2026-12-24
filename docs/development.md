# Developer & Testing Guide

Sheet's desktop app and MCP server live in the Rust workspace under `apps/native` and run on [Rune](https://github.com/anomalyco/rune) (no webview, no Node, no Tauri). The optional marketing website for [sheet.dipxsy.app](https://sheet.dipxsy.app) lives separately in `apps/site`.

## Architecture and crate map

Keep workspace crates acyclic (`sheet-model` imports no database, rendering, or app code). All mutations flow through typed `Transaction`s of `Operation`s in `sheet-model` that yield inverses for undo/redo and commit via compare-and-swap on revision.

| Path | Role |
| --- | --- |
| `apps/native/apps/sheet` | The Rune desktop app: design browser with live thumbnails, editor (layers, canvas, inspector, components, icons, shaders, comments, history, export, Play), settings, macOS menus; starts `sheet-server` and reloads when agents write |
| `apps/native/crates/sheet-model` | Document source of truth (nodes, stylesheets, pages, frames, components, variable modes, interactions) matching the SQLite JSON shape; typed transactions with inverses; JSX/TSX compiler & sync refresh; HTML/CSS/React/Tailwind export |
| `apps/native/crates/sheet-jsx` | Parses named JSX/TSX functions and locates source ranges without executing JavaScript |
| `apps/native/crates/sheet-css` | CSS engine: values (colors, lengths, `calc()`, gradients, shadows, transforms), selectors & specificity, cascade with `!important`, custom properties and `var()`, media and `@container` queries, UA stylesheet, computed styles |
| `apps/native/crates/sheet-layout` | CSS layout on [Taffy](https://github.com/DioxusLabs/taffy): block, flex, grid, absolute, two-pass `calc()`, replaced elements, and inline formatting for styled rich text |
| `apps/native/crates/sheet-render` | Paints laid-out boxes as Rune elements (`paint.rs`) for the canvas, thumbnails, and icon previews, plus offscreen GPU PNG/JPG/WebP captures of a page or node |
| `apps/native/crates/sheet-db` | SQLite schema (`rusqlite`), designs, project files and their Git history, comments & attachments, content-addressed large assets (`> 8 MiB`), compare-and-swap saves, idempotent `canvas_transaction` log |
| `apps/native/crates/sheet-server` | Loopback Streamable HTTP (port 4101 in dev, 4100 in release) and `--stdio` MCP server (`sheet-mcp`), 56 tools (`tools.json`), agent sessions & presence, `/ready`, `/api/asset/:id`, `/api/handoff/:token`, `/api/play/:token`, `/api/capture` |
| `apps/native/crates/sheet-figma` | Figma clipboard, `.fig` file, and REST API import into editable layers, components, and variable modes |
| `apps/native/crates/sheet-icons` | Compressed Hugeicons (6,990) and Lucide (2,100) data: search, editable `svg` node generation, restyling |
| `apps/native/crates/sheet-shaders` | 30 Paper shaders: parameter registry, GLSL-to-WGSL translation via `naga`, GPU renderer, live player thread |
| `apps/native/crates/sheet-setup` | Atomic user-level MCP configuration for 8 agents and installation of the embedded `sheet-design-guide` skill |
| `apps/native/crates/sheet-updates` | In-app updates on macOS, Windows and Linux: signed feeds, install checks, and the `package-updates` release packager |
| `apps/native/crates/sheet-appkit` | Minimal `unsafe` macOS AppKit integrations isolated behind safe Rust functions |
| `apps/native/vendor/grafta-figfile` | Vendored patched Figma `.fig` decoder (pinned via `[patch.crates-io]`) |
| `apps/native/vendor/rune-fx` | Vendored patched Rune GPU effects crate (pinned via `[patch."https://github.com/anomalyco/rune"]`) |

### View-only sharing

Shared tabs reuse a single loopback viewer and Cloudflare connection. Each tab owns one revocable credential scoped to a design. The fragment of the shared URL supplies a bearer credential, not a query parameter or a cookie. Viewer requests do not reach MCP.

`apps/native/apps/viewer` is a Rune WebAssembly app. Rune draws both the controls and the artwork on one WebGPU canvas; there is no HTML representation of the design. The app uses `sheet-css`, `sheet-layout` and `sheet-render` directly. It loads bundled fonts, referenced pictures and built-in Paper shader programs as needed. Camera movement, page changes, layer focus and shader animation run locally. WebGPU is required (HTTPS or localhost); the viewer does not switch to a software canvas.

Each guest holds an authenticated `GET /design/<id>/live` event stream. The first message contains all pages of the guest document and the initial page ID. Later messages carry changed and removed nodes, changed document properties, drag offsets, asset invalidation, guest presence, accent or Git updates. `Link::show` publishes editor previews before save. A separate worker wakes on database commits and rechecks external writers every 250 ms. The Git reader checks for changes every 500 ms while guests are connected, independently of painting and edits. A stalled guest skips intermediate states; reconnecting starts with a fresh document. The stream and pictures are never cached.

Opening Share reads the saved address from `sheet.sharing.json` beside the library. Start checks the tunnel, reads the route and requests a connector token in parallel. Only explicit setup can write to Cloudflare. Before issuing a link, Sheet requires an HTTPS response containing the current listener’s random probe value. For a new address it checks public DNS first to avoid caching a missing record locally. For saved addresses it falls back to public DNS if the system lookup fails.

Run these from `apps/native` after changing the viewer or its shared Rust code. Install `esbuild` on `PATH` for bundling the generated browser bindings. Match `wasm-bindgen-cli` to `Cargo.lock`.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
scripts/build-viewer.sh # builds the viewer and the editor; the editor needs clang
cargo test --workspace
```

Commit the regenerated `crates/sheet-server/viewer/` alongside its sources. Cargo embeds the HTML, compressed bindings and Wasm, so ordinary native builds and installed apps need no browser build tools. The marketing site serves no design traffic.

### Edit links

`apps/native/apps/web-editor` is the desktop editor itself (`apps/sheet`) compiled to WebAssembly, served at `/edit/<id>` as a bundle of its own. `sheet::LINKED` is true in that build and hides what needs a library, a file system or Cloudflare. A link is made with `Viewer::share` (view) or `Viewer::share_editing` (edit), and never changes kind. Only an edit link's token is accepted by `POST /design/<id>/edit`, `POST /design/<id>/export` and `GET /design/<id>/picture`; a view link gets 403 from each.

- The page holds the one shared design in an in-memory SQLite database, so the editor runs unchanged. `Db::record_edits` keeps each change as a typed `sheet_db::remote::Edit`.
- `apps/sheet/src/remote.rs` sends them one at a time and in order. The desktop applies each through the same checked transactions to the design as it is then, or refuses it with a reason, which undoes it on the page. Edits carry ids, so a resend is not applied twice. An edit can't show another design's pictures, and the desktop loads a picture address a guest added only from public addresses.
- What the desktop has is the truth. Each state from the live stream carries a `turn`, and the page shows that state with the edits it doesn't have yet applied on top.
- Edit links stream the whole document, comments, grids and asset names. View links keep the filtered document in `sheet_model::guest`.
- A page can't read its GPU back, so exports run on the desktop (`sheet_server::export`). Web pictures in them are fetched only from public addresses.

To try both pages without Cloudflare, share a **copy** of a library on `localhost:4177`:

```sh
cargo run -p sheet-server --example share -- /path/to/copy/sheet.db
```

### Rendering and compositor notes

- `crates/sheet-render/src/paint.rs` translates every laid-out box into Rune elements with fills, per-side borders, border radii, shadows, linear/radial/conic gradients (tiled when `background-size` requests it), opacity layers, clipping, transforms, blur, inline SVG vector shapes, rich text with horizontally padded inline boxes (inline boxes use text line-height and omit top/bottom padding), and live shader frames.
- `@container` rules resolve after a first layout pass measures each query container; resized query containers and combined CSS states restyle in Play without redundant hover layout passes.
- **Compositor:** `LIQUID_GLASS_SETTING` is currently `false` on `main`, so `apps/sheet/src/lib.rs` skips installing the inactive glass compositor at startup. Vibrancy (macOS per-view materials, Windows Mica, Linux Blur) is controlled independently via the **Vibrancy** switch in **Settings → General**.

## Common commands

Run Rust commands from `apps/native` (the workspace pins Rust `1.99.1` in [apps/native/rust-toolchain.toml](../apps/native/rust-toolchain.toml)):

```sh
cd apps/native
cargo check --workspace                                # typecheck every crate
cargo test --workspace                                 # run all unit and workflow tests
cargo test -p sheet-updates                            # install a signed update with a disposable key
cargo run -p sheet                                     # launch desktop app + loopback MCP server
cargo run -p sheet-server --bin sheet-mcp              # launch standalone HTTP MCP server
cargo run -p sheet-server --bin sheet-mcp -- --stdio   # launch stdio MCP server
cargo build --locked --release -p sheet -p sheet-server
```

### Sheet Dev

Debug builds of the app and standalone MCP server share a separate library. On macOS, `cargo run -p sheet` uses the same identity and library as the development bundle.

| macOS | Sheet Dev | Sheet |
| --- | --- | --- |
| Bundle ID | `design.sheet.desktop.dev` | `design.sheet.desktop` |
| Design links | `sheet-dev://` | `sheet://` |
| Library under `~/Library/Application Support/` | `Sheet Dev/sheet.db` | `Sheet/sheet.db` |
| Local MCP port | `4101` | `4100` |

Windows uses `%APPDATA%\Sheet Dev` and Linux uses `${XDG_DATA_HOME:-~/.local/share}/sheet-dev` for development. Each library has its own assets, settings and thumbnails. Launching Sheet Dev never copies or syncs release data. Explicit `SHEET_DATA_DIR`, `SHEET_SQLITE_PATH` and `SHEET_MCP_ADDR` overrides still apply.

To build a local Mac app with its own Dock entry and design links, run these commands from `apps/native`. Quit any running copy of Sheet Dev before rebuilding.

```sh
cargo build --locked -p sheet -p sheet-mcp-launcher
scripts/bundle-macos.sh --dev
open "target/debug/Sheet Dev.app"
```

### Coding conventions

- Rust 2024 edition; `#![forbid(unsafe_code)]` is enforced where present.
- Avoid `.unwrap()` on fallible paths in app code; return errors with actionable recovery messages.
- Place crate tests in each crate's `tests.rs` (or `workflow_tests.rs` in `apps/sheet`).
- Use Conventional Commits with scopes (e.g., `feat(native): …`, `fix(server): …`, `docs(…): …`).
- When updating `skills/sheet-design-guide`, note that `sheet-setup` embeds those files via `include_str!`, and users install them locally with **Settings → Agents → Install skill**.

## Headless snapshots and scripted replays (debug builds)

Debug builds expose Rune's headless snapshot and input-script flags. Always point `SHEET_DATA_DIR` at a **temporary copy** of a database when scripting edits — headless runs never start the MCP server or updater.

```sh
cd apps/native
target/debug/sheet --snap home.png --settle --size 1440x900
SHEET_SCENE_DESIGN="Crypto Profile Card" target/debug/sheet --snap editor.png --scene editor --settle
target/debug/sheet --script drag.json --scene editor --snap after.png --at 2
```

- `--scene <name>` selects a built-in scene (for example `editor`, `inspector`, `component`, `layers`, `motion`, `settings`, `palette`, `dark`, `welcome`, `git-tour`, `update-offer`, `update-progress`).
- `SHEET_SCENE_DESIGN` picks the design by name or ID (otherwise the most recently edited design opens).
- `--realtime` lets live Paper shaders step on wall-clock time during a snapshot.

### Play window smoke replay (macOS)

On macOS, replay Play in a real window against a **temporary copy** of a database containing the `system` design and its `Desktop` frame:

```sh
cd apps/native
SHEET_DATA_DIR=/path/to/temp-copy SHEET_SCENE_DESIGN=system \
  target/debug/sheet --scene editor --window-script scripts/play-window-smoke.json
```

The script selects `Desktop` by its canvas label, enters and exits Play twice, prints `rune-script-done` on completion, and leaves the editor window open.

## Specialized verification suites

- **Large Figma imports:** `cargo run -p sheet-figma --example check_large_import -- /path/to/library.fig` decodes local files, plans and applies each import in memory, and checks that the resulting document survives a JSON save/reopen. It reports node, component and instance counts and every import warning, including any instances flattened into editable layers without opening or changing your Sheet library. This does not measure interactive editing or rendering performance.

- **Figma reference & thumbnail checks:** See [Figma Acceptance Checks](./figma-acceptance.md) for optional Grida corpus clipboard, Auto Layout Playground geometry, and rendered PNG thumbnail tests.
- **Latency, Play hover, and concurrent MCP benchmarks:** See [Performance & Benchmarks](./performance.md) and the [12 December 2026 report](../apps/native/benchmarks/2026-12-12/README.md).

## Optional: website development (`apps/site`)

`apps/site` is an independent Vite + React + TypeScript project for [sheet.dipxsy.app](https://sheet.dipxsy.app) and is not part of the Cargo workspace:

```sh
cd apps/site
bun install
bun run dev
bun run check
bun run build
```

## CI and release workflow

[.github/workflows/release.yml](../.github/workflows/release.yml) runs only when a `vX.Y.Z` tag is pushed:

1. **Verify** checks the tag equals `[workspace.package] version` in `apps/native/Cargo.toml` and that every Sheet crate in `apps/native/Cargo.lock` carries the same version. A mismatch fails in seconds, before any build starts.
2. **Build** packages macOS arm64, macOS x64 (cross-compiled on Apple silicon), Windows x64 and Linux x64 in parallel (and signs each platform's updates with `TAURI_SIGNING_PRIVATE_KEY`). One failed platform cancels the others.
3. **Publish** creates the GitHub release with all artifacts in one step, so a release never appears half-built. A rerun finishes and publishes a draft left by a cancelled run, but refuses to touch an already published release (delete it or release a new version). Only the highest version is marked Latest, so an older tag published late never replaces it.

To release:

```sh
# bump [workspace.package] version in apps/native/Cargo.toml, then
cd apps/native && cargo update --workspace && cd ../..
git commit -am "chore(release): v1.0.0" && git push
git tag v1.0.0 && git push origin v1.0.0
```

[.github/workflows/release-cache.yml](../.github/workflows/release-cache.yml) keeps the Cargo cache warm on `main` (GitHub lets a tag run restore only caches from its own ref or the default branch). It rebuilds when `Cargo.lock` or the toolchain changes and touches the cache weekly so it is not evicted. Both workflows share [.github/actions/setup-native](../.github/actions/setup-native/action.yml) so their cache keys match.

### Review imported component links

Import the library and the consuming kit into the same design, either together
or separately in either order. After each import job finishes, Sheet scans successful
new imports against each other and earlier imports in both directions on a worker.
Nothing opens when there are no matches. A single direction is recommended with
file names, counts, **Review** and **Link all verified** actions. Multiple directions
require choosing a direction to review. **Not now** leaves the design untouched;
links are only applied after explicit consent. Changing the design, tab or
revision dismisses an outdated review.

On Main, choose **File → Review Component Links…**
or use the import report in Export. Pick the library first and the import to
update second. The review counts source locations, including nested template
layers. One template link can update multiple live copies. Click a component
group to exclude or include it. Apply saves the selection as one undoable edit.
The original definitions stay in the design.

Sheet stores the import name, file-local symbol IDs, available published keys,
library move history and mapped layer references in the import transaction.
The review runs off the UI thread against a specific revision. Older imports
can still compare their existing instances structurally. To recover nested
references missing from older imports, import both files into a fresh design.

Linking editable layers requires a shared published identity and compatible
structure. The matcher compares ordered elements, attributes, vector paths and
styles, journals supported differences, and verifies that every bound node
renders identically. It skips conflicting or ambiguous identities, unsupported
overrides, slots, code components and incompatible geometry. This workflow
does not synchronize separate designs.

For an optional local integration test, set `SHEET_TEST_LIBRARY` and
`SHEET_TEST_KIT` to paths of related Figma exports within the build's capacity.
Run `cargo test -p sheet imported_library_links_round_trip -- --ignored --nocapture`
from `apps/native`. The test uses a temporary library.
