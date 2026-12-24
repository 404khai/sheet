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
- **Icons:** Browse and search **6,990 Hugeicons** and **2,100 Lucide** icons in the virtualized Icons tab, or paste/edit raw SVG source via the SVG code dialog with live preview. Icons insert as editable vector `svg` nodes using `currentColor`.
- **Paper shaders:** Choose from **30 live GPU Paper shaders** (including `mesh-gradient`, `static-mesh-gradient`, `grain-gradient`, `swirl`, `voronoi`, `waves`, `god-rays`, `metaballs`, and more) in the Shaders tab. Ten of them, such as `halftone-dots`, `fluted-glass` and `liquid-metal`, work on a picture you give them with the `image` param. Customize colors, speed, and shader parameters live on the canvas.
- **Assets:** Drag and drop images onto the canvas or manage uploads in the **Assets** tab. Enable **Shared assets** in **Settings → General** to show uploads from every design in the Assets tab without changing design ownership.
- **Artwork placement:** Newly inserted icons, SVGs, and assets without an explicit target land clear of existing designs and the camera follows to reveal them; intentional canvas drops and explicit slot or paste targets are respected.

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

## Share a link

1. Install [cloudflared](https://developers.cloudflare.com/tunnel/get-started/) and sign in with [Cloudflare CLI](https://developers.cloudflare.com/cf/get-started/) using `cf auth login`. Sheet falls back to Wrangler if it cannot find a signed-in CF profile. Use `wrangler login` for that fallback. Your account needs an active domain, Zone Read, DNS Read and Write, and Tunnel Read and Write permissions.
2. Open the design, then select **Share**. Keep the default subdomain `sheet` or enter your own, such as `review`. Select the resulting address, such as `review.example.com`, and click **Set up & share**. Use one label of up to 63 letters, numbers or hyphens, starting and ending with a letter or number. Sheet creates a dedicated Cloudflare Tunnel and a proxied DNS record. If the address is taken, click **Edit address** and try another subdomain.
3. You can keep editing while Sheet connects. When **Sharing started** appears, click **Copy link**. Send the entire link, including the private share ID after `#`. Anyone with it receives the visible layers, styles and pictures for all pages. Guests see your drags and resizes as you work, and saved edits from agents automatically.
4. The panel collapses to **Live** and guest avatars in the bottom-right corner. Expand it with the chevron to see guests, copy the link, or **Stop sharing**. Closing a design tab revokes just that link. Quitting Sheet revokes all links. Guests may retain images they already received.
5. Next time, choose **Share → Start sharing** to create a fresh link at your saved address. Each design remembers its address. New designs use the last address you set up. Several open designs can share one connection. To pick another address, stop your active shares and select **Change**. The previous DNS record and tunnel stay in your account.

Guests can load pictures used by visible layers. The viewer won't fetch pictures from localhost or a private network. Import those pictures into the design before sharing if you want guests to see them.

### Let guests edit

Pick **Can edit** before **Start sharing**. Links are view-only otherwise, and an existing link never changes. Anyone with an edit link can change the design in their browser with the same canvas, inspector, layers, components, comments and shortcuts as the desktop. Edits save to your library and appear on both sides as they are made.

- An edit link sends the **whole** design, including hidden layers, components, interactions, export settings and comments. Send it only to people who should have all of that.
- **Saved** in the corner means your library has the edit. If your computer goes offline, guests can carry on in the open page, and their edits are sent when it is back. Closing the page first loses them; the browser warns before that.
- When two people change the same thing, the later save wins. An edit that no longer fits, such as one to a deleted layer, is undone with a message.
- Guests upload pictures, `.fig` and HTML files from their own computer, and exports download to it. An edit can be up to 64 MB.
- Other designs, project folders, switching branches, comparing or restoring commits, Figma link import, component relinking, web-page prototype play, agent setup and updates stay on the desktop.

The computer must stay online. Guests need a browser with WebGPU enabled, not a Sheet account. Drag or scroll with two fingers to pan in any direction. Pinch or hold Ctrl or ⌘ while scrolling to zoom around the pointer. Press **0** to fit the page. The browser draws the page and animates Paper shaders locally. Random guest names identify browser sessions.

For a Git project, select the branch in the sidebar to see **History**. Guests see the current branch, uncommitted changes and the commits that touched this design, including commit subjects and authors. They cannot switch branches or restore commits.

Sheet routes the address to a sharing server on `127.0.0.1:44107`. Keep that port free for Sheet. It stops the connector it launched when the last share closes. Never point a public tunnel at the MCP server on port 4100.

## Exports and hand-off links

All exports are **one-way** (they do not create a two-way synced file).

Export a frame or card on its own to make it fill the browser viewport in HTML, JSX, or TSX. The same applies to an open page with one visible frame. Nested components keep their own layout. Add responsive rules to the design for changes such as stacking columns on phones.

Image and PDF exports use the artwork’s bounds on open pages. A bounded page keeps its own edges. Export starts with the selected frame or layer and names the file after it; choose **Page** for everything. Right-click a frame and pick **Export as PNG…** to skip the panel. Agents pass a `rootId`.

| Format | Where to use it | Behavior |
| --- | --- | --- |
| **PNG / JPG / WebP** | Export panel (WebP), layer presets PNG/JPG (1×/2×/3×), or MCP (`exportDesign`, `getWebScreenshot`) | GPU-rendered raster; WebP keeps alpha like PNG. Paper shaders render a still frame. |
| **SVG** | Native Export panel / layer presets | Editable vector boxes, borders, gradients, icons, images, and text; shaders and blur require raster export. |
| **PDF** | Native Export panel / layer presets | Single-page flattened raster at the selected scale. |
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
- **Agents:** Live local MCP server status and address, one-click configuration/repair for all 7 supported agents, and **Install skill**.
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
