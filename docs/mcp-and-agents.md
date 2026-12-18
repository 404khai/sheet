# MCP Server, Agents & Local Data

Sheet runs a loopback [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server that shares the exact same SQLite database and transaction engine as the desktop editor. Multiple agents can read and edit designs concurrently while you watch live avatars, dithered working marks, and cursors update on the canvas.

## Starting the MCP server

- **Automatic (recommended):** Launching the Sheet desktop app automatically starts the Streamable HTTP MCP server at `http://127.0.0.1:4100/mcp`.
- **Standalone HTTP (desktop window closed):**
  ```sh
  cd apps/native
  cargo run -p sheet-server --bin sheet-mcp
  ```
- **Stdio transport (for clients that spawn a subprocess):**
  ```sh
  cd apps/native
  cargo run -p sheet-server --bin sheet-mcp -- --stdio
  ```
  In packaged releases, invoke the bundled `sheet-mcp` binary directly (`sheet-mcp --stdio`).

## Connecting supported agents

Open **Settings → Agents** in Sheet to inspect, connect, or repair configurations for all seven supported clients. Sheet writes each config file atomically (write temp file beside target, preserve permissions, rename) and refuses to overwrite unreadable configs or symlinks.

| Agent | User-level config file | Format & key written |
| --- | --- | --- |
| **Claude Code** | `~/.claude.json` | JSON `mcpServers.sheet` (`{ "type": "http", "url": "http://127.0.0.1:4100/mcp" }`) |
| **Codex** | `~/.codex/config.toml` | TOML `[mcp_servers.sheet]` (`url = "http://127.0.0.1:4100/mcp"`) |
| **Cursor** | `~/.cursor/mcp.json` | JSON `mcpServers.sheet` (`{ "url": "http://127.0.0.1:4100/mcp" }`) |
| **VS Code** | macOS: `~/Library/Application Support/Code/User/mcp.json`<br>Windows: `%APPDATA%\Code\User\mcp.json`<br>Linux: `~/.config/Code/User/mcp.json` | JSON `servers.sheet` (`{ "type": "http", "url": "http://127.0.0.1:4100/mcp" }`) |
| **GitHub Copilot** | Same VS Code user `mcp.json` path above | JSON `servers.sheet` (`{ "type": "http", "url": "http://127.0.0.1:4100/mcp" }`) |
| **OpenCode** | `~/.config/opencode/opencode.json` | JSON `mcp.sheet` (`{ "type": "remote", "url": "http://127.0.0.1:4100/mcp", "enabled": true }`) |
| **Antigravity** | `~/.gemini/antigravity/mcp_config.json` | JSON `mcpServers.sheet` (`{ "serverUrl": "http://127.0.0.1:4100/mcp" }`) |

Restart your agent or refresh its MCP tools after connecting or changing the server port.

### Installing the Sheet Design Guide skill

Connecting the MCP server and installing the design skill are separate steps. Click **Install skill** in **Settings → Agents** to copy [skills/sheet-design-guide](../skills/sheet-design-guide/SKILL.md) (including its `references/` docs and `mcp-tools.json` schema snapshot) into:

- `~/.agents/skills/sheet-design-guide` (shared folder for Codex, OpenCode, Copilot, Cursor)
- Tool-specific folders that already exist on your machine: `~/.claude/skills`, `~/.cursor/skills`, `~/.codex/skills`, `~/.config/opencode/skills`, `~/.copilot/skills`, and `~/.gemini/antigravity/skills`

If any managed guide file was modified locally, Sheet shows the changed paths and backs them up outside skill discovery before updating.

## MCP tool catalog (61 tools)

The live server's `tools/list` response (backed by [apps/native/crates/sheet-server/src/tools.json](../apps/native/crates/sheet-server/src/tools.json)) provides the authoritative JSON Schema for every tool. See [skills/sheet-design-guide/references/mcp-tools.md](../skills/sheet-design-guide/references/mcp-tools.md) for argument tables and usage patterns.

| Category | Tools |
| --- | --- |
| **Designs & orientation** | `listDesigns`, `createDesign`, `renameDesign`, `deleteDesign`, `getSelection`, `getTreeSummary`, `getWebDocument`, `getWebHTML`, `getWebCSS`, `getComputedStyles` |
| **Pages, frames & editing** | `listPages`, `createPage`, `listFramePresets`, `createFrame`, `writeHtml`, `setText`, `applyWebTransaction`, `captureWebsite` |
| **Variables & prototypes** | `listVariables`, `setVariables`, `setInteractions`, `getPlayState` |
| **Components & code sync** | `listComponents`, `getComponent`, `importComponent`, `linkComponentUsage`, `previewComponentSync`, `confirmComponentSync`, `resetInstance` |
| **Icons, shaders & assets** | `searchIcons`, `insertIcon`, `insertSvg`, `styleIcon`, `listShaders`, `insertShader`, `styleShader`, `listAssets` |
| **Versions & branches** | `listVersions`, `commitVersion`, `listBranches`, `createBranch`, `proposeBranch`, `reopenBranch`, `compareBranch`, `applyBranch`, `closeBranch` |
| **Comments & multi-agent** | `listComments`, `waitForComments`, `getCommentContext`, `createComment`, `replyToComment`, `editCommentMessage`, `reactToComment`, `claimComment`, `proposeFix`, `resolveComment`, `listAgents`, `finishWork` |
| **Screenshots & exports** | `getWebScreenshot`, `exportDesign`, `exportCode` |

### Concurrency and safety invariants

- **Compare-and-swap revisions:** Mutations check `expectedRevision` and log transactions idempotently in `canvas_transaction`, so concurrent agents never silently overwrite each other.
- **Destructive actions:** Destructive MCP calls (such as `deleteDesign`) require explicit confirmation (`confirmed: true`).
- **Live presence:** Active MCP sessions appear as agent avatars and live cursors in Sheet; tool results inform each agent when another agent is editing the same design. Call `finishWork` when done.

## Local HTTP endpoints

The local server binds to loopback (`127.0.0.1:4100` by default) and answers:

| Method & Route | Purpose |
| --- | --- |
| `GET /ready` | Health check returning `{"ready": true}` |
| `POST /mcp` / `DELETE /mcp` | Streamable HTTP MCP JSON-RPC requests and session teardown (`GET /mcp` returns `405`) |
| `GET /api/asset/:id` | Serves a stored image/media asset |
| `GET /api/handoff/:token` | Serves a signed, expiring hand-off bundle (and `/api/handoff/:token/asset/:id`) |
| `GET /api/play/:token` | Serves the signed live browser Play shell, rendered frame HTML, assets, and native Compare captures |
| `POST /api/capture` | Receives page captures from the [Capture to Sheet](./browser-capture.md) Chrome extension |

The server rejects non-loopback origins and never exposes your designs to the network unless you explicitly bind or forward it yourself. Do not expose the local server publicly.

## Local data storage and backups

Everything Sheet saves lives in your OS application-data folder:

| OS | Default directory |
| --- | --- |
| **macOS** | `~/Library/Application Support/Sheet/` |
| **Windows** | `%APPDATA%\Sheet\` |
| **Linux** | `${XDG_DATA_HOME:-~/.local/share}/sheet/` |

### Files in the data directory

- `sheet.db` — SQLite database holding designs, drafts, version history, canvas transactions, comments, inline assets (≤ 8 MiB), and layer/view state.
- `assets/` — Content-addressed (SHA-256) files for binary assets larger than 8 MiB (up to 1 GiB each). **Always back up both `sheet.db` and `assets/` together.**
- `settings.json` — UI preferences (theme, accent, interface size, vibrancy, shared assets, onboarding state).
- `handoff.key` — Random 32-byte local secret created on demand to sign hand-off and browser Play tokens.
- `thumbnails*` — Cached Home grid thumbnails (safe to regenerate).

Never write to `sheet.db` directly from external scripts while Sheet or `sheet-mcp` is running; use MCP tools or work on a copy pointed to by `SHEET_DATA_DIR`.

## Environment variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `SHEET_DATA_DIR` | OS app-data folder | Points `sheet` and `sheet-mcp` at an alternate folder containing `sheet.db` and `assets/` |
| `SHEET_SQLITE_PATH` | `<data_dir>/sheet.db` | Overrides the SQLite file path directly (must be a file path for HTTP workers) |
| `SHEET_MCP_ADDR` | `127.0.0.1:4100` | Loopback `host:port` for the local HTTP server (browser Play requires `127.0.0.1`) |
| `SHEET_HANDOFF_SECRET` | `<data_dir>/handoff.key` | Overrides the signing secret (at least 16 bytes) for hand-off and browser Play tokens |
| `SHEET_CHROME` | Auto-detected Chrome/Chromium | Path to a Chromium executable for `captureWebsite` |
| `FIGMA_TOKEN` | *(unset)* | Fallback Figma personal access token (`file_content:read`) used when the Import Figma Link token field is left blank |
