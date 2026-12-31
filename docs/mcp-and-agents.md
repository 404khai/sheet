# MCP Server, Agents & Local Data

Sheet's [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server supports loopback HTTP and stdio. Both use the desktop editor's SQLite database and transaction engine. Multiple agents can read and edit designs concurrently. Use HTTP to see live agent presence in Sheet.

Designs in a [project folder](./projects.md) are files. Agents version them [with Git](./git.md#work-with-an-agent), like code.

## Chat in Sheet

Choose **Settings → Agents → Workspace → Canvas + Chat** in the desktop app. The default **Canvas** layout keeps the original sidebar. You can use external agents in either layout.

1. Install and sign in to the agent you want to use. Check that the [ACP](https://agentclientprotocol.com/protocol/v1/session-setup) command below is available to Sheet. Some providers distribute a separate adapter. For those, **Copy ACP install command** copies a terminal command for you to review and run.
2. In **Settings → Agents**, choose a transport and click **Set up** or **Repair** beside the agent. **Chat ready** means Sheet found its command and matching MCP entry. The provider checks sign-in when you open the session.
3. Choose an agent in **Chat**. Sheet remembers this choice across launches, starts a fresh session when you open Chat and shows the chooser if the agent is unavailable. Use **New chat** to switch. Start typing while the provider connects. The model menu shows the provider’s available models and, when supported, the reasoning levels for the selected model. Larger catalogs have a search field.
4. Select frames or layers on the canvas, or type **@** and part of a frame’s name on the current page. Use the arrow keys and **Enter** to add it. References accumulate across clicks and containers, including in the Layers tab. Drilling into a frame replaces the frame reference with its child. Use **×** to remove a reference and deselect that layer.
5. Attach up to four files with **+**, drop files, or paste a picture. Sheet accepts UTF-8 text up to 256 KiB, images when the provider supports them, and PDF, DOCX, PPTX and XLSX files up to 5 MiB when it accepts embedded resources. Individual models may support fewer formats. Press **Enter** to send or **Shift+Enter** for a new line.
6. Switch to Layers or Assets while the agent works. A dot on Chat signals activity or an unread response. Open the steps to see tool activity, respond to permission requests, or press Stop to cancel the current prompt.

| Agent | Local command |
| --- | --- |
| Claude Code | `claude-agent-acp` |
| Codex | `codex-acp` |
| OpenCode | `opencode acp` |
| GitHub Copilot CLI | `copilot --acp --stdio` |
| Grok Build | `grok agent stdio` |
| Antigravity | `agy acp` |

The chips above your message define the edit scope at send time. With chips present, Sheet rejects an entire transaction if it changes a different layer, a shared stylesheet or a component definition. Descendants of selected frames are included. Without chips, the whole open design is in scope. These checks cover writes through the chat’s Sheet MCP connection. They do not restrict separate external clients, direct file access or the agent’s other tools. If your adapter lacks HTTP support, configure Stdio in Settings.

Each open design has its own conversation. **New chat** opens the chooser. **Back to chat** returns to the current session until you select a replacement. Closing a design or quitting ends its chat in Sheet. After a disconnect, **Reconnect** starts a fresh session. Earlier messages remain visible to you. Use **Follow up** to explicitly include that request and response. The agent may keep its own history.

Sheet starts the selected process in the design's project folder, or in a temporary directory for library designs. Project agents can access files according to their own permissions. Only start an agent you trust. It receives prompts, attachments, the design ID and name, page and selection IDs, and access to your configured Sheet tools. The provider may send these to a remote model. An ACP permission card appears only when the agent requests approval.

### Review a reply

The preview focuses on one change at a time. A rename shows both versions side by side. Click either preview to enlarge it. For visual changes, drag the divider across the artwork or click **Before** or **After**. Expand the summary for changes grouped by frame and provider-reported file diffs. Selecting another layer in the latest review refocuses the preview.

The comparison covers saved canvas changes during the turn, including simultaneous edits. **Undo** reverts the displayed range in one transaction only while it is current and the log ties every revision to this chat’s MCP session. If a newer edit arrives, the agent used its external MCP configuration, or the writers differ, use the editor's ordinary Undo history to review individual steps. Chat Undo never rewrites source files.

## Starting the MCP server

- **HTTP (default)** — Sheet starts its MCP server at `http://127.0.0.1:4100/mcp`. [Sheet Dev](./development.md#sheet-dev) uses `http://127.0.0.1:4101/mcp` and a separate library. The commands below start the development server.
- **When Sheet is closed** — The background server can keep the HTTP address available. See [below](#when-sheet-is-closed).
- **Standalone HTTP (no desktop app):**
  ```sh
  cd apps/native
  cargo run -p sheet-server --bin sheet-mcp
  ```
- **Stdio transport (for clients that spawn a subprocess):**
  ```sh
  cd apps/native
  cargo run -p sheet-server --bin sheet-mcp -- --stdio
  ```
  Run `./Sheet-linux-x64.AppImage --stdio` on Linux or `sheet-mcp --stdio` from other packaged releases. Without `--database`, the server uses its [environment](#environment-variables) and creates the library on first use.

After updating Sheet, restart standalone MCP servers with the matching build. Older servers treat a selection as closed after 30 seconds without a timestamp update. On Linux, Sheet renews the timestamp every 10 seconds while a design is open. On macOS, it does so only for Sheet processes that already had the same database open at launch, so an older server started **after** the editor won’t get this compatibility behavior.

### When Sheet is closed

**Settings → Agents → Allow Sheet MCP to run in the background** is on by default. Turn it off to stop Sheet’s HTTP server when you quit and remove its login entry. HTTP agents can still connect while Sheet is open.

With background access on, the shared **HTTP** server can keep the same address after you quit. This also keeps paired browsers and public links working. Opening Sheet takes the address back and agents keep their sessions.

- It runs only if an HTTP agent is configured or has connected, a browser is paired, or a design is public. Installed releases also start it when you log in.
- The computer must be on and awake. Pairing a browser needs the app.
- Turn off background access before uninstalling Sheet to remove the login entry.
- Quitting to install an update doesn't start it. Open Sheet once afterwards.
- Development builds never start at login, nor does Sheet with `SHEET_DATA_DIR`, `SHEET_SQLITE_PATH` or `SHEET_MCP_ADDR` set.

When started as Sheet quits, the server writes its messages to `background.log` beside the database. Login-started servers write to stderr.

**Stdio** works with Sheet closed even when background access is off. The agent starts the bundled `sheet-mcp --stdio` on demand and the process exits when the agent closes its input. Stdio setup does not add a login item. Browser Play and hand-off links still need an HTTP server on the same library.

## Connecting supported agents

1. In **Settings → Agents** or the welcome screen, choose **HTTP endpoint** (default) or **Stdio**. Sheet remembers this choice. Selecting a transport leaves agent files and the background setting untouched.
2. Click **Set up** beside an agent. To switch an existing Sheet entry, click **Use stdio** or **Use HTTP**. On the welcome screen, click the agent's name. You can mix transports across agents. VS Code and GitHub Copilot share one entry.
3. Restart the agent or refresh its MCP tools. **Check configuration** checks the stdio launcher and rereads the files without starting a server. For HTTP, **Check connection** rereads the files and pings the endpoint.

**Using Sheet Dev alongside Sheet** — Set up the agent in each app. Sheet Dev registers `sheet-dev` and the installed app registers `sheet`. Each app checks and repairs only its own entry, for both HTTP and stdio. When both are available, ask your agent to use `sheet-dev` for the development library.

If an earlier version of Sheet Dev set up your agent, click **Set up** in Sheet Dev to add `sheet-dev`. If `sheet` still points to the development library, click **Repair** in the installed app. Restart the agent to load both connections.

To work on demand without a login item, configure your agents for **Stdio** and turn off **Allow Sheet MCP to run in the background** (`backgroundAgents: false`). This also stops background access for [browsers and HTTP agents](#when-sheet-is-closed).

![Sheet Dev’s Agents settings with Stdio selected and background access enabled above the agent list](./images/agents-stdio.png)

**OpenCode** can run a separate `sheet-mcp --stdio` process for every open project directory. Even with `pool: true`, [OpenCode's shared connections](https://opencode.ai/docs/mcp-servers/#shared-connections) require MCP 2026-07-28 discovery (`server/discover`). OpenCode 2.6.7 falls back to the 2025-11-25 handshake with Sheet. Choose **HTTP endpoint** to use one Sheet server process across directories.

Sheet writes the absolute path to the Linux AppImage or to the bundled `sheet-mcp` executable (`sheet-mcp.exe` on Windows). Updates replace it in place. If you move Sheet or change the HTTP port, select the matching transport and click **Repair**. For a development build, run `cargo build -p sheet -p sheet-server` from `apps/native` to build both executables.

Stdio setup always passes the active library’s absolute path, including for the default library. This takes precedence over the agent’s [`SHEET_DATA_DIR` and `SHEET_SQLITE_PATH`](#environment-variables) without changing them. If the file is missing, the server stops. After moving a library, open it in Sheet, click **Repair** beside the agent, and restart the agent.

### Configuration files

Sheet updates each file atomically and preserves its permissions. It refuses to overwrite unreadable files, symlinks, and custom commands. The table shows the installed app’s entries. Sheet Dev uses the same keys with the server name `sheet-dev`. For example, Codex can have both `[mcp_servers.sheet]` and `[mcp_servers.sheet-dev]`.

In the table, `command` means the executable path and `args` contains `["--stdio", "--database=<absolute file path>"]` unless noted.

| Agent | User-level config file | Entry | HTTP | Stdio |
| --- | --- | --- | --- | --- |
| **Claude Code** | `~/.claude.json` | `mcpServers.sheet` | `type: "http"`, `url` | `type: "stdio"`, `command`, `args` |
| **Codex** | `~/.codex/config.toml` | `[mcp_servers.sheet]` | `url` | `command`, `args` |
| **Grok Build** (formerly Cursor) | `~/.cursor/mcp.json` | `mcpServers.sheet` | `url` | `command`, `args` |
| **VS Code** | macOS `~/Library/Application Support/Code/User/mcp.json`<br>Windows `%APPDATA%\Code\User\mcp.json`<br>Linux `~/.config/Code/User/mcp.json` | `servers.sheet` | `type: "http"`, `url` | `type: "stdio"`, `command`, `args` |
| **GitHub Copilot** | Same as VS Code | `servers.sheet` | `type: "http"`, `url` | `type: "stdio"`, `command`, `args` |
| **OpenCode** | `~/.config/opencode/opencode.jsonc` if present, otherwise `opencode.json` in the same folder | `mcp.servers.sheet` | `type: "remote"`, `url` | `type: "local"`, `command: ["<path>", "--stdio", "--database=<absolute file path>"]` |
| **Antigravity** | `~/.gemini/antigravity/mcp_config.json` | `mcpServers.sheet` | `serverUrl` | `command`, `args` |
| **Pi** | `~/.pi/agent/mcp.json` | `mcpServers.sheet` | `url` | `command`, `args` |
| **Prime Agent** | `~/.prime/agent/settings.json` | `mcpServers.sheet` | `type: "http"`, `url` | `type: "stdio"`, `command`, `args` |

Sheet keeps comments in OpenCode's JSONC file. If it finds its older entry at `mcp.sheet`, it moves the entry under `mcp.servers`.

Prime Agent sends a generic client name. Sheet adds `?client=prime-agent` to its HTTP address or passes `--client=prime-agent` between `--stdio` and `--database` so it can claim comments assigned to Prime Agent.

### Installing the Sheet Design Guide skill

Connecting the MCP server and installing the design skill are separate steps. Click **Install skill** in **Settings → Agents** to copy [skills/sheet-design-guide](../skills/sheet-design-guide/SKILL.md) (including its `references/` docs and `mcp-tools.json` schema snapshot) into:

- `~/.agents/skills/sheet-design-guide` (shared folder for Codex, OpenCode, Copilot, Grok Build, Pi, Prime Agent)
- Tool-specific folders that already exist on your machine: `~/.claude/skills`, `~/.cursor/skills`, `~/.codex/skills`, `~/.config/opencode/skills`, `~/.copilot/skills`, and `~/.gemini/antigravity/skills`

If any managed guide file was modified locally, Sheet shows the changed paths and backs them up outside skill discovery before updating.

## MCP tool catalog (19 tools, 67 operations)

- **Grouped:** `context`, `inspect`, `catalog`, `review`, `design`, `edit`, `insert`, `comment`, `sync`. Set `op` to the original operation name and pass its fields alongside `op`, never in `args`. For example, call `inspect` with `{"op":"getTreeSummary","designId":"…"}`.
- **Standalone:** `getWebScreenshot`, `exportCode`, `writeHtml`, `setText`, `deleteDesign`, `resetInstance`, `exportDesign`, `stopSharing`, `replaceIcon`, `uploadAsset`. Pass the original fields without `op`.

The live `tools/list` exposes all 19 callable tools. For each group it lists the allowed `op` values in the schema and the operation signatures in the description. The [source `tools.json`](../apps/native/crates/sheet-server/src/tools.json) and the installed skill’s `references/mcp-tools.json` contain the same 19 native definitions, with an `operations` metadata array under each group.

**Migrating from Code mode:** Sheet removed Code mode and its `search` and `execute` tools. Remove `--code` or `?mode=code` from your connection settings. Refreshing the tool list won't convert scripts previously sent to `execute`. Move their loops, branching, and result handling into your client, use `tools/list` instead of `search`, and call each operation through its published tool.

**Migrating an existing client:** Refresh its tool list and replace direct calls to grouped operations with calls to their group. Use the [tool mapping and argument tables](../skills/sheet-design-guide/references/mcp-tools.md#tool-mapping) to route the operations listed below.

| Category | Operations |
| --- | --- |
| **Designs & orientation** | `listDesigns`, `createDesign`, `renameDesign`, `deleteDesign`, `getSelection`, `getTreeSummary`, `getWebDocument`, `getWebHTML`, `getWebCSS`, `getComputedStyles`, `checkFonts` |
| **Pages, frames & editing** | `listPages`, `createPage`, `listFramePresets`, `createFrame`, `writeHtml`, `editLayer`, `setText`, `styleTextRange`, `applyWebTransaction`, `captureWebsite` |
| **Variables & prototypes** | `listVariables`, `setVariables`, `setInteractions`, `getPlayState` |
| **Components & code sync** | `listComponents`, `getComponent`, `importComponent`, `linkComponentUsage`, `previewComponentSync`, `confirmComponentSync`, `resetInstance` |
| **[Three.js](#build-a-threejs-scene)** | `insertThree`, `exportCode` and `exportDesign` with `format: "three"` |
| **UI kits** | `listUiKits`, `addUiKit`, `insertUiKit` |
| **Icons, shaders & assets** | `listIconLibraries`, `searchIcons`, `previewIcons`, `insertIcon`, `insertSvg`, `styleIcon`, `replaceIcon`, `listShaders`, `insertShader`, `styleShader`, `listAssets`, `uploadAsset` |
| **Comments & multi-agent** | `listComments`, `waitForComments`, `getCommentContext`, `createComment`, `replyToComment`, `editCommentMessage`, `reactToComment`, `claimComment`, `resolveComment`, `listAgents`, `finishWork` |
| **Screenshots & exports** | `getWebScreenshot`, `exportDesign`, `exportCode` |
| **Sharing & links** | `shareDesign`, `stopSharing`, `listShares`, `createHandOffLink`, `getPlayUrl` |

### Export an Expo project

Pass `format: "expo"` with a visible, top-level phone or tablet frame as `rootId` to include that frame and the mobile screens it links to on the same page. A page ID exports its mobile frames and omits desktop content. Omit `rootId` for Page 1. A page without mobile screens, a nested layer or a non-mobile frame returns an error.

- `exportDesign` writes a runnable Expo project to an absolute `.zip` path or returns base64 `data` with `mimeType: "application/zip"`. Use `confirmed: true` only after approval to replace an existing ZIP.
- `exportCode` returns editable React Native TSX in `code` or writes it to a new absolute `.tsx` path. Images are inline. Omit `language` or use `"tsx"`.

Both calls return an `expo` report with screen, state, control and artwork counts and warnings. Omit Tailwind, `fullCss` and `embedFonts`. Supply a path for outputs over 2 MiB. A project can contain up to 24 screens, 24 visual states per screen and 4,096 laid-out layers across states. For a large design, export a single flow. [Run and edit the project](./workflows.md#expo-and-react-native).

### Export SVG or PDF

Call `exportDesign` with `designId`, `format: "svg"` or `"pdf"`, and an optional `rootId`. Omit the root for Page 1. SVG exports the subtree as vectors where supported. PDF captures the visible region as a single flattened JPEG page, including overlapping artwork. A device frame is captured alone, without artwork that overlaps it on the canvas. SVG dimensions are canvas units. PDF dimensions are raster pixels at the requested `pixelRatio` (1 to 3).

For a **PDF deck**, use `tools/list` to check the current connection’s `exportDesign` schema for both `pdf-deck` in the `format` enum and the `rootIds` property. If either is missing, report that the server needs updating. The original `pdf` plus `rootIds` call remains supported for existing clients. Never fall back to it on an older server, which can ignore `rootIds` and export only Page 1.

Use `{"designId":"…","format":"pdf-deck","rootIds":["cover","details",null]}` to export two layers followed by Page 1. Supply 1 to 32 entries from one design in presentation order, including repeats. Each layer, frame or page ID uses the same capture rules as a single PDF. Use `null` for Page 1, omit `rootId` and keep the `.pdf` file extension.

Each page can be up to 8,192 raster pixels per side. Lower `pixelRatio` to a minimum of 1. If the page is still too large, choose a smaller root or get permission to resize the layer. `width` only affects Page 1 layout. Split the list for totals over 64 million raster pixels, counting repeats. The finished PDF can be up to 8 MiB inline before base64 encoding or 64 MiB with a path. If a page fails or a limit is exceeded, no file is written.

Before delivery, verify that `pageCount` matches the list length and `pages[].rootId` matches `rootIds` in order. Check each 1-based page number, raster width and height, `complete`, `skippedImages` and any `limitation`. The overall `complete` is true only when every page is complete. The summary lists each skipped node and reason once, in first-seen order.

Inline results contain `data` with `encoding: "utf8"` for SVG or `"base64"` for PDF. For large results, use an absolute `path` to receive metadata only. Replacing an existing file requires user approval and `confirmed: true`. Inspect `complete`, `skippedImages`, SVG `warnings` and any PDF `limitation`. Unsupported inline SVG content, including external image references, is omitted with a warning. Nested SVG images are flagged as `unverified` because their pixels cannot be confirmed by the normal image loader.

### Building a frame

- **Blank desktop single-screen frame:** Send one sized root element (`<div data-name="…" style="width:1200px;height:800px">`) plus shared `<style>` (`:root` variables and shared classes) in a single `writeHtml` call with `preview:"final"`.
- **Preset frames** — When `writeHtml` advertises `preset`, pass the preset name with `html` to create the frame and its contents in one transaction. See the [phone example](../skills/sheet-design-guide/references/web-authoring.md#phone-mockups). Optional `name` labels the frame and `statusBar` takes the same phone settings as `createFrame`. Use `pageId` for another page. Omit `parentId` and `replaceId`. The response includes the enclosing `frameId`, the content’s `rootIds`, and `device.safeArea` for phones. Invalid content leaves no empty frame.
- For an unfamiliar inset, custom placement or an older server, call `design` with `op:"createFrame"` first. Use its `frameId` as `parentId` for `writeHtml`. Long pages can split at section boundaries. Pass `preview:"final"` on the last write.
- **Zero-lookup container targeting:** Give major containers `data-name` attributes. `writeHtml` returns `namedIds` (up to 32 `data-name` → node ID entries) and `stylesheetIds`, so follow-up appends or `replaceId` polish calls target containers directly without extra `getTreeSummary` round-trips.
- For [Liquid Glass and window vibrancy](../skills/sheet-design-guide/references/web-authoring.md#native-materials), put `-sheet-material:liquid-glass` on a toolbar or `-sheet-material:vibrancy-sidebar dark` on a panel over artwork. Inspect the result with a frame screenshot. The effect is visible without Play.
- **Compact native primitives** — Use [`<sheet-icon>` and `data-sheet-repeat`](../skills/sheet-design-guide/references/web-authoring.md#write-html-into-a-design) for bundled SVGs and repeated editable layers; use inline `<svg>` or rotated/rounded CSS boxes for geometric artwork (avoid `clip-path` and CSS border-triangle hacks).
- For repeating cards, menus or lists, [row templates](../skills/sheet-design-guide/references/web-authoring.md#repeated-rows) accept cell values in `data-sheet-repeat`. They expand to ordinary independent layers before IDs are assigned. Check for `rows:` in the live `writeHtml` description first.
- **Separate frames:** Omit `parentId`, `replaceId` and root insets on `writeHtml` (or use the `createFrame` operation without `left`/`top`) so Sheet places the frame in free space, and pass `cssScope:"local"` for frame-specific rules.
- **Inline previews:** `preview:"frame"` returns the enclosing frame PNG (capped at 1.6 MP without changing layout) alongside the receipt; `preview:"final"` also ends presence on a complete capture. Inspect the image, `preview.complete`, and `preview.skippedImages`, and fix any real visual defect in at most one targeted call. If a saved edit reports `preview.error`, request `getWebScreenshot` at the current revision — the edit is intact.

### Using a UI kit

shadcn/ui is built in. Call `catalog` with `op:"listUiKits"` to list the kits in the library. With `kit` it lists that kit's components and variants, and with `component` too it returns props, exports and the kit's own example code.

- Call `insert` with `op:"insertUiKit"`. The `code` field takes the kit's JSX, such as `<Card><Button variant="outline">Save</Button></Card>`. It can use any component the kit exports, lucide icons and Tailwind classes. Pass `open:true` to draw dialogs, menus and popovers open, and `width` to pick which `sm:`/`md:` classes apply.
- With `component` it places one component, optionally with `props` or a named `example`.
- Everything arrives as ordinary layers. Simple pieces such as Button and Badge are linked components, so later variant changes are prop changes on the instance. Colours are the kit's variables (`--primary`, `--border`), with dark values under `[data-theme="dark"]`.
- Call `insert` with `op:"addUiKit"` to add a kit from shadcn's directory or a registry URL. It takes a few seconds, depending on the connection, and changes the person's library, so call it only when asked. `notDrawable` lists components that need a browser or data the kit has no example of.

### Build a Three.js scene

Call `insert` with `op: "insertThree"`, `designId` and a `code` string containing a synchronous TypeScript function body. The builder receives `THREE`, an empty `scene` and a 45° perspective `camera` at (0, 0, 5). It may also return `{ scene, camera }`. For example, this body makes a rotating knot with a transparent background.

```ts
const radius: number = 1
const knot = new THREE.Mesh(
  new THREE.TorusKnotGeometry(radius, 0.3, 160, 24),
  new THREE.MeshStandardMaterial({ color: 0x4263ee, roughness: 0.35 })
)
knot.userData.spin = [0.1, 0.55, 0]
const key = new THREE.DirectionalLight(0xfff4dd, 3.5)
key.position.set(-3, 5, 4)
scene.add(knot, key, new THREE.AmbientLight(0xffffff, 1))
```

- Place the layer with `parentId` or `pageId`, optional `left` and `top`, and `width` and `height` in pixels (default 640 × 480). Use the returned `nodeId` as `replaceId` to update the scene in place. Pass `expectedRevision` to detect competing edits and reuse an `idempotencyKey` only for an identical retry.
- Build groups and meshes from Box, Plane, Sphere, Cylinder, Cone, Torus, TorusKnot, Icosahedron, Octahedron or Tetrahedron geometry. Transform the objects. Use opaque Basic, Normal or Standard mesh materials, optional wireframe or double-sided faces, a solid or transparent scene background and ambient, directional or point lights directly on the scene. Set `userData.spin` on any group or mesh in radians per second about its local X, Y and Z axes.
- The builder runs once with a 64 KiB source limit, 96 MiB interpreter limit and two-second execution limit. It supports up to 256 groups and meshes, eight lights and 65,536 triangles. Imports, DOM APIs, network access, custom buffers, shaders, textures and animation callbacks are outside this subset. Sheet stores the resulting scene data. Keep the original builder separately if you need its loops or helper functions.
- Check the still with `getWebScreenshot`. New inserts and patches reject invalid scene data. If a visible scene in an older design fails validation, the capture reports `complete: false` and lists its `nodeId` in `skippedImages` with reason `invalid-three-scene`. Repair the layer with `insertThree` using that ID as `replaceId`, then capture it again.
- Screenshots and image exports allow up to 16 distinct visible Three.js layers and 8 million pixels of stills per frame. If `skippedImages` reports `three-capture-budget`, narrow the screenshot `region` or export smaller groups by `rootId`. The scene data is intact.
- In [Play](workflows.md#threejs-scenes), drag to orbit and scroll to zoom. For a standalone module, use `exportCode` or `exportDesign` with `format: "three"` and the layer’s `rootId` or a frame containing one scene.

### Upload an image

Send `uploadAsset` a live `designId`, a display `name` (1 to 255 characters without controls) and `data` (standard padded base64 without a data URL prefix). Sheet detects still PNG, JPEG and WebP from the bytes. The limits are 5 MiB decoded, 8192 pixels on either side and 16 million pixels total. The server never opens a file or downloads a URL for this tool.

Use the returned `url` as the image source in `writeHtml`. The receipt also includes `id`, `name`, `mediaType`, `size` in bytes, `width` and `height`. Uploading leaves the canvas and its revision unchanged.

Before the first keyed call and after reconnecting, check that the connected server lists `idempotencyKey` on `uploadAsset` using `tools/list`. If support is absent, stop. Never remove the key to retry. Keep standalone servers on the same build as Sheet.

For safe retries, include a fresh `idempotencyKey` (1 to 256 characters, nonblank, no controls) on the first call. If the response is lost, repeat the same request with the same key. Within the same Sheet library and design, the same trimmed name and image bytes return the original receipt with `duplicate: true`, even after restarting Sheet. Changed inputs, a missing or replaced asset, or an archived design cause an error. Check the design before starting a new upload with a new key.

Permanent design deletion removes upload receipts. Sheet keeps a local one-way fingerprint of the user, design ID and key to reject stale retries if project files restore the same design ID. This safeguard cannot recover receipts already lost before the upgrade or moved to a different library. Reconcile outstanding uploads before a rollback or library restore. A key identifies a request, not its author.

Without a key every successful call creates a new asset. Save the IDs by calling `catalog` with `op:"listAssets"` for the target design before uploading without a key. If that response is lost, repeat the same asset listing. Compare only new IDs against the trimmed `name`, detected `mediaType` and original byte `size`. Even one match could be another caller’s upload. If authorised, compare the candidate’s bytes from its returned Sheet URL with the original before reusing it. Identical bytes confirm the content. They cannot establish who uploaded it. If ownership matters or you cannot verify a match, ask the user before choosing an asset or retrying. Do not guess or retry automatically, even if no match appears.

### Working on an existing design

- For a named design, call `context` with `{"op":"listDesigns","name":"…"}`. A unique exact match returns `designId`, `revision` and `outline` from one snapshot. Zero or multiple matches return the list. If an outline fails, use the compact lookup below (or omit `name` on older versions) and follow the [nesting repair steps](./troubleshooting.md#an-older-design-exceeds-128-nested-elements) for a depth error. Use `context` with `op:"getSelection"` for the active editor or selection.
- To find an ID without opening documents, call `context` with `{"op":"listDesigns","name":"Board","compact":true}`. This always returns an array of exact active matches and preserves project paths and active agents. Omit `name` for all active designs. Use the regular lookup if you need the outline or confirmation of a blank canvas. A single verified blank design already identifies the page and next write.
- To check proposed icon names together, use `catalog` with `{"op":"searchIcons","names":["arrow-right","heart"]}`. The result lists only `missing` names. Pass 1–64 names for one library and variant (Lucide regular by default). For alternatives or older servers, search with `query` and `limit` instead.
- **Icons:** `getSelection` reports `icon` on bundled SVG roots. Match the surrounding family, check `listIconLibraries`, filter `searchIcons` by `variant` and compare up to 12 candidates with `previewIcons` without writing. Use `styleIcon` to change weight or colour. `replaceIcon` needs the current revision and `confirmed:true`; it keeps the SVG root and refuses customized shapes.
- To preview an edit, call `edit` with `op:"applyWebTransaction"`, `dryRun:true` and `checkOverflowIn:"<frameId>"`. The top-level frame must have a layout box before and after the edit. `frameOverflow.total` counts new crossings of frame edges by descendant elements. `warnings` lists the first 20 with `nodeId`, `edge` and `pixels` beyond that edge. Distances of 0.001px or less count as a fit to allow for fractional layout error. An element already outside the same edge is skipped even if it moves farther out. These are layout boxes before transforms or clipping, so intentional overflow can appear. The preview uses local assets and embedded images only. If either layout lacks an image, `frameOverflow.incomplete:true` means the measurements may change when it loads. Warnings leave `valid` unchanged. Omit `checkOverflowIn` when applying the edit.
- Whole-design reads are large. Give `getWebDocument` `fields` for only the parts you need, and `getWebCSS` a `rootId` for only the rules and variables one subtree can use. `maxBytes` on `getWebDocument`, `getWebHTML` and `getWebCSS` returns the size and the layers to scope to instead of a longer response.
- With `getSelection` use `strict:true` and the intended design, plus `compact:true` for IDs without markup. Search with `getTreeSummary` and `query`, then use `getWebDocument` with `nodeIds` for exact records. Continue with the returned cursor and the same scope, filters and revision.
- `editLayer` clones or moves a layer. Use `mapIds` to identify descendants of a copy. `styleTextRange` applies a color or weight to `[start,end)` in grapheme clusters, not bytes. Both require `expectedRevision`. For range edits `idempotencyKey` is also required.
- `getComponent` with `instanceId` and `includeCode:false` shows prop values, visible text and local overrides. `resetInstance` with `dryRun:true` previews the reset without confirmation. Ask before committing it with `confirmed:true` at the reviewed revision.
- Check a sample with `checkFonts`. `getWebScreenshot` returns at most 1.6 MP unless you pass `previewScale`, `maxPixels` or `pixelRatio`, and takes a root-local `region` without changing layout; `width` sets the Page 1 layout viewport. Inspect `complete` and `skippedImages`. Without a usable GPU, a capture that had to leave out blur, rotation, skew or shaders is not `complete` and says so in `limitation`. HTML can embed supported bundled faces with `embedFonts:true`; system fonts are never copied.
- The designer controls lock and visibility in Layers. `lockedBy` identifies the lock that must be removed before editing a layer. `hiddenBy` identifies content omitted from rendering and visual exports, not from authored data.

### Concurrency and safety invariants

- A name can move to another design after lookup. Renames leave the canvas revision unchanged, so `expectedRevision` cannot verify the name. If the name determines which design you may edit, confirm the ID independently with the user or against a known project path before writing.
- **Revision guards:** `applyWebTransaction` requires `expectedRevision`. `writeHtml`, `setText` and `setInteractions` accept it; omit it only to edit the latest state. A stale guard rejects the edit. For a dry run, `valid` checks the current document and `fresh` checks the requested revision. Neither reserves it.
- **Retries:** Use a new `transaction.id` for each transaction, or `idempotencyKey` for `writeHtml`, `editLayer`, `setText` or `styleTextRange`. A committed key can only replay the same intent on the same design. A duplicate reports `originalRevision`, `currentRevision` and the original result IDs. Unkeyed appends always create new layers. Check `tools/list` before sending guards to other tools.
- **Targeting:** Supply at most one of `parentId`, `pageId` and `replaceId`. With `replaceId`, a single plain replacement element keeps the target's node ID by default unless it reuses a descendant's `data-sheet-node` or wraps the target; multiple roots have no automatic root-ID retention (explicit eligible `data-sheet-node` IDs are still honored), and component layers always get new IDs, so use the returned `rootIds`. Descendants keep theirs, with their comments, locks and visibility, when the markup repeats their `data-sheet-node` from `getWebHTML`; an ID from outside the replaced layer is ignored. Locally scoped rules leave with the last layer they could match. Element placement does not scope CSS: `writeHtml` defaults to global rules. Use `cssScope:"local"` to limit imported styles to the new roots and their descendants. `getComputedStyles` with `includeSources:true` shows where effective values came from.
- Destructive MCP calls require explicit confirmation (`confirmed: true`). `deleteDesign` permanently removes the design, its comments and the project files Sheet wrote. Ask the user before calling it. The action can’t be undone.
- **Live presence:** Avatars and cursors show activity, not locks. A crossing warning means two sessions edited the same nodes within 30 seconds. Reads, rejected edits, previews and retries don't renew that window. Call `design` with `op:"finishWork"` unless the last call already returned a complete final preview.

## Local HTTP endpoints

The local server binds to loopback (`127.0.0.1:4100` by default) and answers:

| Method & Route | Purpose |
| --- | --- |
| `GET /ready` | Health check returning `{"ready": true}` |
| `POST /mcp` / `DELETE /mcp` | Streamable HTTP MCP JSON-RPC requests and session teardown (`GET /mcp` returns `405`) |
| `GET /api/asset/:id` | Serves a stored image/media asset |
| `GET /api/handoff/:token` | Serves a signed, expiring hand-off bundle (and `/api/handoff/:token/asset/:id`) |
| `GET /api/play/:token` | Serves the signed live browser Play shell, rendered frame HTML, assets, and native Compare captures |
| `POST /api/capture` | Receives page captures from the [Sheet Web Capture](./browser-capture.md) Chrome extension |

The server rejects non-loopback origins and never exposes your designs to the network unless you explicitly bind or forward it yourself. Do not expose the local server publicly.

## Local data storage and backups

Everything Sheet saves lives in your OS application-data folder:

| OS | Default directory |
| --- | --- |
| **macOS** | `~/Library/Application Support/Sheet/` |
| **Windows** | `%APPDATA%\Sheet\` |
| **Linux** | `${XDG_DATA_HOME:-~/.local/share}/sheet/` |

### Files in the data directory

- `sheet.db` — SQLite database holding designs, canvas transactions, comments, inline assets (≤ 8 MiB), and layer/view state.
- `assets/` — Content-addressed (SHA-256) files for binary assets larger than 8 MiB (up to 1 GiB each). **Always back up `sheet.db`, `assets/`, `ui-kits/` and `sheet.db.packs.json` (if present) together.**
- `sheet.db.packs.json` — Custom component libraries created in the desktop app. These are saved beside the database, using its filename followed by `.packs.json`.
- `ui-kits/` — The UI kits you added, one `.kit` file each. Without them, designs keep the components they already use, but you must add the kits again to place more.
- `settings.json` — UI preferences (theme, accent, interface size, vibrancy, shared assets, onboarding state).
- `handoff.key` — Random 32-byte local secret created on demand to sign hand-off and browser Play tokens.
- `mcp-sessions.json` — Open agent sessions, handed over when Sheet opens or closes.
- `background.log` — Messages from the background server started when Sheet quits.
- `thumbnails*` — Cached Home grid thumbnails (safe to regenerate).

Never write to `sheet.db` directly from external scripts while Sheet or `sheet-mcp` is running; use MCP tools or work on a copy pointed to by `SHEET_DATA_DIR`.

## Environment variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `SHEET_DATA_DIR` | OS app-data folder | Points `sheet` and `sheet-mcp` at an alternate folder containing `sheet.db` and `assets/` |
| `SHEET_SQLITE_PATH` | `<data_dir>/sheet.db` | Overrides the SQLite file path directly (must be a file path for HTTP workers) |
| `SHEET_MCP_ADDR` | `127.0.0.1:4100` in release, `127.0.0.1:4101` in dev | Loopback `host:port` for the local HTTP server (browser Play requires `127.0.0.1`) |
| `SHEET_HANDOFF_SECRET` | `<data_dir>/handoff.key` | Overrides the signing secret (at least 16 bytes) for hand-off and browser Play tokens |
| `SHEET_CHROME` | Auto-detected Chrome/Chromium | Path to a Chromium executable for `captureWebsite` |
| `FIGMA_TOKEN` | *(unset)* | Fallback Figma personal access token (`file_content:read`) used when the Import Figma Link token field is left blank |
