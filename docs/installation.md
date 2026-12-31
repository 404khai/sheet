# Installation & Packaging

This guide covers installing pre-built Sheet releases, building the native Rust desktop app from source, packaging release artifacts, signed in-app updates, and running the optional website.

## Supported platforms and artifacts

The release workflow ([.github/workflows/release.yml](../.github/workflows/release.yml)) builds native binaries when a `vX.Y.Z` tag is pushed:

| Platform | Target | Native release artifact | Notes |
| --- | --- | --- | --- |
| **macOS** | Apple Silicon (`arm64`) | `Sheet.dmg`, `Sheet-macos-arm64.tar.zst`, `sheet-macos.json`, `Sheet_aarch64.app.tar.gz`, `latest.json` | Requires macOS 13.0+. Run `Sheet.app` from a writable Applications folder, not the mounted DMG. |
| **macOS** | Intel (`x64`) | `Sheet-macos-x64.dmg`, `Sheet-macos-x64.tar.zst`, `sheet-macos-x64.json` | Requires macOS 13.0+. No Homebrew cask. |
| **Windows** | x64 | `Sheet-windows-x64.zip`, `Sheet-windows-x64.tar.zst`, `sheet-windows-x64.json` | The zip contains `Sheet.exe`, `sheet-mcp.exe`, and license files. |
| **Linux** | x64 (built on Ubuntu 22.04) | `Sheet-linux-x64.AppImage`, `Sheet-linux-x64.tar.zst`, `sheet-linux-x64.json` | Download the AppImage. The updater uses the `.tar.zst` for existing folder installations. |

The Sheet `LICENSE`, `LICENSE-paper-shaders`, and `licenses/` directory are under `usr/` inside the Linux AppImage, next to the binaries on Windows, and in `Sheet.app/Contents/Resources/` on macOS. Keep these [notices](./attributions.md) with the application.

### Installing on macOS

On Apple silicon, run this command to install the latest published build.

```sh
brew install --cask deepanshumishraa/tap/sheet
```

The [Homebrew cask](https://github.com/DeepanshuMishraa/homebrew-tap/blob/main/Casks/sheet.rb) checks the DMG checksum and app signature.

For a manual install, drag Sheet into Applications and open it there. Releases through 1.7.2 used ad hoc signatures. If macOS blocks a download, check the release and follow [Apple’s security guidance](https://support.apple.com/en-us/102445).

### Running on Windows

Extract `Sheet-windows-x64.zip` and open `Sheet.exe`. It needs no other runtime. If Sheet has to close, it shows the reason and saves it to `%APPDATA%\Sheet\crash.log`. Attach that file to a bug report.

Keep the extracted `Sheet` folder to itself. In-app updates replace the whole folder, so Sheet offers a download instead when it finds other files there.

### Running on Linux

Sheet v1.8.0 still ships as an archive. Extract it and run `Sheet/sheet`. Run `Sheet/install-desktop.sh` to add it to your app menu.

Save the AppImage where you want to keep it. Allow execution in its file properties and open it, or run these commands in that folder.

```sh
chmod +x Sheet-linux-x64.AppImage
./Sheet-linux-x64.AppImage
```

To add Sheet to your app menu, run `./Sheet-linux-x64.AppImage --install-desktop`. This installs the `design.sheet` desktop entry and icons under `${XDG_DATA_HOME:-~/.local/share}`. Repeat the command if you move the AppImage.

If FUSE is unavailable, run `./Sheet-linux-x64.AppImage --appimage-extract-and-run`. On X11, Sheet also needs `libxkbcommon-x11.so.0`. On Debian and Ubuntu, run `sudo apt-get install libxkbcommon-x11-0` if it is missing.

## Building from source

### Prerequisites

1. **Rust toolchain:** Install [rustup](https://rustup.rs/). The workspace pins **Rust 1.99.1** (edition 2024) with `clippy` and `rustfmt` in [apps/native/rust-toolchain.toml](../apps/native/rust-toolchain.toml). Running `cargo` inside `apps/native` activates the pinned toolchain automatically.
2. **GPU driver:** Any GPU supported by `wgpu` (Metal on macOS, Vulkan or DX12 on Windows, Vulkan on Linux).
3. **Platform libraries:**
   - **macOS:** Xcode Command Line Tools (`xcode-select --install`).
   - **Windows:** Visual Studio Build Tools with the **Desktop development with C++** workload (MSVC linker and Windows SDK).
   - **Linux (Ubuntu/Debian):**
     ```sh
     sudo apt-get update && sudo apt-get install -y \
       libxkbcommon-dev libxkbcommon-x11-0 libwayland-dev libx11-dev libxcursor-dev \
       libxrandr-dev libxi-dev libvulkan-dev libfontconfig1-dev \
       libdbus-1-dev build-essential
     ```

### Running in development

```sh
cd apps/native
cargo run -p sheet
```

This opens [Sheet Dev](./development.md#sheet-dev) with its own library and MCP server on port 4101. The dev profile uses `opt-level = 1` (and dependencies at `opt-level = 2`) so per-frame CSS cascade, layout, and rendering stay responsive during development.

### Standalone MCP server

To run the local MCP server without opening the desktop window:

```sh
cd apps/native
cargo run -p sheet-server --bin sheet-mcp            # Sheet Dev on 127.0.0.1:4101
cargo run -p sheet-server --bin sheet-mcp -- --stdio # MCP over stdio
```

### Release builds and packaging

Build optimized release binaries for both the desktop app and the standalone MCP server:

```sh
cd apps/native
cargo build --locked --release -p sheet -p sheet-mcp-launcher -p sheet-server
```

On Linux x64, install `curl`, `squashfs-tools` and `desktop-file-utils`. From `apps/native`, create the folder for existing installations and bundle its binaries into an AppImage.

```sh
scripts/package-linux.sh target/release target/bundle/Sheet
scripts/bundle-appimage.sh target/bundle/Sheet target/bundle/Sheet-linux-x64.AppImage
```

The bundler downloads the [AppImage runtime](https://github.com/AppImage/type2-runtime/releases/tag/20251108), verifies its SHA-256, validates the desktop entry and launches the finished image with `--version`.

On macOS, package `Sheet.app` and a standalone DMG from the release build:

```sh
cd apps/native
scripts/bundle-macos.sh 1.0.0
```

The script needs Python 3.11 or newer (`brew install python`) and network access: it installs a pinned [dmgbuild](https://github.com/dmgbuild/dmgbuild) into a temporary environment to lay out the DMG window. The window's picture and icon positions live in `apps/native/scripts/dmg/`.

Output lands in `apps/native/target/bundle/` (`Sheet.app` and `Sheet.dmg`, which holds Sheet.app and an Applications link). The bundle registers the `sheet://` URL scheme (`CFBundleIdentifier` `design.sheet.desktop`) and declares `LSMinimumSystemVersion` `13.0`.

## In-app updates

Use **Settings → About**, or **Sheet → Check for Updates…** on macOS:

- Installed builds check GitHub about two seconds after launch and every ten minutes while active. Turn off **Settings → About → Check automatically** to check only by hand.
- A new release shows a card in the bottom-right corner. **Update now** downloads and verifies it there with live progress; nothing downloads before that. **Not now** hides that version until the next launch or manual check.
- When the download is ready, choose **Restart** to apply it. If you quit instead, Sheet installs it on the way out without reopening.
- On macOS, run Sheet from a writable Applications folder, not from a mounted DMG.
- On Linux, keep the AppImage in a folder you own and can write to. An update replaces only the AppImage.
- On Windows and older Linux folder installations, an update replaces the entire extracted folder. Keep personal files outside it.
- Everywhere else, the same card has a **Download** button that opens GitHub Releases (debug builds only when you check by hand). Headless runs never start the updater.
- Sheet 1.0.4 and earlier update themselves only on Apple silicon. On Intel Macs, Windows and Linux, download the next release once; the releases after it install in the app.

### What’s new after an update

On the first visit to Home after installing a version with highlights, Sheet shows that version’s changes. Reopen them from **Settings → About → What’s new**. The highlights work offline. **Full release notes** opens the matching release on GitHub.

Before tagging a release, [write and preview its highlights](../apps/native/apps/sheet/releases/README.md). The release guide includes a reusable writing prompt.

### Release signing mechanics

Pushing a stable `vX.Y.Z` tag triggers [.github/workflows/release.yml](../.github/workflows/release.yml):

1. The workflow checks the tag matches the version in `apps/native/Cargo.toml` and `apps/native/Cargo.lock`, builds the browser editor that the apps embed, then builds `sheet` and `sheet-server` for macOS arm64, macOS x64 (cross-compiled), Windows x64, and Linux x64 in parallel.
2. On each Mac build, [notarize-macos.sh](../apps/native/scripts/notarize-macos.sh) signs the launcher, app and disk image with Developer ID, submits the DMG to Apple, staples tickets to the DMG and the app for updates, and checks both with Gatekeeper. A failed check blocks publication.
3. Every platform packs and signs its update with `crates/sheet-updates/examples/package-updates`, using the `TAURI_SIGNING_PRIVATE_KEY` GitHub secret (and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if set). This separate key must match the Minisign public key embedded in [apps/native/crates/sheet-updates/src/lib.rs](../apps/native/crates/sheet-updates/src/lib.rs).
4. These feeds are uploaded:
   - Each platform has a signed manifest (`sheet-macos.json`, `sheet-macos-x64.json`, `sheet-windows-x64.json` or `sheet-linux-x64.json`) and a `.tar.zst` update. The Linux manifest also signs the AppImage so Rune can select the right file for each installation. Rune checks the Ed25519 signature, release sequence and SHA-256 before replacing Sheet.
   - `latest.json` + `Sheet_aarch64.app.tar.gz`: Legacy updater feed for migrating earlier macOS installations.
   - `Sheet.dmg`: Standalone download. A copy named `Sheet-macos-arm64.dmg` serves the Homebrew cask and Sheet 1.0.0's updater.
5. Once all four builds succeed, one job creates the GitHub release with every artifact and generated release notes.
6. For the latest release, **Update Homebrew cask** commits the version and DMG SHA-256 to `DeepanshuMishraa/homebrew-tap`. The `HOMEBREW_TAP_DEPLOY_KEY` Actions secret holds the private key for a write-enabled deploy key on that repository. If the tap update fails, rerun the failed job. The published release stays intact.

Only tag pushes can publish. A manual run on `main` tests real Apple notarization and uploads the two DMGs as workflow artifacts. Branch pushes and pull requests never trigger release signing.

## Optional: running the website (`apps/site`)

`apps/site` is the standalone marketing website for [sheet.dipxsy.app](https://sheet.dipxsy.app) built with Vite, React 19, TypeScript, and Cloudflare Wrangler. It is completely separate from the native desktop app and is not required to build or use Sheet.

```sh
cd apps/site
bun install
bun run dev     # local Vite dev server
bun run check   # TypeScript typecheck (tsc --noEmit)
bun run build   # production bundle into apps/site/dist
```

Deployment (`bun run deploy`) runs `vite build && wrangler deploy` against the Cloudflare route configured in [apps/site/wrangler.jsonc](../apps/site/wrangler.jsonc).
