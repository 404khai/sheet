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
| `apps/native/crates/sheet-server` | Loopback Streamable HTTP (port 4101 in dev, 4100 in release) and `--stdio` MCP server (`sheet-mcp`), 66 tools (`tools.json`), agent sessions & presence, `/ready`, `/api/asset/:id`, `/api/handoff/:token`, `/api/play/:token`, `/api/capture` |
| `apps/native/crates/sheet-figma` | Figma clipboard, `.fig` file, and REST API import into editable layers, components, and variable modes |
| `apps/native/crates/sheet-icons` | Compressed Hugeicons (6,990), Lucide (2,100) and Phosphor (1,512 in six weights) data: search, editable `svg` node generation, restyling |
| `apps/native/crates/sheet-kits` | UI kits from shadcn registries: the built-in shadcn/ui, reading and drawing other kits in a separate process, placing components as operations |
| `apps/native/crates/sheet-shaders` | 30 Paper shaders: parameter registry, GLSL-to-WGSL translation via `naga`, GPU renderer, live player thread |
| `apps/native/crates/sheet-setup` | Atomic user-level MCP configuration for 8 agents and installation of the embedded `sheet-design-guide` skill |
| `apps/native/crates/sheet-updates` | In-app updates on macOS, Windows and Linux: signed feeds, install checks, and the `package-updates` release packager |
| `apps/native/crates/sheet-appkit` | Minimal `unsafe` macOS AppKit integrations isolated behind safe Rust functions |
| `apps/native/vendor/grafta-figfile` | Vendored patched Figma `.fig` decoder (pinned via `[patch.crates-io]`) |
| `apps/native/vendor/rune-fx` | Vendored patched Rune GPU effects crate (pinned via `[patch."https://github.com/anomalyco/rune"]`) |

### UI kits

A kit is React source, and Sheet has no browser. `sheet-kits` runs it once in [QuickJS](https://github.com/quickjs-ng/quickjs) through [rquickjs](https://github.com/DelSkayn/rquickjs), and keeps what it drew as layers and settled Tailwind CSS. Designs only ever receive those layers.

QuickJS is C, so it runs only in child processes, which the app starts and never shares memory with. They get no files or network, and stop at a time and a memory limit. Up to eight draw one kit together. Each component is drawn from a clean start, so the result does not depend on which process finishes first.

- `js/` holds the runtime: a small React, stand-ins for the packages kits import, and the class compiler. `bun install && bun run build` there writes `src/runtime.js`, which is committed.
- After a change to the runtime, `cargo run --release -p sheet-kits --example bundle redraw` draws the built-in kit again from the source in `data/`, without the network.
- `cargo run -p sheet-kits --example bundle` downloads shadcn/ui and redraws `data/`. Give it a registry URL or `@name` to try another kit without saving it.
- `cargo run -p sheet-kits --example contact <dir> [dark]` renders every component to PNG.
- Added kits live in `ui-kits/` beside the database, one `.kit` file each: how it looks, then its source, both compressed.
- A paired browser hears which kits there are on the `/library` stream and fetches each from `/kit/<id>`. `POST /kits` adds one and `POST /kit/<id>/delete` removes one, both on the desktop.

### Web version

The browser keeps two Cache Storage caches: `sheet-program` (the WebAssembly, by build) and `sheet-kept` (the library, thumbnails, designs and pictures, each with its revision). `web.rs` shows a kept copy at once and `Remote` holds edits until the owner's live copy arrives. `boot.js` asks for the library, and a linked design, before the program starts. The relay sends compressed streams when asked with `gzip`; its cloud copy answers while a desktop is silent.

The interface font there is `Allo Interface`, a subset of Allo Variable with its roundness fixed (`crates/sheet-server/web/allo-interface.ttf.gz`).

`apps/native/apps/web-editor` is the desktop app itself (`apps/sheet`) compiled to WebAssembly. `sheet::LINKED` is true in that build and hides what needs a library, a file system or Cloudflare. Rune draws it on one WebGPU canvas. `index.html` and `boot.js` are plain HTML around it: the code form, a home-shaped placeholder while the program loads and the reason when a browser can't run it, so the page is never blank.

`apps/web` hosts the editor and routes requests to `sheet_server::web::Web` through an outbound secure WebSocket. The desktop forwards only the web API to its own random loopback port, never MCP. The marketing site is a separate Worker.

- **Pairing:** `POST /pair` trades a single-use, ten-minute code for a bearer token and a fixed seven-day deadline. The Worker rate-limits by IP and resolves the code digest. Only the desktop chooses whether that code allows cloud sync. The desktop checks expiry on requests, open streams and saves. Removing a browser ends its streams and refuses its edits. A pending removal makes the desktop reconnect on launch until the Worker acknowledges the updated roster.
- **With the window closed:** `sheet mcp --background` (`sheet-server/src/background.rs`) serves MCP and holds this same connection. The MCP port decides which process does: the app posts `/api/background/stop` and takes the port at launch, and starts another as it quits. Only one of them may connect, because they share a key.
- **Visibility:** `/d/<device>/<id>` opens the editor only for a browser paired to that device. Otherwise it opens the read-only Rune view with no bearer header. Only `GET /public/<device>/<id>/{live,image}` reaches the public handlers. The desktop checks `public_design`, filters the document and checks image references independently of the UI.
- **Library:** `GET /library` streams the design list and appearance. Changing the desktop language wakes it without requiring a design edit. `GET /design/<id>/live` streams one design: the whole document first, then what changed. A worker wakes on database commits and rechecks external writers every 250 ms. A slow browser skips intermediate states, and reconnecting starts with a fresh document.
- **Edits:** The page holds its designs in an in-memory SQLite database, so the editor runs unchanged. `Db::record_edits` keeps each change as a typed `sheet_db::remote::Edit`, and `apps/sheet/src/remote.rs` sends them in order to `POST /design/<id>/edit`. The desktop applies each through the same checked transactions, or refuses it with a reason, which undoes it on the page. Edits carry ids, so a resend is not applied twice.
- **The desktop's copy is the truth.** Each state from the stream carries a `turn`, and the page shows that state with the edits it doesn't have yet applied on top.
- **Exports** use the desktop GPU when connected. Otherwise `sheet_server::export` runs on the browser's local document with Rune's CPU painter and cached images. Web pictures on the desktop are fetched only from public addresses.

`apps/sheet/src/pairing.rs` owns the Pair panel. A library's random key in `web_device` authenticates the desktop to the relay. Only its SHA-256 digest appears in links. A separate Durable Object per digest holds the socket and multiplexes requests by ID. Do not connect two copies of the same database: they share a key.

`apps/web/sync.mjs` uses the device object's SQLite storage only for opted-in browsers. The authenticated desktop sends a roster at connect and whenever membership changes. Active sync records carry a token digest and expiry. `X-Sheet-Sync: 1` advertises client support, not authorization. After replay, `web/snapshot.rs` mirrors the active designs and their assets even when no browser is connected. The relay also captures authenticated streams and image responses, never public views. Offline streams return `X-Sheet-Sync: cloud` and include the saved document and ordered `cloudEdits` (base64 of the original binary `Outgoing` frames). The library list also reflects queued creates, renames, visibility changes and deletes. A 202 means the journal write committed, **not** that the desktop applied the edit. A 507 leaves the unsent edit in the page.

The Worker replays journal entries over the authenticated socket, never a public HTTP replay route. The desktop checks opt-in, revocation, acceptance inside the session and a 30-day maximum age before calling `Db::apply_outgoing`. Retrying the same ID is safe. A permanent refusal holds the remaining edits for that design for recovery at `GET /design/<id>/recovery`. Once replay finishes, the Worker closes cloud streams so pages reconnect to the live desktop. See [browser workflows](workflows.md#open-sheet-in-a-browser) for limits.

Run these from `apps/native` after changing the web version or Rust code it uses. Install `esbuild` and clang. Match `wasm-bindgen-cli` to `Cargo.lock`.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
scripts/build-web.sh
cargo test --workspace
```

Commit the regenerated `crates/sheet-server/web/` alongside its sources. Cargo embeds the page, compressed bindings and Wasm, so ordinary native builds and installed apps need no browser build tools. To stage the same assets with fonts and shaders for the hosted Worker:

```sh
cargo run -p sheet-server --example web_assets
cd ../web
wrangler dev --port 8790
# In a second terminal in apps/web:
bun test --timeout 12000 worker.test.mjs sync.test.mjs
```

To exercise the full flow against that local Worker, run `SHEET_DATA_DIR="$(mktemp -d)" SHEET_LOCAL_RELAY=1 cargo run -p sheet` from `apps/native` and use `http://127.0.0.1:8790` instead of the address shown in Pair. The loopback override is a debug-only compile-time setting; never use your real library. Enable cloud sync before copying the code. Open a design, quit the app, edit in the browser, reload after **Saved to cloud**, then restart the same debug build with the same data directory.

Maintainers deploy from `apps/web` with `wrangler deploy`. To test against the deployed Worker with a fresh, isolated test library, pass `--hosted` after the database path in the next command.

To try it without Cloudflare, serve a **copy** of a library on `localhost:4177`. The command prints the code:

```sh
cargo run -p sheet-server --example web -- /path/to/copy/sheet.db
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
