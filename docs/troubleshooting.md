# Troubleshooting

Solutions to common build, runtime, MCP, import, and export issues in Sheet.

## Building from source

### Missing system libraries on Linux

Compilation or linking fails with missing `xkbcommon`, `wayland`, `x11`, `vulkan`, `fontconfig`, or `dbus` symbols.

Install the required Ubuntu/Debian development headers (see [.github/actions/setup-native/action.yml](../.github/actions/setup-native/action.yml)):

```sh
sudo apt-get update && sudo apt-get install -y \
  libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
  libxrandr-dev libxi-dev libvulkan-dev libfontconfig1-dev \
  libdbus-1-dev build-essential
```

### Wrong Rust version or edition errors

Sheet uses **Rust 2024** and pins toolchain `1.99.1` in [apps/native/rust-toolchain.toml](../apps/native/rust-toolchain.toml). Run Cargo commands from inside `apps/native` with [rustup](https://rustup.rs/) installed so the pinned toolchain is selected automatically.

## In-app updates

### The update card says "Download" instead of "Update now"

Sheet installs updates itself only in release builds that it can safely replace:

- **macOS:** Drag `Sheet.app` into `/Applications` (or `~/Applications`) and relaunch it from there, not from the mounted `.dmg`.
- **Linux AppImage** users should keep the file in a folder they own and can write to, then relaunch it.
- **Windows and older Linux folder installations** need a writable release folder containing only Sheet’s own files. Move any other files out of it, then relaunch Sheet.
- **Sheet 1.0.4 and earlier** on Intel Macs, Windows and Linux: download the latest release once. Later updates install in the app.

## Play and editor UI

### I can’t find Live or maximize a frame

The **Design / Live** switch appears when the current page has a working control, link, scrollable area, prototype interaction, CSS state change or animation. A disabled input, a button with no action and a transition without a state change have nothing to run.

In **Live**, click the frame to show the expand arrows above its top-right corner. In **Design**, select one interactive layer or frame. Use the arrows or press `⌘↩` (`Ctrl+Enter` on Windows and Linux) to maximize it. Press `Esc` to return.

### Browser Play says it requires `127.0.0.1`

Browser Play requires Sheet's loopback HTTP server on `127.0.0.1`. If you overrode `SHEET_MCP_ADDR`, make sure it uses `127.0.0.1:<port>`.

## MCP server and agents

### "Sheet's MCP server is offline" or port `4100` is already in use

Another process (such as an already-running `sheet` or standalone `sheet-mcp`) is bound to `127.0.0.1:4100`. Sheet's own [background server](./mcp-and-agents.md#when-sheet-is-closed) gives the port up when the app opens.

- Check if Sheet's server is already answering: `curl http://127.0.0.1:4100/ready` (returns `{"ready":true}`).
- To run on another port, set `SHEET_MCP_ADDR=127.0.0.1:4102` before launching `sheet` or `sheet-mcp`, then open **Settings → Agents** and click **Repair** next to your agent so its config points at the new URL.

### Agent edits the installed app instead of Sheet Dev

In Sheet Dev, open **Settings → Agents** and click **Set up** beside the agent. Restart the agent and ask it to use `sheet-dev`. The [two connections](./mcp-and-agents.md#connecting-supported-agents) have separate libraries and default HTTP ports (`4101` for Sheet Dev and `4100` for Sheet).

### Agent setup needs attention

Open **Settings → Agents** and select the transport you want to use.

- **Stdio unavailable** means Sheet couldn't find a usable `sheet-mcp` beside the app. Install the complete package, move it off the disk image on macOS, and click **Check configuration**. For a source build, run `cargo build -p sheet -p sheet-server` from `apps/native`.
- **Use stdio** or **Use HTTP** switches that agent from the other transport. If you see `ECONNREFUSED` after quitting Sheet, choose **Stdio**, apply it to that agent and restart the agent.
- **Repair** updates an old URL or executable path and enables a disabled entry. Restart the agent after repairing it.
- **Check config** means Sheet left the [agent file](./mcp-and-agents.md#configuration-files) untouched. Check the syntax and the `sheet` entry (or `sheet-dev` in Sheet Dev). A custom command or settings specific to the old transport, such as headers or environment variables, may require a manual edit.
- Sheet refuses to overwrite symlinked files. Update the symlink's target file manually.

### Agent is connected but doesn't follow Sheet design workflows

Connecting the MCP server and installing the skill are separate steps. Click **Install skill** in **Settings → Agents**, then start a fresh agent session so it picks up `sheet-design-guide`.

### HTTP server refuses an in-memory database

Standalone HTTP workers require a real SQLite file on disk. Set `SHEET_DATA_DIR` or `SHEET_SQLITE_PATH` to a writable file path, or pass `--stdio` for stdio mode.

## Imports and browser capture

### An older design exceeds 128 nested elements

Sheet won't render a tree deeper than 128 elements, counting frames, page elements and expanded components. It leaves the stored design unchanged. Back up the [library and assets](mcp-and-agents.md#local-data-storage-and-backups) before repairing it.

1. Call `context` with `{"op":"listDesigns"}`. Omit `name` to skip the outline that failed. Use the matching entry's `id` as `designId`. Call `inspect` with `op:"getWebDocument"`, `designId`, and `fields:["roots","nodes"]` to read the flat `parentId` links and revision without rendering.
2. Call `edit` with `op:"applyWebTransaction"`, `designId`, that `expectedRevision`, `dryRun:true` and a `transaction`. Include only `node.move` operations, for example `{"type":"node.move","id":"deep-section","parentId":"frame","order":2}`. Use actual IDs and move enough subtrees to bring every branch within the limit in one transaction.
3. When `valid` and `fresh` are both true, repeat the same transaction without `dryRun`. Reopen the design and check its layout. Moving a subtree can change inherited styles and positioning.

For a project whose files can't be imported, correct the `parentId` links in the affected `designs/<name>/frames/*.json` file in Git, keeping each layer under its frame, then reopen the project.

### `captureWebsite` can't start Chrome or find `DevToolsActivePort`

Install Google Chrome or Chromium, or export `SHEET_CHROME=/path/to/chrome` before launching Sheet or `sheet-mcp`.

On Linux, Snap Chromium uses a private `/tmp`. Sheet creates its disposable profile under `~/snap/chromium/common` for the Snap launcher and Ubuntu's `chromium-browser` wrapper. If the startup error mentions AppArmor, access denied or a missing `DevToolsActivePort`, try `SHEET_CHROME=/usr/bin/google-chrome-stable` with a non-Snap installation. Keep the browser sandbox enabled. The extension can also capture an already-open tab without launching another browser.

### The Chrome extension connects but Sheet refuses the capture

Sheet 1.0.3 and earlier refuse captures from the Chrome Web Store build with **Use the Sheet Chrome extension**. Update Sheet, then capture again.

Newer versions accept the Web Store build and source builds that keep `key` in `manifest.json`. If Sheet still reports an unrecognized extension, reinstall it from the [store listing](https://chromewebstore.google.com/detail/sheet-web-capture/icmnokbonindkmpchfhdepkjoeahejjh) or rebuild it from [source](../extensions/browser-capture/README.md).

### Chrome cannot load the extension because of `_metadata`

Chrome reserves names that start with `_`. Packages downloaded from the Chrome Web Store contain a `_metadata` folder, so an extracted copy triggers this warning when loaded with **Load unpacked**. An extracted copy also gets a different extension ID, which Sheet refuses.

Remove that copy in `chrome://extensions`, then use **Add to Chrome** on the store listing. For a source build, run `npm run build`, which recreates `dist` from scratch, then load or reload `dist`.

### The Chrome extension reminder disappeared

Open **Settings → About** and click **Install** beside **Sheet Web Capture for Chrome**. The link stays there after you dismiss the reminder. If it opens in another browser, open the [store listing](https://chromewebstore.google.com/detail/sheet-web-capture/icmnokbonindkmpchfhdepkjoeahejjh) in Chrome.

### Figma clipboard paste is missing image fills

Figma's clipboard payload does not always include embedded image fill bytes. Export a local `.fig` file from Figma and drop it onto Sheet, or use **File → Import Figma Link…** with a Figma personal access token (`file_content:read` scope) or `FIGMA_TOKEN`.

## Assets, exports, and data isolation

### Export fails because a local image is missing

HTML and React exports embed local images and stop if an asset file is missing. If you moved or restored `sheet.db` from a backup, make sure you also copied the adjacent `assets/` directory (which stores assets larger than 8 MiB).

### Testing or scripting without touching personal designs

Set `SHEET_DATA_DIR` to a temporary directory before running `sheet` or `sheet-mcp`:

```sh
tmp=$(mktemp -d)
SHEET_DATA_DIR="$tmp" cargo run -p sheet
```

## Reporting a bug

Use **Help → Report a Bug…** in Sheet or open an issue at [github.com/DeepanshuMishraa/sheet/issues/new](https://github.com/DeepanshuMishraa/sheet/issues/new) with your OS, whether you are running a release binary or building from `main` (include `git rev-parse --short HEAD`), and reproduction steps.
