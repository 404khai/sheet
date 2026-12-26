# Editor Workflows

This guide covers the design, prototyping, import, collaboration, and export workflows built into the native Sheet desktop app on `main`.

## Design browser and workspaces

- On **Home**, create a design or search every project with `⌘K` / `Ctrl+K`. The **…** menu sorts by name or last edit, switches between grid and list, and imports from Figma.
- Choose **Delete forever…** from a design’s menu to review its name. Confirming permanently deletes the design, its comments and the project files Sheet wrote. You can’t undo this.
- **Design tabs:** Open multiple designs as tabs; close a tab with `⌘W` (`Ctrl+W`).
- **Pages:** Each design starts with **Page 1** (whose name and stage color live in document metadata). Added pages open as infinite canvases; bounded pages can also be created via MCP. Use the page menu to rename, set stage color, or delete a page (deleting Page 1 promotes the next page; the last page cannot be deleted). Sheet remembers camera pan and zoom per page.

## Canvas, layout, and styling

- **Canvas zoom** follows the frame under your pointer. Zooming in stops when the frame fills the viewport in both directions. You can always reach actual size, with a 16× ceiling for small objects.
- **Find and reveal:** `⌘F` searches layers on this page. Use Enter and Shift+Enter to step through matches, and the inspector breadcrumb to select an ancestor. `Shift+1` fits the page; `Shift+2` fits the selection. When you are zoomed far out, selecting a small frame or layer glides the camera to it, up to 100%. `N` / `Shift+N` cycle forward / backward through top-level frames on the current page (wrapping). On narrow windows, switch between Layers and the inspector with the sidebar button.
- **Visibility and locks:** The eye hides a subtree from layout and visual exports without removing its authored content. The lock protects it against direct edits, including agent edits, without changing its appearance. Show or unlock it from Layers.
- **Auto layout:** `Shift+A` previews wrapping compatible siblings. Fixed gaps and distributed space have separate controls. Change one padding edge without replacing bindings on the others. Use the link beside a field to inspect its source, bind a variable or detach it locally.
- **Mixed values:** Shift-select siblings to replace a shared property in one undo step. Selection colors distinguish a variable from a literal with the same value. Select a word while editing text to style it without replacing the paragraph.
- With nothing selected, click the **page icon** in the titlebar to edit the page background and theme variables. Click the swatch to pick a color. Drag **Opacity** left or right, or type a percentage and press Return. App appearance and agent setup are in **Settings**.
- Design grids are local frame guides and stay out of exports. The Comments panel filters by page, author and text, and can jump to a thread's target.

Every layer in Sheet is a real web element styled with authored CSS — there is no opaque "code node" escape hatch.

- **Tools:** Select (**V**), Hand (**H**), Frame (**F**), Rectangle (**R**), Pen (**P**), Text (**T**), and Comment (**C**).
- **Frames:** Choose device presets from `Phone`, `Tablet`, `Desktop`, `Presentation`, `Smartwatch`, `Paper`, and `Social media`, or draw free-positioned frames. Wrap and clip existing layers with **Object → Frame Selection**.
- **Selection and manipulation:** Click drills one level deeper into nested layers; `Shift`-click adds or removes sibling layers; `⌘` + right-click opens the layer picker under the pointer. Resize from any of the four corners (hold `Shift` to lock aspect ratio), adjust padding and gap directly with on-canvas handles, and drag inspector field labels to scrub numeric values.
- **Smart guides:** While you move a free-positioned layer, its edges and centre snap to its sibling layers and parent, and pink guides show what it caught on. To move it freely, start dragging and then hold `⌘` (`Ctrl` on Windows and Linux).
- **Layers tree:** Drag to reorder or nest layers (cycle-safe), fold/unfold subtrees (folded state persists), group/ungroup, and restack.
- **CSS and Taffy layout:** Full block, flexbox, and grid layout with `calc()`, per-side borders, border radii, shadows, linear/radial/conic gradients (including tiled `background-size`), opacity, clipping, transforms, blur, `@container` queries, and inline rich text with horizontally padded inline boxes (badges/chips). The **CSS** section in the inspector lists every rule styling the selection, including `:hover` styles and `@keyframes`.
- **View aids:** Toggle **Rulers**, **Pixel Grid**, and **Toggle UI** from the View menu; these are view-only aids and never modify the document.

## Variables, icons, shaders, and assets

- **Design variables and modes:** Author CSS custom properties and switchable variable modes (for example, Light/Dark themes) in the Variables panel or via MCP.
- **Icons:** Search **6,990 Hugeicons**, **2,100 Lucide** and **1,512 Phosphor** icons in the Icons tab. Use the library and style menus below search to preview Phosphor in thin, light, regular, bold, fill or duotone. Change a placed icon’s style in the Design tab. Choose SVG to paste and preview your own artwork. Icons insert as editable `svg` nodes using `currentColor`.
- **Paper shaders:** Choose from **30 live GPU Paper shaders** (including `mesh-gradient`, `static-mesh-gradient`, `grain-gradient`, `swirl`, `voronoi`, `waves`, `god-rays`, `metaballs`, and more) in the Shaders tab. Ten of them, such as `halftone-dots`, `fluted-glass` and `liquid-metal`, work on a picture you give them with the `image` param. Customize colors, speed, and shader parameters live on the canvas.
- **Assets:** Drag and drop images onto the canvas or manage uploads in the **Assets** tab. Agents can add a still PNG, JPEG or WebP with `uploadAsset` and place the returned URL separately. Enable **Shared assets** in **Settings → General** to show uploads from every design in the Assets tab without changing design ownership. Agents can retry a lost upload response by repeating the original `idempotencyKey`, design, name and image bytes.
- **Artwork placement:** Newly inserted icons, SVGs, and assets without an explicit target land clear of existing designs and the camera follows to reveal them; intentional canvas drops and explicit slot or paste targets are respected.

## UI kits

The **UI kits** tab in the left panel holds component libraries. [shadcn/ui](https://ui.shadcn.com) is there from the start.

- **Browse:** Pick a component to see its variants, sizes and available examples drawn live. Click one to add it, or drag it onto the canvas.
- **Edit:** What you place is ordinary layers. Buttons, badges and other simple pieces stay linked, so you can switch their variant in the Design tab.
- **Add a kit:** Press **+** to search shadcn's directory, or paste a registry link. Sheet reads the kit once and keeps it in your library. Components that need a browser, such as cursor effects, are left out.
- **Remove a kit:** Press the trash button beside the kit's name, or **Remove** in the list of kits. Designs keep the components they use. shadcn/ui is built in and stays.
- **In a browser:** The web version shows the same kits. Adding or removing one there changes the library on your computer, which must be running.

## Components and linked JSX/TSX code sync

### Visual components

- Create reusable components (highlighted in purple in Layers) with **props**, **variants**, and **slots**.
- Drag a component from the **Components** library (under Layers) or click its insert button to place a linked instance.
- Expand an instance in Layers to override text, styles, or slot content.
- **Duplicate** preserves the component definition link (never copying a source call-site link). **Detach** removes the outer link only. **Reset** restores a single slot or the whole instance without moving it.

### Pasting JSX or TSX

Copy a single named JSX or TSX function and choose **Components → + → Paste JSX or TSX**:

- Sheet parses and compiles supported JSX into native layers, props, and expression bindings in one undo step — **without executing JavaScript**.
- Paste child dependencies before components that reference them.
- Right-click any component in the library and choose **Copy as TSX** to copy it back out.

### Agent-assisted code sync

To link a Sheet component to a real source repository, ask a connected MCP agent to import and sync it:

1. `importComponent` brings supported JSX from your project into Sheet as editable native nodes.
2. `linkComponentUsage` links a placed instance to an unambiguous call site.
3. After editing in Sheet, click **Connect to code** or **Copy sync request** in the inspector and pick the sync scope: **This usage only**, **Shared component**, or **New variant**.
4. The agent calls `previewComponentSync` to propose scoped patches. Once you approve and the agent edits your project files, `confirmComponentSync` verifies the updated files before recording the sync in Sheet.

Sheet runs no JavaScript runtime and never writes to your source files automatically. Only designs in an open [project folder](./projects.md) sync to files. See [web-authoring.md — Linked code components](../skills/sheet-design-guide/references/web-authoring.md#linked-code-components) for detailed rules and limits.

## Motion and Play

### Motion inspector

The inspector's **Motion** section edits CSS `transition` and `animation` rules directly:

- Pick properties, easing curves, keyframes, and repeat counts from menus, or drag-to-scrub timing values.
- Save animation presets as reusable `@keyframes` rules.
- Preview transitions to `:hover` states and back whether the motion is authored inline or via CSS classes.

### Native Play and browser preview

Select an interactive layer or frame and click **Play** in the titlebar (or press `⌘↩` on macOS):

- **Scoped to interactive selections:** Play appears when the selected layer or frame has native controls, prototype interactions, interactive CSS states (`:hover`, `:focus`, etc.), or playable animations. Selecting a nested control plays it inside its own screen, with no fallback to an unrelated screen.
- **Native Play:** Test clicks, pointer hover/press, Tab focus traversal, form input values (preserved across navigation), timed `afterDelay` triggers, combined CSS states, resized `@container` query containers, and frame-to-frame transitions (`instant`, `dissolve`, `slide`, `push`, `back`). Press `Esc` to return to your editing camera and selection.
- **Browser preview & Compare:** While in Play, open **Browser previews** to launch **Open in browser** or **Compare**. Browser Play runs on a signed loopback URL (`/api/play/:token`) and refreshes automatically whenever Sheet or an agent saves edits. Switch between preview sizes (Phone `402 × 874`, Tablet `820 × 1180`, Desktop `1440 × 900`) and use **Compare** to view a native Sheet capture side-by-side with the browser render at the exact same size.
- **UI kit controls:** Comboboxes, selects, menus, popovers, dialogs, tooltips, tabs, accordions, checkboxes, switches, radios and toggles from a UI kit work in both native and browser Play. What a closed control opens is a hidden layer beside it. Their motion comes too: opening and closing animations, transitions, loops, and what the `motion` package animates on load, hover and press. Place the **Closed** example of a dialog to open it from its button. Controls placed with an earlier version of Sheet have to be placed again.
- **No JavaScript execution:** Imported JSX layers play through Sheet's native interaction records and CSS engine, not a JS runtime.

## Import from Figma, Paper or HTML

- **Figma clipboard:** Copy layers in Figma Design and paste directly on the Sheet canvas. If image fills are missing from clipboard data, import a local `.fig` file or a Figma link instead.
- **Local `.fig` file:** Save a local copy in Figma, then drop the `.fig` file onto the canvas or choose **File → Import Figma File…**. Figma pages become Sheet pages, auto layout maps to CSS flexbox, text stays editable, vectors convert to SVG, and supported components/instances and variable modes remain linked.
- **Figma link:** Choose **File → Import Figma Link…** and paste a Figma design or layer (`node-id`) URL. Enter a Figma personal access token with `file_content:read` scope in the dialog, or leave the field blank to use the `FIGMA_TOKEN` environment variable. Sheet sends the token directly to Figma's API for that import only ([Figma token docs](https://developers.figma.com/docs/rest-api/personal-access-tokens/)).
- **Import destination:** Importing from Home creates a new design; importing with a design open adds to the active design in a single undo step. Review the import report in the Export panel for layout counts, omissions, or approximations. It says when an import contains no Auto Layout, and names the layers whose Auto Layout (such as grids) was imported with fixed positions.
- **Import progress:** The import dialog names the current file and stage and shows elapsed time. Applying layers and components shows a percentage of completed design changes for that stage. Reading, preparing, saving, and preparing the page show an indeterminate indicator when no reliable total is available. Imports run in the background so the window keeps responding; editing resumes when the batch finishes. Each file's layers and assets save together, with no partially imported document exposed.
- **Paper clipboard:** Copy layers in Paper and paste on the Sheet canvas. Layer names, layout, text, SVGs, shaders and tokens come over as editable layers and variables, and pictures are saved in the design. Components become plain layers. The import report in the Export panel lists what was left out.
- **HTML:** Paste HTML directly on the canvas, choose **File → Import HTML…**, or open `.html` files from Export. Agents can write HTML via `writeHtml`.
- **Live websites:** See [Browser Capture](./browser-capture.md) for the Chrome extension and `captureWebsite` MCP tool.

## Comments and history

### Canvas review comments

- Press **C** (or right-click a layer → **Comment**) to pin a thread: click a layer or canvas point, drag a region, or `Shift`-drag a text range.
- Attach **Markup** drawings (Arrow, Box, Highlight, Freehand) or image attachments to comments and replies.
- Assign individual threads with an `@agent` mention, or use **Select for batch → Send … to agent** to group multiple pins into one request.
- Agents claim a thread, fix the design and resolve it. Undo works on their edits as on yours; reopen a thread from **Resolved** if it needs more.

### History

Every edit saves as an undoable transaction (undo/redo via `⌘Z` / `⇧⌘Z`). `⌘S` / `Ctrl+S` confirms where the design is saved.

Git is the only version history. Keep the design in a [project folder](./projects.md) and commit it with your code. **History** then shows uncommitted changes and every commit that touched the design. Use the split view icon to compare frames, or **Restore** to put a commit back on the canvas. See [Git and visual review](./git.md).

## Open Sheet in a browser

The web version is the desktop editor running in a browser. Your desktop library is the source of truth. Open Sheet to pair. After that, browsers and public links stay connected [while its window is closed](mcp-and-agents.md#when-sheet-is-closed), as long as **Stay connected when Sheet is closed** is enabled and the computer is on and online.

1. On the desktop home screen, click **Pair** beside search.
2. Optional: enable **Cloud sync for this code** to keep editing while the computer is off or offline. This generates a replacement code and lets [Cloudflare store temporary copies](legal/PRIVACY.md). Leave it off to use the live connection only.
3. Open [web.sheet.dipxsy.app](https://web.sheet.dipxsy.app) in your browser and enter the current code. It works once for up to 10 minutes. Closing the panel or choosing **New code** cancels the old code.

The browser signs out **seven days after pairing**, even if you use it every day. Pair again with a fresh code for another seven days. The interface follows the desktop language while connected and uses the last synced language while the desktop is away.

**A paired browser can open, change and delete every design in the library.** Pair only browsers you control. Click **Remove** to revoke a browser. The desktop refuses further edits immediately. Cloud access and undelivered edits for that browser are removed when the relay receives the change. This cannot take back anything already downloaded.

- Edits save to your library and appear on both sides as they are made. **Saved** in the corner means your library has the edit.
- With cloud sync, Sheet copies the active library in the background, including designs you haven't opened in the browser. **Saved to cloud** means Cloudflare has the edit. You can close the tab and reopen it within the session. Start Sheet with an internet connection within 30 days to deliver queued edits, even if the browser has signed out or closed. If a change no longer applies, use **Recover edits** in the design to download the rejected edits as JSON before they expire.
- While the desktop is unavailable, you can browse synced designs, create designs, change visibility and export the browser's current copy. Public links start reflecting visibility changes once Sheet reconnects. A confirmed offline deletion removes the design from the active list and archives it on reconnect rather than permanently deleting project files.
- Each snapshot, image or queued edit can be up to 4 MiB. The library can have up to 64 MiB of cached resources and 8 MiB or 1,024 edits pending. Larger or not-yet-synced items need the desktop. Browser-rendered exports may differ for GPU effects or unavailable images.
- **Offline**, **Saving…** or **Not saved** is not a receipt. If the browser loses internet access, cloud sync is off, a design wasn't cached or a limit is reached, keep the page open and reconnect. Edits that haven’t reached the desktop or cloud can be lost if the tab closes or the session ends.
- When two people change the same thing, the later save wins. An edit that no longer fits, such as one to a deleted layer, is undone with a message.
- Pictures, `.fig` and HTML files are uploaded from the computer the browser is on, and exports download to it. An edit can be up to 64 MB.
- Project folders, switching branches, comparing or restoring commits, Figma link import, component relinking, web-page prototype play, agent setup and updates stay on the desktop.

The browser needs WebGPU, which current versions of Chrome, Edge and Safari have. The first visit fetches the editor, about 20 MB. After that the browser keeps it, along with your list of designs, their thumbnails and the designs it has opened or fetched ahead, so later visits start from those copies and catch up with the desktop (or its cloud copy) in the background. Signing out or pairing again clears them. Settings has only Shortcuts there; accent and language follow the desktop.

### Let someone view a design

Open the design's **…** menu on the home screen and choose **Visibility → Public**, then **Copy design link**. You can also copy the address of the open design in your paired browser. Anyone with the link can view the design and follow changes, but cannot edit it, see your library or read comments or Git history. Do not put secrets in a public design: viewers can inspect the design data, styles and images they receive.

Designs start **Private**. Only your desktop and your own paired browsers can open them. Choosing **Visibility → Private** or archiving the design ends public access. It cannot erase copies already downloaded.

Agents can do the same over MCP: `shareDesign` makes a design public and returns its hosted view-only link, `listShares` lists public designs or checks one design, and `stopSharing` ends public access after confirmation. The link opens only the read-only viewer, never the loopback MCP server, and it stays live only while Sheet or its background MCP process connects to the relay.

## Exports and hand-off links

All exports are **one-way** (they do not create a two-way synced file).

Export a frame or card on its own to make it fill the browser viewport in HTML, JSX, or TSX. The same applies to an open page with one visible frame. Nested components keep their own layout. Add responsive rules to the design for changes such as stacking columns on phones.

Image and PDF exports use the artwork’s bounds on open pages. A bounded page keeps its own edges. Export starts with the selected frame or layer and names the file after it; choose **Page** for everything. Right-click a frame and pick **Export as PNG…** to skip the panel. Agents pass a `rootId`.

| Format | Where to use it | Behavior |
| --- | --- | --- |
| **PNG / JPG / WebP** | Export panel (WebP), layer presets PNG/JPG (1×/2×/3×), or MCP (`exportDesign`, `getWebScreenshot`) | GPU-rendered raster; WebP keeps alpha like PNG. Paper shaders render a still frame. |
| **SVG** | Export panel, layer presets or `exportDesign` with `svg` | Editable vector boxes, borders, gradients, shadows, blurs, icons, images, and text. On desktop with a usable GPU, shaders render as still pictures; without a GPU or on browser local fallback, shaders are omitted (the Export panel does not show omission notes, so check the exported file). Backdrop blur is omitted, and some apps ignore blend modes: use PNG, JPG, or WebP when those must stay visible. MCP `exportDesign` reports rasterized effects and omitted features in `warnings` (linked SVG image files rasterized as PNG are not listed). |
| **PDF** | Export panel, layer presets or `exportDesign` with `pdf` for one page | One flattened raster per page at the selected scale. For a [PDF deck over MCP](./mcp-and-agents.md#export-svg-or-pdf), use `format: "pdf-deck"` with ordered `rootIds` and a `.pdf` filename. |
| **HTML** | Export panel, right-click → **Copy as HTML**, or MCP (`exportDesign`) | Embeds local images. **Embed licensed fonts** packages supported Inter, IBM Plex Mono and Space Mono faces with notices. Agents can ask for Tailwind classes, whose browser script needs network access. |
| **React (TSX / JSX)** | MCP (`exportCode`, `exportDesign`) | CSS or Tailwind styling; keeps component props; embeds local images. |
| **JSON** | Export panel or MCP (`exportDesign`) | Exports the entire document (all pages); local assets stay references. |

### Hand-off links

Ask a connected agent for a local **hand-off link** (the `createHandOffLink` MCP tool) to give an external tool read-only access to one design's document (`sheet.design-handoff` schema v4), HTML/CSS, and assets at `http://127.0.0.1:4100/api/handoff/<token>` without requiring MCP. Tokens are HMAC-SHA256 signed with `handoff.key` (or `SHEET_HANDOFF_SECRET`) and expire after 7 days. A link opens only on this computer and cannot be revoked on its own; changing the signing secret invalidates every hand-off and browser Play link: delete `handoff.key`, or change `SHEET_HANDOFF_SECRET` if you set it (it takes precedence over the file), then restart every Sheet and `sheet-mcp` process.

Agents can get browser Play links the same way with `getPlayUrl`. Over stdio, both tools need Sheet (or an HTTP `sheet-mcp`) running on the same library to serve the link.

## Settings and keyboard shortcuts

Open Settings with `⌘,` (`Ctrl+,` on Windows/Linux):

- **General** includes appearance, accent color, app icon, interface size (80%–150% in 5% steps), and shared assets. Pick an icon thumbnail to change the running app and remember it on this device. Choose **Field Kit** to restore the default. The installed app and pinned shortcuts keep their original artwork.
- On macOS, **Always show editor title bar** is on by default. Turn it off to reveal the window controls and file switcher by moving the pointer to the top-left corner. Transparency follows the macOS Reduce Transparency setting. Windows and Linux offer a **Vibrancy** switch.
- **Agents:** Live local MCP server status and address, one-click configuration/repair for all nine supported agents, and **Install skill**.
- **Shortcuts:** In-app shortcut reference.
- **About:** Version, update checks (answered by a card in the bottom-right corner), the Check automatically toggle, and local SQLite database path with copy button.

### Key shortcuts

On Windows and Linux, substitute `Ctrl` for `⌘` and `Alt` for `⌥`.

| Context | Shortcut | Action |
| --- | --- | --- |
| **Workspace** | `⌘K` | Search designs |
| | `⌘S` | Save now and show where |
| | `⌘W` | Close design tab |
| | `⇧⌘E` | Export the selected layer as PNG (the page when nothing is selected) |
| | `⌘,` | Open Settings |
| | `⌘↩` | Toggle Play (when an interactive layer or frame is selected) |
| **Tools & canvas** | `V` / `H` / `F` / `R` / `P` / `T` / `C` | Select / Hand / Frame / Rectangle / Pen / Text / Comment |
| | `Space` + drag | Pan canvas |
| | `Z` + click (`⌥` zooms out) | Zoom about the pointer |
| | `Z` + drag | Marquee zoom to fit the dragged area |
| | `⌘+` / `⌘-` / `⌘0` | Zoom in / Zoom out / Zoom to fit |
| | `⇧0` | Actual size (100%) |
| | `N` / `⇧N` | Next / previous top-level frame |
| | `⌘` + right-click | Pick layer under pointer |
| | `Esc` | Deselect, exit text editing, or exit Play |
| **Layers** | `⌘Z` / `⇧⌘Z` | Undo / Redo |
| | `⌘C` / `⌘V` | Copy / Paste layers, Figma or Paper clipboard, or HTML |
| | `⌘D` | Duplicate |
| | `⌘G` / `⇧⌘G` | Group / Ungroup |
| | `]` / `[` | Bring forward / Send backward |
| | `⌫` | Delete selection |
| **Text & nudge** | `⌘B` / `⌘I` / `⌘U` | Bold / Italic / Underline |
| | `⌥⌘L` / `⌥⌘T` / `⌥⌘R` | Align left / center / right |
| | `Arrows` / `⇧Arrows` | Move free layers by 1 px / 10 px |
| | `⇧⌘>` / `⇧⌘<` | Increase / decrease font size (hold `⌥` for steps of 10) |
