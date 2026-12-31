# Repository Guidelines

Sheet is an infinite-canvas design tool. People arrange web-native nodes (real
elements and authored CSS) on a canvas; local MCP clients and hand-off consumers
mutate the same document through typed transactions. Designs have their
history in Git and one-way exports.

It is one native app in Rust on [Rune](https://github.com/anomalyco/rune): no
webview, no Node, no accounts. One SQLite file, one loopback MCP server.
The optional web editor uses a Cloudflare relay. Only browsers paired with cloud
sync enabled can use its temporary snapshots and durable edit queue.

**Stack:** Rust · Rune · Taffy · wgpu · naga · SQLite (rusqlite)

---

## Project Structure

```
apps/native/apps/sheet          The Rune app: design browser, editor, panels, settings
apps/native/crates/sheet-model  Web document, pages, frames, components, typed transactions + inverses, diff, export
apps/native/crates/sheet-css    CSS values, selectors, cascade, computed styles
apps/native/crates/sheet-layout CSS layout on Taffy; inline formatting
apps/native/crates/sheet-render Painting laid-out boxes as Rune elements; offscreen PNG/JPG/WebP captures
apps/native/crates/sheet-db     SQLite schema, designs, project files, Git history (read only), comments, assets, transaction log
apps/native/crates/sheet-server MCP over Streamable HTTP (127.0.0.1:4100) and stdio; presence; /ready, /api/asset/:id, /api/handoff/:token
apps/native/crates/sheet-icons  Hugeicons, Lucide and Phosphor data, search, svg nodes
apps/native/crates/sheet-kits   UI kits from shadcn registries: drawn in a sandboxed worker, placed as operations
apps/native/crates/sheet-shaders Paper shaders: GLSL → WGSL via naga, GPU renderer, live player
apps/native/crates/sheet-setup  Writes MCP config for Claude Code, Codex, Grok Build, opencode, VS Code, Pi, Prime Agent, …
apps/native/apps/web-editor     The web version: apps/sheet compiled to WebAssembly, plus its pairing and loading page
apps/native/crates/sheet-web    What the web version needs from the browser: its token, requests to the desktop, picture decoding
apps/web                        Hosted editor assets and device relay (Cloudflare Worker, Durable Objects)
apps/site                       The website (Vite + React, Cloudflare)
skills/sheet-design-guide       The agent skill; copy changes to ~/.agents/skills and ~/.claude/skills
docs                            Project documentation, README images, legal pages (privacy, terms)
```

See `docs/development.md` (linked from `apps/native/README.md`) for crate details and headless snapshot tooling.

---

## Commands

Rust commands run from `apps/native`; the site has its own `package.json`.

| Command | Purpose |
|---------|---------|
| `cargo run -p sheet` | The app; starts the MCP server |
| `cargo run -p sheet-server --bin sheet-mcp` | MCP server alone on `127.0.0.1:4100` |
| `cargo run -p sheet-server --bin sheet-mcp -- --stdio` | MCP over stdio |
| `cargo test --workspace` | Every crate's tests |
| `cargo check --workspace` | Typecheck |
| `cargo build --release -p sheet -p sheet-server` | Release `sheet` and `sheet-mcp` |
| `scripts/bundle-macos.sh <version>` | `Sheet.app` + DMG |
| `bun install && bun run dev` (in `apps/site`) | The website |

`SHEET_DATA_DIR` points the app and server at another database folder (use a
copy when scripting edits). Headless: `target/debug/sheet --snap out.png --scene editor --settle`.

Releases: pushing a `vX.Y.Z` tag runs `.github/workflows/release.yml`, which checks
the tag equals the workspace version, builds the web editor that the apps embed, builds
macOS (DMG), Windows (zip) and Linux (AppImage) in parallel, then publishes the GitHub
release with the expected files from all four platform builds. Pull requests run
`.github/workflows/ci.yml` and `.github/workflows/web-relay.yml`.

---

## Changelog

- Always update the [in-app changelog](apps/native/apps/sheet/releases/README.md)
  in the same PR as a user-visible feature, fix, or behavior change. Add or
  revise an entry in `apps/native/apps/sheet/releases/unreleased.json`.
  Describe what people can do or what now works. Combine related updates.
- Before a release, review the entries against the changes that will ship,
  move them to `X.Y.Z.json` in that directory using the exact native Cargo
  version, and reset `unreleased.json` to `[]`. During release preparation,
  put further changes for that release in its versioned file. Never rewrite
  notes for an already published version.
- Add the versioned titles and descriptions to all four `i18n/app` catalogs,
  preview `whats-new` and `whats-new-dark`, and run the release dialog tests.
  The [release guide](apps/native/apps/sheet/releases/README.md) includes
  the writing prompt and commands.

## Canvas Invariants

1. **The `Document` in `sheet-model` is the only writable source of truth**, normalized by node id, with the JSON shape the database stores.
2. **No code-node escape hatch.** HTML is an interchange format, never the stored model.
3. **All mutations are `Transaction`s of `Operation`s** with stable ids, applied by the same engine for the editor and MCP tools. Every apply yields an inverse (undo).
4. **Saves are compare-and-swap on revision** and logged idempotently in `canvas_transaction`.
5. **Pointer previews are live-only**; commit one transaction on release.
6. **Exports are one-way** (HTML, JSON, PNG, JPG, WebP).
7. **Git is the only versioning.** Sheet has no versions, drafts or branches of its own. It reads Git for History, and creates and switches branches when asked (`repository/branch.rs`). Resolving a merge conflict writes only the design's files (`repository/conflict.rs`), and the merge driver only the file Git hands it (`repository/driver.rs`). It never stages, commits or pushes.
8. **Archive is the soft way out.** A hard delete always asks for confirmation first (grid menu or Archived view); the store deletes only archived designs, so the app archives first.
9. **Destructive MCP actions need confirmation** (`confirmed: true`).
10. **A project design mirrors `designs/<name>/`, and files win.** Edits the files never had are kept as a separate library design; unreadable files are never overwritten. See `docs/projects.md`.

### Pages and frames

- Page 1 has no node; its name and stage colour live in `metadata.pageOneName` / `metadata.stageColors` (`page.setName`, `page.setStage`).
- Added pages are open (`page_node(.., open: true)`); `createPage` makes bounded ones.
- Frames are free-positioned boxes from `FRAME_PRESET_GROUPS` (`sheet-model/src/frames.rs`).
- Layer moves go through `Document::plan_layer_move` (before / inside / after; refuses cycles).

---

## Coding Style

- Rust 2024, `#![forbid(unsafe_code)]` where present, no `unwrap` on fallible paths in app code; errors as values with messages that say what to do next.
- Match neighbouring code; keep crates acyclic (`sheet-model` imports no db, render or app code).
- Tests live in each crate's `tests.rs`; add one for new model or server behavior.
- Run `cargo test --workspace` before claiming done.

## Commits

Conventional Commits with scopes: `feat(native): …`, `fix(server): …`, `chore(…): …`.

## Where to Change What

| Goal | Start here |
|------|------------|
| Node types, document shape | `apps/native/crates/sheet-model/src/lib.rs` |
| Transactions, inverses | `apps/native/crates/sheet-model/src/ops.rs` |
| Git history, restore | `apps/native/crates/sheet-db/src/repository/history.rs`, `apps/native/apps/sheet/src/repository.rs` |
| Git merge driver | `apps/native/crates/sheet-db/src/repository/driver.rs`, `apps/native/crates/sheet-server/src/git.rs` |
| Pages, frames | `apps/native/crates/sheet-model/src/pages.rs`, `frames.rs` |
| Editor state and actions | `apps/native/apps/sheet/src/editor.rs` |
| Editor views | `apps/native/apps/sheet/src/editor_view.rs`, `panels.rs` |
| Settings | `apps/native/apps/sheet/src/settings.rs` |
| Changelog and What’s New | `apps/native/apps/sheet/releases/`, `apps/native/apps/sheet/src/whats_new.rs` |
| Interface languages | `apps/native/apps/sheet/src/i18n.rs` and `i18n/app/*.json` (wrap new UI text in `tr!` and add it to every catalog); the website's are in `apps/site/src/messages.ts` |
| MCP tools | `apps/native/crates/sheet-server/src/tools.rs` (+ `tools.json`) |
| Hand-off links | `apps/native/crates/sheet-server/src/handoff.rs` |
| Project folders, file sync | `apps/native/crates/sheet-db/src/repository/projects.rs`, `apps/native/apps/sheet/src/projects.rs` |
| Schema | `apps/native/crates/sheet-db/src/lib.rs` |
