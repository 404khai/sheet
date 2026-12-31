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

Sheet is a native desktop design app for macOS, Windows, and Linux built in Rust on [Rune](https://github.com/anomalyco/rune) — no webview, no Node runtime, no accounts, and no cloud storage required. Designs are real web elements styled with authored CSS, stored locally in SQLite alongside a loopback [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server so humans and coding agents work on the same document through typed, undoable transactions.

## What you can do

- **Design with real web layout and CSS.** Arrange frames, pages, text, vector paths, and nested boxes on an infinite canvas powered by a CSS cascade engine and [Taffy](https://github.com/DioxusLabs/taffy) layout (block, flexbox, grid, `calc()`, `min()`, `max()`, `clamp()`, `@container` queries, CSS custom properties, and variable modes).
- **Build reusable components and sync with JSX/TSX.** Author components with props, variants, and slots; paste a named JSX or TSX function directly onto the canvas without executing JavaScript; or use an agent to import project components and review scoped code sync patches.
- **Try designs on the canvas.** Playable designs open in **Live**. Click controls in any frame, scroll lists and type into fields while comparing screens side by side. Use the expand arrows to focus one frame or open a browser comparison. Switch to **Design** to edit layers.
- **Import existing designs and websites.** Choose [Import](./docs/images/home-import.png) on Home for Figma, Paper, Sketch or Penpot. Paste a public Paper link or a Figma Design URL with a personal access token, or choose a local `.fig`, `.sketch` or `.penpot` file. You can also paste layers from Paper or Figma, import HTML, or capture websites as editable layers with the Chrome extension or the `captureWebsite` MCP tool.
- **Browse components.** Search your design and component libraries together in the **Components** tab. Start with shadcn/ui or add a library from the directory or a registry link.
- **Build [Three.js scenes](./docs/mcp-and-agents.md#build-a-threejs-scene).** Have an agent write a scene, arrange it on the canvas, then drag to orbit and scroll to zoom in **Live**. Export it as an editable TypeScript module.
- **Use built-in icons, GPU shaders, and local assets.** Search 6,990 Hugeicons, 2,100 Lucide and 1,512 Phosphor icons (in all six weights), drop in 30 live GPU Paper shaders, and manage per-design or shared image assets locally.
- **Review with comments.** Pin comments, regions, markup, and image attachments to the canvas and assign threads to an agent, which fixes the design and resolves them.
- **[Version designs with Git](./docs/git.md).** Open your project folder and Sheet keeps each design in `designs/` as readable files, always in sync. Commit them with your code, see and restore those commits in History, and compare changed frames in a pull request.
- **[Use Sheet in a browser](docs/workflows.md#open-sheet-in-a-browser).** Pair [web.usesheet.xyz](https://web.usesheet.xyz) with a one-time code for seven days. Agent and browser edits stay live after you close Sheet's window. Turn on cloud sync for that code to keep working while the computer is off. Public links need the computer on.
- **Export one-way or share a local hand-off link.** Export PNG, JPG, WebP, SVG, PDF, HTML or whole-document JSON — or generate a signed, expiring local hand-off link for external tools. Agents can also export React (`.tsx`/`.jsx`) and Tailwind.
- **[Export mobile screens to Expo](./docs/workflows.md#expo-and-react-native).** Select a phone or tablet frame, then use **Export → Code → Expo** to save a React Native project or copy editable TSX.

## Install

### Pre-built releases

On Apple silicon, install Sheet with Homebrew in one step.

```sh
brew install --cask deepanshumishraa/tap/sheet
```

Or download Sheet from [GitHub Releases](https://github.com/DeepanshuMishraa/sheet/releases/latest).

| Platform | Release artifacts |
| --- | --- |
| **macOS (Apple Silicon)** | `Sheet.dmg` |
| **macOS (Intel)** | `Sheet-macos-x64.dmg` |
| **Windows (x64)** | `Sheet-windows-x64.zip` (`Sheet.exe` + `sheet-mcp.exe`) |
| **Linux (x64)** | `Sheet-linux-x64.AppImage` |

- **macOS:** Requires macOS 13.0+. Drag `Sheet.app` into a writable Applications folder (not the mounted DMG).
- **Linux** users can run `chmod +x Sheet-linux-x64.AppImage` once, then open the AppImage. Run `./Sheet-linux-x64.AppImage --install-desktop` to add Sheet to the app menu. For v1.8.0, extract the archive and run `Sheet/sheet`.
- **Signed updates** replace the AppImage in place on Linux. Keep it in a writable folder. On Windows, an update replaces the entire extracted `Sheet` folder, so keep other files outside it.

See [docs/installation.md](./docs/installation.md) for platform prerequisites, packaging scripts, signed in-app updates, and the optional website build.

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

This starts [Sheet Dev](./docs/development.md#sheet-dev) with its own library and MCP server at `http://127.0.0.1:4101/mcp`. Installed releases use port `4100`.

### Run the standalone MCP server (optional)

If you want agents to read or edit designs while the desktop window is closed, or if your MCP client spawns a stdio process:

```sh
cd apps/native
cargo run -p sheet-server --bin sheet-mcp            # Sheet Dev on 127.0.0.1:4101
cargo run -p sheet-server --bin sheet-mcp -- --stdio # MCP over stdio
```

## Quick start: your first design

1. **Create a design.** Open Sheet and click **New design** from the Home grid (or press `⌘K` / `Ctrl+K` to search existing designs).
2. **Add a frame and layers.** Press **F** to place a frame from the device preset list (Phone, Tablet, Desktop, Slide, Smartwatch, Paper, Social media), then use **R** (Rectangle), **T** (Text), **P** (Pen), or the **Icons**, **Shaders**, and **Assets** tabs. Use the right-hand inspector for flex/grid layout, CSS rules, variables, and motion.
3. **Try the interaction.** Add a hover rule, animation or prototype interaction and switch to **Live**. Click the frame to use it in place. The expand arrows above it open a focused preview (`⌘↩` on macOS, `Ctrl+Enter` on Windows and Linux). Press `Esc` to return to the canvas.
4. **Collaborate or export.** Press **C** to pin a review comment for a connected AI agent, or open **Export** to save PNG, JPG, WebP, SVG, PDF, HTML, or JSON.

## Connect an AI agent (MCP)

To [chat inside the desktop app](./docs/mcp-and-agents.md#chat-in-sheet), choose **Settings → Agents → Workspace → Canvas + Chat**. The default **Canvas** layout keeps your current external workflow. Both layouts accept edits from external agents.

Open **Settings → Agents** and [choose a transport](./docs/mcp-and-agents.md#connecting-supported-agents). **HTTP endpoint** (default) shares one server. **Allow Sheet MCP to run in the background** is on by default. Turn it off to stop the server when you quit Sheet and prevent it from starting at login. **Stdio** lets each agent start the bundled `sheet-mcp --stdio` on demand either way.

Click **Set up** beside Claude Code, Codex, Grok Build, VS Code, GitHub Copilot, OpenCode, Antigravity, Pi, or Prime Agent. To change an existing connection, click **Use stdio** or **Use HTTP**, then restart the agent.

For manual setup, use `http://127.0.0.1:4100/mcp` for HTTP. For stdio, copy the executable path from **Settings → Agents → Stdio** and pass `--stdio` as a separate argument. See the [client-specific settings](./docs/mcp-and-agents.md#configuration-files).

Use **Install skill** in **Settings → Agents** to copy the bundled [Sheet Design Guide](./skills/sheet-design-guide/SKILL.md) into your local agent skill directories so agents follow Sheet's authoring, visual-verification, and review workflows.

## Agent & native benchmarks

Measured with Claude Code (`claude-opus-5-5`, medium effort, built-in tools disabled, stdio `sheet-mcp` against a fresh SQLite catalog) on Apple M4 (16 GB, macOS 27.0, Node v26.13.1, CLI 2.1.353):

| Scenario | Time | Total tokens | Tool calls | Errors |
| --- | ---: | ---: | ---: | ---: |
| **Signal** (1200×800 desktop app, 1-pass / with polish) | **62.0s** / **62.9s** | **78,316** / **110,767** | 2 / 3 | 0 |
| **Ledger** (iPhone 18 Pro mobile screen) | **40.4s** | **96,578** | 3 | 0 |
| **Meridian** (1440×900 editorial landing page) | — *(parallel run)* | **134,151** | 3 | 0 |

On the same Apple M4 machine, Sheet's native Rune pipeline prepares 6,960 nodes in **5.10 ms** (median), runs active 120 Hz Play at **4.14 ms** CPU p95, and idles below **0.02% CPU**. See [docs/performance.md](./docs/performance.md) and [benchmark/README.md](./benchmark/README.md) for full methodology and reproduction steps.

### Local data and privacy

Sheet stores your library locally on your computer. [Optional browser sync](docs/legal/PRIVACY.md) also stores temporary copies on Cloudflare. Installed releases use these default paths.

| OS | Database path |
| --- | --- |
| **macOS** | `~/Library/Application Support/Sheet/sheet.db` |
| **Windows** | `%APPDATA%\Sheet\sheet.db` |
| **Linux** | `${XDG_DATA_HOME:-~/.local/share}/sheet/sheet.db` |

Back up both `sheet.db` and the adjacent `assets/` directory (which stores content-addressed binary assets larger than 8 MiB). Use `SHEET_DATA_DIR=/path/to/dir` to isolate a separate database for testing or scripting. See [docs/mcp-and-agents.md](./docs/mcp-and-agents.md) for all environment variables, agent config paths, HTTP routes, and the 72 MCP tools.

## Documentation

| Guide | What it covers |
| --- | --- |
| [Documentation Index](./docs/README.md) | Map of every guide, benchmark, skill reference, and legal page |
| [Installation & Packaging](./docs/installation.md) | OS prerequisites, building from source, macOS DMG/updates, Linux desktop install, optional website |
| [Editor Workflows](./docs/workflows.md) | Canvas, CSS/Taffy layout, components & JSX/TSX sync, Play & motion, design and HTML imports, comments, history, exports, shortcuts |
| [MCP Server & Agents](./docs/mcp-and-agents.md) | HTTP & stdio MCP setup, all nine agent configs, skill installation, tool catalog, data storage, environment variables |
| [Browser Capture](./docs/browser-capture.md) | [Sheet Web Capture](https://chromewebstore.google.com/detail/sheet-web-capture/icmnokbonindkmpchfhdepkjoeahejjh) Chrome extension and `captureWebsite` MCP tool |
| [Developer & Testing Guide](./docs/development.md) | Rust + Rune workspace, crate map, rendering & compositor notes, tests, headless snapshots, Play smoke replay |
| [Figma Acceptance Checks](./docs/figma-acceptance.md) | Optional Figma corpus compatibility, geometry, and rendered-thumbnail verification |
| [Performance & Benchmarks](./docs/performance.md) | Agent design benchmarks (speed, tokens, environment) plus native Rune latency, Play, and MCP load suites |
| [Troubleshooting](./docs/troubleshooting.md) | Solutions for common build, update, MCP, agent config, Figma, capture, and export issues |
| [Attributions & Licenses](./docs/attributions.md) | MIT license and bundled third-party licenses (icons, fonts, shaders, vendored crates) |

## Repository layout

```text
apps/native/                Native Rust + Rune desktop app, workspace crates, and sheet-mcp server
apps/site/                  Optional marketing website for sheet.dipxsy.app (Vite + React, Cloudflare Wrangler)
benchmark/                  Isolated Signal MCP agent benchmark runner (timing, tokens, review)
docs/                       User & developer documentation, README images, and legal pages
extensions/browser-capture/ Chrome extension ("Sheet Web Capture") for importing live web pages
skills/sheet-design-guide/  Bundled agent skill installed by Sheet's Settings → Agents
```

The native desktop app (`apps/native`) does not depend on `apps/site`; the website is an optional standalone package.

## Troubleshooting

- **Missing Design / Live switch?** It appears on pages with a working interaction, such as a checkbox, a link, a scrollable list or a CSS hover state. [Check what makes a frame playable.](./docs/troubleshooting.md#i-cant-find-live-or-maximize-a-frame)
- **Port `4100` already in use:** Set `SHEET_MCP_ADDR=127.0.0.1:<port>` before starting `sheet` or `sheet-mcp`, then repair agent configs from **Settings → Agents**.
- **`captureWebsite` cannot find Chrome:** Install Chrome/Chromium or set `SHEET_CHROME` to the browser executable path.
- **Linux compile errors:** Ensure the X11/Wayland/Vulkan/Fontconfig/D-Bus `-dev` packages listed under [Prerequisites](#prerequisites) are installed.

See [docs/troubleshooting.md](./docs/troubleshooting.md) for full diagnostics.

## License and legal

Sheet is released under the [MIT License](./LICENSE). Bundled third-party components, icon sets, fonts, and shaders carry their own licenses — see [docs/attributions.md](./docs/attributions.md).

Draft legal pages for the desktop app and website are in [Privacy Policy](./docs/legal/PRIVACY.md) and [Terms of Service](./docs/legal/TERMS.md).
