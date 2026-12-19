<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/images/readme-banner-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/images/readme-banner.png" />
    <img src="./docs/images/readme-banner.png" alt="Sheet's design browser showing a grid of projects" />
  </picture>
</p>

<h1 align="center">Sheet</h1>

<p align="center">
  An open-source, local-first infinite-canvas design tool you can edit by hand or with an AI agent.
</p>

<p align="center">
  <a href="https://github.com/DeepanshuMishraa/sheet/releases/latest"><strong>Download</strong></a>
  ·
  <a href="./docs/README.md">Documentation</a>
  ·
  <a href="https://sheet.dipxsy.app">Website</a>
</p>

Sheet is a native desktop design app for macOS, Windows, and Linux built in Rust on [Rune](https://github.com/anomalyco/rune) — no webview, no Node runtime, no accounts, and no cloud backend. Designs are real web elements styled with authored CSS, stored locally in SQLite alongside a loopback [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server so humans and coding agents work on the same document through typed, undoable transactions.

> **Release vs. `main`:** The latest published binary release ([v1.2.0](https://github.com/DeepanshuMishraa/sheet/releases/tag/v1.2.0)) is from the earlier Tauri/TypeScript architecture. The native Rust + Rune desktop app and features added since `v1.2.0` — including Figma import, browser capture, JSX/TSX code components, interactive Play, Paper shaders, and signed macOS updates — currently live on `main` and are available by [running from source](#run-from-source) until the next tagged release. Existing `v1.2.0` SQLite databases open unchanged in the native app.

## What you can do

- **Design with real web layout and CSS.** Arrange frames, pages, text, vector paths, and nested boxes on an infinite canvas powered by a CSS cascade engine and [Taffy](https://github.com/DioxusLabs/taffy) layout (block, flexbox, grid, `calc()`, `@container` queries, CSS custom properties, and variable modes).
- **Build reusable components and sync with JSX/TSX.** Author components with props, variants, and slots; paste a named JSX or TSX function directly onto the canvas without executing JavaScript; or use an agent to import project components and review scoped code sync patches.
- **Test interactions and motion in Play.** Select any interactive layer or frame and launch **Play** (`⌘↩` on macOS) to exercise navigation flows, native controls, combined CSS states (`:hover`, `:focus`), `@container` resizes, and `transition`/`@keyframes` animations on the canvas — or open a live-refreshing loopback browser preview with side-by-side **Compare**.
- **Import existing designs and websites.** Paste layers from Figma, drop a local `.fig` file, import a Figma Design URL with a personal access token, import HTML, or capture live websites into editable layers with the Chrome extension or the `captureWebsite` MCP tool.
- **Use built-in icons, GPU shaders, and local assets.** Search 6,990 Hugeicons and 2,100 Lucide icons, drop in 19 live GPU Paper shaders, and manage per-design or shared image assets locally.
- **Review with comments, drafts, and version history.** Pin comments, regions, markup, and image attachments to the canvas, assign threads to an agent, review proposals in isolated drafts (`active → proposed → applied | closed`) with conflict-by-conflict merge, and save named version commits.
- **[Share a live, view-only link](docs/workflows.md#share-a-view-only-link).** Set up one address on your Cloudflare domain and share several designs from your desktop. See guests join under random names and revoke each link independently.
- **Export one-way or share a local hand-off link.** Export PNG, JPG, SVG, PDF, HTML, React (`.tsx`/`.jsx`) with CSS or Tailwind, or whole-document JSON — or generate a signed, expiring local hand-off link for external tools.

## Install

### Pre-built releases

On Apple silicon, install Sheet with Homebrew in one step. Sheet isn’t notarized by Apple. The cask verifies the DMG checksum and app signature, then removes quarantine from Sheet.app only.

```sh
brew install --cask deepanshumishraa/tap/sheet
```

Download the latest published installer from [GitHub Releases](https://github.com/DeepanshuMishraa/sheet/releases/latest):

| Platform | Published `v1.2.0` assets | Next native `vX.Y.Z` release artifacts |
| --- | --- | --- |
| **macOS (Apple Silicon)** | `Sheet-macos-arm64.dmg` (`Sheet_1.2.0_aarch64.dmg`) | `Sheet-macos-arm64.dmg` + signed updates (`sheet-macos.json`, `Sheet-macos-arm64.tar.zst`) |
| **Windows (x64)** | `Sheet-windows-x64.exe` (`Sheet_1.2.0_x64-setup.exe`) | `Sheet-windows-x64.zip` (`Sheet.exe` + `sheet-mcp.exe`) |
| **Linux (x64)** | `Sheet-linux-x64.AppImage`, `.deb` | `Sheet-linux-x64.tar.gz` (`sheet`, `sheet-mcp`, `install-desktop.sh`) |

- **macOS:** Requires macOS 13.0+ on Apple Silicon. Drag `Sheet.app` into a writable Applications folder (not the mounted DMG) so in-app updates work.
- **Linux:** From an extracted native `.tar.gz` release, run `./Sheet/install-desktop.sh` to register Sheet and its icons in your desktop app menu.

See [docs/installation.md](./docs/installation.md) for platform prerequisites, packaging scripts, signed macOS updates, and the optional website build.

## Run from source

### Prerequisites

- **Rust via [rustup](https://rustup.rs/):** `apps/native/rust-toolchain.toml` pins **Rust 1.99.1** (edition 2024) with `clippy` and `rustfmt`.
- **A GPU** supported by `wgpu` (Metal on macOS, Vulkan/DX12 on Windows, Vulkan on Linux).
- **Linux (Ubuntu/Debian) system libraries:**
  ```sh
  sudo apt-get update && sudo apt-get install -y \
    libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
    libxrandr-dev libxi-dev libvulkan-dev libfontconfig1-dev \
    libdbus-1-dev build-essential
  ```
- **Windows:** Visual Studio Build Tools with the C++ workload (standard Rust MSVC toolchain).

### Build and run the desktop app

```sh
git clone https://github.com/DeepanshuMishraa/sheet.git
cd sheet/apps/native
cargo run -p sheet
```

Launching `sheet` opens the desktop app and automatically starts the local MCP server on `http://127.0.0.1:4100/mcp`.

### Run the standalone MCP server (optional)

If you want agents to read or edit designs while the desktop window is closed, or if your MCP client spawns a stdio process:

```sh
cd apps/native
cargo run -p sheet-server --bin sheet-mcp            # Streamable HTTP on 127.0.0.1:4100
cargo run -p sheet-server --bin sheet-mcp -- --stdio # MCP over stdio
```

## Quick start: your first design

1. **Create a design.** Open Sheet and click **New design** from the Home grid (or press `⌘K` / `Ctrl+K` to search existing designs).
2. **Add a frame and layers.** Press **F** to place a frame from the device preset list (Phone, Tablet, Desktop, Slide, Smartwatch, Paper, Social media), then use **R** (Rectangle), **T** (Text), **P** (Pen), or the **Icons**, **Shaders**, and **Assets** tabs. Use the right-hand inspector for flex/grid layout, CSS rules, variables, and motion.
3. **Preview with Play.** Add a hover rule, animation, or prototype interaction, select the interactive layer or frame, and press **Play** (`⌘↩`) to test it on the canvas or in a live browser window. Press `Esc` to return to editing.
4. **Collaborate or export.** Press **C** to pin a review comment for a connected AI agent, or open **Export** to save PNG, JPG, SVG, PDF, HTML, React/Tailwind, or JSON.

## Connect an AI agent (MCP)

Open **Settings → Agents** in Sheet to configure any of the seven supported clients with one click (Sheet updates each client's user-level config atomically):

- **Claude Code**, **Codex**, **Cursor**, **VS Code**, **GitHub Copilot**, **OpenCode**, and **Antigravity**

For manual MCP configuration, point your client at the loopback Streamable HTTP endpoint:

```text
http://127.0.0.1:4100/mcp
```

Use **Install skill** in **Settings → Agents** to copy the bundled [Sheet Design Guide](./skills/sheet-design-guide/SKILL.md) into your local agent skill directories so agents follow Sheet's authoring, visual-verification, and draft-review workflows.

### Local data and privacy

Sheet stores everything locally on your computer — there is no Sheet cloud or telemetry. By default, your data lives at:

| OS | Database path |
| --- | --- |
| **macOS** | `~/Library/Application Support/Sheet/sheet.db` |
| **Windows** | `%APPDATA%\Sheet\sheet.db` |
| **Linux** | `${XDG_DATA_HOME:-~/.local/share}/sheet/sheet.db` |

Back up both `sheet.db` and the adjacent `assets/` directory (which stores content-addressed binary assets larger than 8 MiB). Use `SHEET_DATA_DIR=/path/to/dir` to isolate a separate database for testing or scripting. See [docs/mcp-and-agents.md](./docs/mcp-and-agents.md) for all environment variables, agent config paths, HTTP routes, and the 64 MCP tools.

## Documentation

| Guide | What it covers |
| --- | --- |
| [Documentation Index](./docs/README.md) | Map of every guide, benchmark, skill reference, and legal page |
| [Installation & Packaging](./docs/installation.md) | Releases vs. `main`, OS prerequisites, building, macOS DMG/updates, Linux desktop install, optional website |
| [Editor Workflows](./docs/workflows.md) | Canvas, CSS/Taffy layout, components & JSX/TSX sync, Play & motion, Figma/HTML import, comments, branches, exports, shortcuts |
| [MCP Server & Agents](./docs/mcp-and-agents.md) | HTTP & stdio MCP setup, all 7 agent configs, skill installation, tool catalog, data storage, environment variables |
| [Browser Capture](./docs/browser-capture.md) | Capture to Sheet Chrome extension (unpacked from source) and `captureWebsite` MCP tool |
| [Developer & Testing Guide](./docs/development.md) | Rust + Rune workspace, crate map, rendering & compositor notes, tests, headless snapshots, Play smoke replay |
| [Figma Acceptance Checks](./docs/figma-acceptance.md) | Optional Figma corpus compatibility, geometry, and rendered-thumbnail verification |
| [Performance & Benchmarks](./docs/performance.md) | Reproducing latency, Play hover, GPU shader, and concurrent MCP benchmarks |
| [Troubleshooting](./docs/troubleshooting.md) | Solutions for common build, update, MCP, agent config, Figma, capture, and export issues |
| [Attributions & Licenses](./docs/attributions.md) | MIT license and bundled third-party licenses (icons, fonts, shaders, vendored crates) |

## Repository layout

```text
apps/native/                Native Rust + Rune desktop app, 13 workspace crates, and sheet-mcp server
apps/site/                  Optional marketing website for sheet.dipxsy.app (Vite + React, Cloudflare Wrangler)
docs/                       User & developer documentation, README images, and legal pages
extensions/browser-capture/ Chrome extension ("Capture to Sheet") for importing live web pages
skills/sheet-design-guide/  Bundled agent skill installed by Sheet's Settings → Agents
```

The native desktop app (`apps/native`) does not depend on `apps/site`; the website is an optional standalone package.

## Troubleshooting

- **Play button does not appear:** Play only appears when the selected layer or frame contains interactive controls, prototype interactions, interactive CSS states, or playable animations.
- **Port `4100` already in use:** Set `SHEET_MCP_ADDR=127.0.0.1:<port>` before starting `sheet` or `sheet-mcp`, then repair agent configs from **Settings → Agents**.
- **`captureWebsite` cannot find Chrome:** Install Chrome/Chromium or set `SHEET_CHROME` to the browser executable path.
- **Linux compile errors:** Ensure the X11/Wayland/Vulkan/Fontconfig/D-Bus `-dev` packages listed under [Prerequisites](#prerequisites) are installed.

See [docs/troubleshooting.md](./docs/troubleshooting.md) for full diagnostics.

## License and legal

Sheet is released under the [MIT License](./LICENSE). Bundled third-party components, icon sets, fonts, and shaders carry their own licenses — see [docs/attributions.md](./docs/attributions.md).

Draft legal pages for the desktop app and website are in [Privacy Policy](./docs/legal/PRIVACY.md) and [Terms of Service](./docs/legal/TERMS.md).
