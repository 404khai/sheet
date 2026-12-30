# Developer & Testing Guide

Sheet's desktop app and MCP server live in the Rust workspace under `apps/native` and run on [Rune](https://github.com/anomalyco/rune) (no webview, no Node, no Tauri). The optional marketing website for [sheet.dipxsy.app](https://sheet.dipxsy.app) lives separately in `apps/site`.

## Architecture and crate map

Keep workspace crates acyclic (`sheet-model` imports no database, rendering, or app code). All mutations flow through typed `Transaction`s of `Operation`s in `sheet-model` that yield inverses for undo/redo and commit via compare-and-swap on revision.

| Path | Role |
| --- | --- |
| `apps/native/apps/sheet` | The Rune desktop app: design browser with live thumbnails, editor (layers, canvas, inspector, components, icons, shaders, comments, history, export, Play), settings, macOS menus; starts `sheet-server` and reloads when agents write |
| `apps/native/crates/sheet-model` | Document source of truth (nodes, stylesheets, pages, frames, components, variable modes, interactions) matching the SQLite JSON shape; typed transactions with inverses; JSX/TSX compiler & sync refresh; HTML/CSS/React/Tailwind export |
| `apps/native/crates/sheet-jsx` | Parses named JSX/TSX functions and locates source ranges without executing JavaScript |
| `apps/native/crates/sheet-css` | CSS engine: values (colors, lengths, `calc()`, `min()`, `max()`, `clamp()`, gradients, shadows, transforms), selectors & specificity, cascade with `!important`, custom properties and `var()`, media and `@container` queries, UA stylesheet, computed styles |
| `apps/native/crates/sheet-layout` | CSS layout on [Taffy](https://github.com/DioxusLabs/taffy): block, flex, grid, absolute, `calc()`, `min()`, `max()` and `clamp()` against the box each percentage is of, replaced elements, and inline formatting for styled rich text |
| `apps/native/crates/sheet-render` | Paints laid-out boxes as Rune elements (`paint.rs`) for the canvas, thumbnails, and icon previews, plus offscreen GPU PNG/JPG/WebP captures of a page or node |
| `apps/native/crates/sheet-db` | SQLite schema (`rusqlite`), designs, project files and their Git history, comments & attachments, content-addressed large assets (`> 8 MiB`), compare-and-swap saves, idempotent `canvas_transaction` log |
| `apps/native/crates/sheet-server` | Loopback Streamable HTTP (port 4101 in dev, 4100 in release) and `--stdio` MCP server (`sheet-mcp`), 66 tools (`tools.json`), agent sessions & presence, `/ready`, `/api/asset/:id`, `/api/handoff/:token`, `/api/play/:token`, `/api/capture` |
| `apps/native/crates/sheet-paper` | Paper clipboard conversion and desktop public file import. The importer reads the first guest snapshot from `sync.paper.design` and converts the file’s layer relationships to the clipboard format. |
| `apps/native/crates/sheet-figma` | Figma clipboard, `.fig` file, and REST API import into editable layers, components, and variable modes |
| `apps/native/crates/sheet-sketch` | Sketch archives to editable pages, with warnings for unsupported effects |
| `apps/native/crates/sheet-penpot` | Penpot verbose archives (manifest version 1) to editable pages |
| `apps/native/crates/sheet-icons` | Compressed Hugeicons (6,990), Lucide (2,100) and Phosphor (1,512 in six weights) data: search, editable `svg` node generation, restyling |
| `apps/native/crates/sheet-kits` | UI kits from shadcn registries: the built-in shadcn/ui, reading and drawing other kits in a separate process, placing components as operations |
| `apps/native/crates/sheet-shaders` | 30 Paper shaders: parameter registry, GLSL-to-WGSL translation via `naga`, GPU renderer, live player thread |
| `apps/native/crates/sheet-setup` | Atomic user-level MCP configuration for 8 agents and installation of the embedded `sheet-design-guide` skill |
| `apps/native/crates/sheet-updates` | In-app updates on macOS, Windows and Linux: signed feeds, install checks, and the `package-updates` release packager |
| `apps/native/crates/sheet-appkit` | Minimal `unsafe` macOS AppKit integrations isolated behind safe Rust functions |
| `apps/native/vendor/grafta-figfile` | Vendored patched Figma `.fig` decoder (pinned via `[patch.crates-io]`) |
| `apps/native/crates/sheet-render/src/glass.rs` | In-canvas Liquid Glass using Rune's GPU effects. The editor and captures sample the rendered design. Window vibrancy in the design uses Rune's backdrop blur and saturation. |

### UI kits

A kit is React source, and Sheet has no browser. `sheet-kits` runs it once in [QuickJS](https://github.com/quickjs-ng/quickjs) through [rquickjs](https://github.com/DelSkayn/rquickjs), and keeps what it drew as layers and settled Tailwind CSS. Designs only ever receive those layers.

QuickJS is C, so it runs only in child processes, which the app starts and never shares memory with. They get no files or network, and stop at a time and a memory limit. Up to eight draw one kit together. Each component is drawn from a clean start, so the result does not depend on which process finishes first.

- `js/` holds the runtime: a small React, stand-ins for the packages kits import, and the class compiler. `bun install && bun run build` there writes `src/runtime.js`, which is committed.
- After a change to the runtime, `cargo run --release -p sheet-kits --example bundle redraw` draws the built-in kit again from the source in `data/`, without the network.
- `cargo run -p sheet-kits --example bundle` downloads shadcn/ui and redraws `data/`. Give it a registry URL or `@name` to try another kit without saving it.
- `cargo run -p sheet-kits --example contact <dir> [dark]` renders every component to PNG.
- Added kits live in `ui-kits/` beside the database, one `.kit` file each: how it looks, then its source, both compressed.
- A paired browser hears which kits there are on the `/library` stream and fetches each from `/kit/<id>`. `POST /kits` adds one and `POST /kit/<id>/delete` removes one, both on the desktop.

### Three.js scenes

The MCP operation [`insertThree`](mcp-and-agents.md#build-a-threejs-scene) uses a separate entry point in the kit reader. From `apps/native/crates/sheet-kits/js`, run `bun install --frozen-lockfile && bun run build:three` to regenerate the checked-in `../src/three.js`. The interpreter exits after one builder. It has no host callbacks. The model validates the graph again when reading a design, including shapes, segment counts and parent indices. The layer holds this data in `data-sheet-three`. Export writes constructors from these values.

`sheet-render/src/three` projects and depth-tests triangles into a cached still. Play owns the camera, geometry and depth buffers separately. On desktop it sends only the latest requested pose to the existing worker pool. The paired editor uses the same renderer in Wasm. Up to 16 visible layers share a 1.5 megapixel live budget. Static layers redraw on input. Animated layers request frames during visible Play, subject to reduced motion.

If overlapping geometry exhausts the raster budget, the renderer retries the whole scene at a lower resolution. The still cache looks up the requested size and counts the pixels actually retained toward its 4 megapixel limit. The layer dimensions and exported TypeScript stay unchanged.

A capture checks the crop, transforms, filters and ancestor clips before requesting a Three.js still. A frame, including a multi-page atlas, admits up to 16 distinct visible layers and 8 million pixels of stills. Layers with identical scene data count separately. When blending repaints a layer, it reuses that layer's first result. Each new request must fit before rendering. If the renderer reduces a still, later layers can use the remaining pixels.

Plain raster captures and page atlases set `approximate` when they omit a scene. MCP screenshots and image exports report budget omissions in `skippedImages` with reason `three-capture-budget`. A malformed scene from an older document gets `invalid-three-scene`. New inserts and attribute patches validate scene data before committing.

From `apps/native`, run `cargo test -p sheet-render --lib three_frame_cost -- --ignored --nocapture` for the CPU rendering time of a lit 21,120-triangle knot at 1035 × 816. This excludes compositing, presentation and input latency.

### Web version

The browser keeps two Cache Storage caches: `sheet-program` (the WebAssembly, by build) and `sheet-kept` (the library, thumbnails, designs and pictures, each with its revision). `web.rs` shows a kept copy at once and `Remote` holds edits until the owner's live copy arrives. `boot.js` asks for the library, and a linked design, before the program starts. The relay sends compressed streams when asked with `gzip`; its cloud copy answers while a desktop is silent.

The interface font there is `Allo Interface`, a subset of Allo Variable with its roundness fixed (`crates/sheet-server/web/allo-interface.ttf.gz`).

`apps/native/apps/web-editor` is the desktop app itself (`apps/sheet`) compiled to WebAssembly. `sheet::LINKED` is true in that build and hides what needs a library, a file system or Cloudflare. Rune draws it on one WebGPU canvas. `index.html` and `boot.js` are plain HTML around it: the code form, the home screen's designs and thumbnails while the program loads, and the reason when a browser can't run it. The page takes the list from the browser's copy, the cloud's (`GET /copy/library`) or the desktop, whichever is first, and gives way to the editor once that draws. The program's download shows its progress and starts over when nothing arrives for 20 seconds. Icon libraries are not part of the program: the editor fetches `/icons/<library>.json.z` after the first design opens.

`apps/web` hosts the editor and routes requests to `sheet_server::web::Web` through an outbound secure WebSocket. The desktop forwards only the web API to its own random loopback port, never MCP. The marketing site is a separate Worker.

- **Pairing:** `POST /pair` trades a single-use, ten-minute code for a bearer token and a fixed seven-day deadline. The Worker rate-limits by IP and resolves the code digest. Only the desktop chooses whether that code allows cloud sync. The desktop checks expiry on requests, open streams and saves. Removing a browser ends its streams and refuses its edits. A pending removal makes the desktop reconnect on launch until the Worker acknowledges the updated roster.
- **Logging out:** `POST /logout` ends the browser's own pairing. With cloud sync the relay ends it at once, whether or not the desktop is there. It refuses the token from then on, and names the browser to the desktop in `{ended}` once its accepted edits are replayed. Without cloud sync only the desktop can end it, so with the desktop off the page says that nothing confirmed it, and offers to try again or to forget the token in this browser only, which leaves it valid until its deadline.
- **With the window closed:** `sheet mcp --background` (`sheet-server/src/background.rs`) serves MCP and holds this same connection. The MCP port decides which process does: the app posts `/api/background/stop` and takes the port at launch, and starts another as it quits. Only one of them may connect, because they share a key.
- **Visibility:** `/d/<device>/<id>` opens the editor only for a browser paired to that device. Otherwise it opens the read-only Rune view with no bearer header. Only `GET /public/<device>/<id>/{live,image}` reaches the public handlers. The desktop checks `public_design`, filters the document and checks image references independently of the UI.
- **Library** updates arrive over `GET /library`. Changing the desktop language wakes the stream without requiring a design edit. `GET /design/<id>/live` sends the whole document first, then what changed. A worker wakes on database commits and rechecks external writers every 250 ms. A slow browser skips intermediate states, and reconnecting starts with a fresh document.
- **Design streams** use a random 32-digit hexadecimal `X-Sheet-Stream` value per browser tab. Reconnecting replaces the previous stream for that tab, paired browser, guest and design. Home sends `once` instead to read the first state and release the connection immediately.
- **Edits:** The page holds its designs in an in-memory SQLite database, so the editor runs unchanged. `Db::record_edits` keeps each change as a typed `sheet_db::remote::Edit`, and `apps/sheet/src/remote.rs` sends them in order to `POST /design/<id>/edit`. The desktop applies each through the same checked transactions, or refuses it with a reason, which undoes it on the page. Edits carry ids, so a resend is not applied twice.
- **The desktop's copy is the truth.** Each state from the stream carries a `turn`, and the page shows that state with the edits it doesn't have yet applied on top.
- **Exports** use the desktop GPU when connected. Otherwise `sheet_server::export` runs on the browser's local document with Rune's CPU painter and cached images. Web pictures on the desktop are fetched only from public addresses.

`apps/sheet/src/pairing.rs` owns the Pair panel. A library's random key in `web_device` authenticates the desktop to the relay. Only its SHA-256 digest appears in links. A separate Durable Object per digest holds the socket and multiplexes requests by ID. Do not connect two copies of the same database: they share a key.

`apps/web/sync.mjs` uses the device object's SQLite storage only for opted-in browsers. The authenticated desktop sends a roster at connect and whenever membership changes. Active sync records carry a token digest and expiry. `X-Sheet-Sync: 1` advertises client support, not authorization. After replay, `web/snapshot.rs` mirrors the active designs, the pictures they show and their thumbnails even when no browser is connected. The relay says which version of each copy it has (`have`), so only what differs is sent, in 64 KB parts that the relay acknowledges and that answers to pages go ahead of. A desktop or relay from before that sends or takes whole copies without thumbnails. The desktop sends the list of referenced pictures (`shown`) only after reading every listed design and its picture versions. An incomplete pass asks for the inventory with `complete: false`, retries on the next pass and never authorizes deletion. The relay prunes only on an explicit `complete: true`, so older desktops also keep their pictures. It replies with the versions it holds and the room left (`stored`). Each answer echoes the request’s `settlement` number. The desktop ignores old answers, retries a timeout even when nothing changes, and checks capacity again after replacing pictures before it sends new ones. When the 64 MiB cache fills, designs can displace thumbnails first and pictures second. Picture capacity includes space that thumbnails can give up. A thumbnail can never evict a picture.

Loading a project’s files can replace a picture under the same ID without changing the design revision. SQLite assigns a generation to each replacement. The startup grid shows visible thumbnails from browser storage while it checks up to six at a time with the relay, even when the revision matches. The editor can take over a request for the same design and revision. It also checks thumbnails it reads directly from a previous visit. The relay sends the stored picture or thumbnail version (`have`) to an available desktop, which answers 304 only when the full version still matches. Offline, the relay uses the requested revision’s thumbnail or supplies the design for the editor to draw. A missing copy returns 503 so the page can retry. Only a confirmed empty thumbnail returns 204. The relay also captures authenticated streams and image responses, never public views. Offline streams return `X-Sheet-Sync: cloud` and include the saved document and ordered `cloudEdits` (base64 of the original binary `Outgoing` frames). The library list also reflects queued creates, renames, visibility changes and deletes. A 202 means the journal write committed, **not** that the desktop applied the edit. A 507 leaves the unsent edit in the page.

The Worker replays journal entries over the authenticated socket, never a public HTTP replay route. The desktop checks opt-in, revocation, acceptance inside the session and a 30-day maximum age before calling `Db::apply_outgoing`. Retrying the same ID is safe. Once replay finishes, the Worker closes cloud streams so pages reconnect to the live desktop.

A delivered edit can still overlay the cloud copy until the desktop confirms a fresh snapshot. After replay and before the desktop reads the library, the Worker sends the last delivered sequence for each affected path in `receipts`, including paths without a cached version. The desktop returns that sequence as `through` with the full copy or, when the version matches, just the path and tag. For a live stream the Worker takes the same limit when it requests the stream. An acknowledgement that overtakes an older snapshot stays in the journal. For older desktops the Worker withholds affected tags to request full copies and uses the sequence known at the first mirror request on that connection.

The relay retires covered edits only after it stores the replacement or verifies the existing copy. It checks size and capacity before evicting anything. If a replacement cannot fit, the previous copy, its tag and its edit overlay remain available. A stream that could not store a design stops applying later changes that depend on the missing state.

A permanent refusal holds the remaining edits for that design for recovery. The relay uses the stored cloud session to handle logout even if the request omits `X-Sheet-Sync`. Pending edits still count toward the journal limit until replay. Rejected edits marked by logout stay available for recovery until 30 days after acceptance, outside the active journal’s quota and conflict checks. To prevent successive logouts from filling storage, the relay reserves recovery capacity for pending edits before returning 202. Pending and rejected entries together can occupy 32 MiB or 4,096 rows. A 507 leaves earlier receipts intact and lets the page retry a live save.

A cloud pairing lists recovery files at `GET /recovery/batches` from Home or `GET /design/<id>/recovery/batches` for one design. Each file covers at most 128 entries and 4 MiB of original payload. A range ends before a pending edit in the same selection, so a later refusal cannot add work to a file already listed. Replace `batches` with `<first>-<last>` to fetch that sequence range. At request time, the relay reads the eligible bytes together so an expiry during the transfer cannot interrupt it. The browser keeps them outside WebAssembly and aborts after 90 seconds of inactivity. Older pages can still request the whole file at `/recovery` or `/design/<id>/recovery`. See [browser workflows](workflows.md#open-sheet-in-a-browser) for limits.

Run these from `apps/native` after changing the web version or Rust code it uses. Install `esbuild`, `bun` and clang. Match `wasm-bindgen-cli` to `Cargo.lock`.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
scripts/build-web.sh
cargo test --workspace
```

Commit the regenerated `crates/sheet-server/web/` alongside its sources. Cargo embeds the page, compressed bindings and Wasm, so ordinary native builds and installed apps need no browser build tools. Released apps embed a copy that the release workflow builds from the tag, but the hosted Worker still serves the committed one. Run `scripts/build-web.sh --check` to typecheck the web version without building it. With only Xcode’s tools on macOS, set `AR_wasm32_unknown_unknown` to LLVM’s `llvm-ar`: Apple’s `ar` drops the C code, and linking then fails with undefined `sqlite3_*` symbols. To stage the same assets with fonts and shaders for the hosted Worker:

```sh
cargo run -p sheet-server --example web_assets
cd ../web
wrangler dev --env local --port 8790
# In a second terminal in apps/web:
bun test --timeout 12000 worker.test.mjs sync.test.mjs
```

The tests named `store: …` need no Worker, so CI runs those. Start a new test’s name that way only if it needs neither the Worker nor the network.

To exercise the full flow against that local Worker, run `SHEET_DATA_DIR="$(mktemp -d)" SHEET_LOCAL_RELAY=1 cargo run -p sheet` from `apps/native` and use `http://127.0.0.1:8790` instead of the address shown in Pair. The loopback override is a debug-only compile-time setting; never use your real library. Enable cloud sync before copying the code. Open a design, quit the app, edit in the browser, reload after **Saved to cloud**, then restart the same debug build with the same data directory.

The hosted relay is disabled. Normal desktop builds never open its connection, including in background MCP. Only a debug build with `SHEET_LOCAL_RELAY=1` connects, and only to loopback. Existing browser pairings can be removed locally.

Production serves a static offline page from `apps/web/offline`. Older apps keep attempting WebSocket upgrades, and open tabs retry their read streams. The static rewrites return plain text without invoking the Worker. A 200 response cannot upgrade the socket. Avoid a 403 on browser streams because it signals revocation. Writes and logout still fail with 503. Keep the Durable Object migration and class export to preserve the namespace. The local environment uses the full editor in `dist` and binds `ROOMS` separately.

Test the offline configuration from `apps/web` in two terminals.

```sh
wrangler dev --local --env="" --port 8793
SHEET_TEST_OFFLINE=1 bun test offline.test.mjs
```

**Rollback safety.** Keep a Worker build with the `ended` checks on requests and roster updates and the `logout_edits` recovery rule. To revert other changes, rebuild that version with the affected changes reverted. The SQLite guards block older roster writes from recreating a revoked cloud session, and the six-column `copies` table still accepts older writes. An earlier Worker can still forward a revoked credential to an online desktop that hasn’t received its logout, or discard recovery data on roster changes. Avoid deploying a pre-logout Worker until all affected pairings have been removed or expired and their recovery windows have closed. Verify that a token revoked with the desktop offline gets 403 both before and after the desktop reconnects, including requests without `X-Sheet-Sync`.

To try it without Cloudflare, serve a **copy** of a library on `localhost:4177`. The command prints the code:

```sh
cargo run -p sheet-server --example web -- /path/to/copy/sheet.db
```

### Rendering and compositor notes

- `crates/sheet-render/src/paint.rs` translates every laid-out box into Rune elements with fills, per-side borders, border radii, shadows, linear/radial/conic gradients (tiled when `background-size` requests it), opacity layers, clipping, transforms, blur, inline SVG vector shapes, rich text with horizontally padded inline boxes (inline boxes use text line-height and omit top/bottom padding), and live shader frames.
- `@container` rules resolve after a first layout pass measures each query container; resized query containers and combined CSS states restyle in Play without redundant hover layout passes.
- `sheet-render::glass::GlassCompositor` draws backdrop filters and lenses below a layer's fill and children. Frames without backdrop effects use Rune's default UI path. When automatic blur is off and the GPU lacks the storage buffers for Rune's lens renderer, a uniform-buffer shader samples the backdrop for frost. Refraction requires the lens renderer. The design's [materials](workflows.md#liquid-glass-and-vibrancy) are independent of **Settings → General → Vibrancy**, which controls the host window.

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
| MCP server name | `sheet-dev` | `sheet` |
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

The script activates `Desktop` by its canvas label, maximizes and restores the frame twice, prints `rune-script-done` on completion, and leaves the editor window open.

## Specialized verification suites

- **Public Paper links** can be tested with `SHEET_TEST_PAPER_URL='https://app.paper.design/file/…' cargo test -p sheet --lib live_paper_link -- --ignored --nocapture`. Use a public file with layers. This opens the link as a guest, checks the saved layers in a temporary library and exercises undo and redo. Paper’s guest snapshot format can change independently of Sheet.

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

[.github/workflows/ci.yml](../.github/workflows/ci.yml) runs on pull requests and `main` when the native app, embedded skill or capture assets, or the workflow changes. It typechecks the web version and runs `cargo test --workspace` on Ubuntu 22.04 and macOS. Linux runners have no GPU, so it installs Mesa's software Vulkan driver. `RUNE_ALLOW_NO_GPU=1` is not enough there: captures then use the CPU painter, which leaves out blends and skews, and the tests that compare pixels fail. [.github/workflows/web-relay.yml](../.github/workflows/web-relay.yml) runs the relay syntax checks and `store: …` tests when `apps/web/` changes without starting native Rust builds.

[.github/workflows/release.yml](../.github/workflows/release.yml) runs only when a `vX.Y.Z` tag is pushed:

1. **Verify** checks the tag equals `[workspace.package] version` in `apps/native/Cargo.toml` and that every Sheet crate in `apps/native/Cargo.lock` carries the same version. A mismatch fails in seconds, before any build starts.
2. **Web** builds the browser editor from the tag. Each platform downloads that build by artifact ID and embeds its three files. When updating `wasm-bindgen` in `Cargo.lock`, check that the pinned `taiki-e/install-action` revision includes the new version in its manifest.
3. **Build** packages macOS arm64, macOS x64 (cross-compiled on Apple silicon), Windows x64 and Linux x64 in parallel (and signs each platform's updates with `TAURI_SIGNING_PRIVATE_KEY`). One failed platform cancels the others.
4. **Publish** downloads only the artifact IDs returned by the four platform builds and checks that every expected file is present and nonempty. It uses the same file list for new releases and interrupted drafts. A rerun can finish a draft but never changes a published release. Only the highest version is marked Latest, so an older tag published late never replaces it.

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
