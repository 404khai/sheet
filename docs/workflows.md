# Editor Workflows

This guide covers the design, prototyping, import, collaboration, and export workflows built into the native Sheet desktop app on `main`.

## Design browser and workspaces

- On **Home**, create a design or search every project with `⌘K` / `Ctrl+K`. Choose [**Import**](./images/home-import.png) beside **Pair** to bring in a design from Figma, Paper, Sketch or Penpot. The **…** menu sorts by name or last edit and switches between grid and list.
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
- The Comments panel filters by page, author and text, and can jump to a thread's target.

Every layer in Sheet is a real web element styled with authored CSS — there is no opaque "code node" escape hatch.

- **Tools:** Select (**V**), Hand (**H**), Frame (**F**), Rectangle (**R**), Pen (**P**), Text (**T**), and Comment (**C**).
- To add a **frame**, click the [grid beside Rectangle](./images/frame-menu.png) or press `F` for common sizes. Choose [View more](./images/frame-picker.png) to browse all seven categories or search by name or size (`1920 × 1080`). Click a preset or use the arrow keys and Enter. Sheet selects the new frame on the current page and brings it into view. To wrap and clip existing layers, use **Object → Frame Selection**.
- Turn on **Show device frames** in either picker to see your work inside a [phone](./images/frame-duo.png), [tablet](./images/frame-tablet.png), [watch](./images/frame-watch.png), [laptop](./images/frame-macbook.png) or [monitor](./images/frame-imac.png). Sheet remembers the switch for future inserts. Existing frames stay as they are. Slides, paper, social media, Full HD and Wireframe always stay plain. The hardware sits outside the layer tree and the exported artwork keeps its screen dimensions.
- With **Select** (`V`), drag from empty canvas to select the top-level layers fully inside the box. Start on a blank part of a frame, including a nested frame, to select its direct children. Hold `Shift` before dragging to add siblings, or press `Esc` to cancel. Drag any selected layer to move the selection. To move the frame itself by its background, hold `⌘` (`Ctrl` on Windows and Linux) before dragging.
- Click to drill one level deeper into nested layers. `Shift`-click adds or removes sibling layers. `⌘` + right-click opens the layer picker under the pointer. Resize from any of the four corners (hold `Shift` to lock aspect ratio), adjust padding and gap directly with on-canvas handles, and drag inspector field labels to scrub numeric values.
- **Smart guides:** Move one free-positioned layer or several together to snap their outer edges and centre to siblings or the parent frame. In a row or column, drag between two neighbours to split the space evenly, or past them to repeat their gap. Pink guides show the alignment and label equal gaps in page points. Hold `Shift` after starting a move to lock it to one axis. When resizing, the edges you drag snap to sibling and parent edges and centres. Hold `Shift` on a corner to keep the aspect ratio instead. To suspend snapping during a move or resize, hold `⌘` (`Ctrl` on Windows and Linux) after starting the drag.
- **Layers tree:** Drag to reorder or nest layers (cycle-safe), fold/unfold subtrees (folded state persists), group/ungroup, and restack.
- **CSS and Taffy layout:** Full block, flexbox, and grid layout with `calc()`, `min()`, `max()`, `clamp()`, per-side borders, border radii, shadows, linear/radial/conic gradients (including tiled `background-size`), opacity, clipping, transforms, blur, `@container` queries, and inline rich text with horizontally padded inline boxes (badges/chips). The **CSS** section in the inspector lists every rule styling the selection, including `:hover` styles and `@keyframes`.
- **Design grids:** Select a frame, then press **+** in **Design grids** in the inspector. Choose **Grid** for squares, **Columns** for vertical bands or **Rows** for horizontal bands. Set the count, gutter and outer margin. **Stretch** divides the available space evenly. **Start**, **Center** and **End** use a fixed **Size**. If the bands do not fit, reduce the count, gutter, margin or size. Use the eye to hide one grid or **View > Design grids** (`Shift+G`) to toggle all grids. Older paired desktops preserve existing square grids but only understand squares. Update both ends before editing columns or rows.
- **Ruler guides:** Turn on **View > Rulers** (`Shift+R`). Drag from the top ruler for a horizontal guide or from the left ruler for a vertical guide. With **Select**, drag the line to move it or drag it back into its ruler to remove it. Turning rulers off hides the guides and stops snapping to them. Desktop guides are saved locally per page. In the web editor, guides last only for that session.
- **Snapping priority:** Visible ruler guides and column or row edges compete with sibling and parent alignments when moving or resizing, even inside a group on the frame. Only siblings define equal gaps. On each axis, square grids snap only when no alignment or equal gap is close enough. The **Pixel Grid** is a separate zoom aid.
- **View aids:** Grids and ruler guides never change the document and stay out of prototypes and exports. The View menu also lets you toggle **Pixel Grid** and hide or show the panels.

### Liquid Glass and vibrancy

Select a box and open **Effects → Material**. Choose **Liquid Glass** for a toolbar or the clear variant for a lens over imagery. Window, sidebar and popover vibrancy give larger surfaces different levels of frost. Choose **Light** or **Dark** and adjust **Background blur**. The design keeps its appearance when you change Sheet's theme.

Put a photograph, gradient or another layer behind the box. Move the box across it to see the backdrop change as you edit. A solid fill tints the material. **None** restores the original fill, and **Clear override** reveals a shared material again. Use equal corner radii for refraction.

See the [photo library](./images/native-materials-photos.png) and [listening room](./images/native-materials-player.png) on the canvas. Agents can set the [same material in CSS](../skills/sheet-design-guide/references/web-authoring.md#native-materials).

Browser Play and HTML, JSX and TSX exports use CSS tint and backdrop filters. To change presets with the viewport, set `-sheet-material: var(--panel)` on the box and change `--panel` in a media query. The same technique works with container queries and interaction states. Export the whole frame as PNG to keep the backdrop and glass refraction. SVG keeps the tint.

### Phone mockups

Agents get a mockup and an editable status bar automatically when they create an iPhone or Google Pixel preset. For manual inserts, turn on **Show device frames** in the frame picker. Select the phone frame and open **Design → Status bar** to edit the time, battery level, signal strength, Wi-Fi and icon colour. **Auto** uses the background under the clock and indicators. For photos, choose **Light** or **Dark**.

Let the background reach the screen edges and keep controls inside the dashed safe area. The mockup stays out of artwork exports. See [both devices](./images/phone-mockups.png), the [Pixel controls on a light ticket](./images/phone-status-bar.png) and the [iPhone controls on a dark running dashboard](./images/phone-dark-status.png).

## Variables, icons, shaders, and assets

- **Design variables and modes:** Author CSS custom properties and switchable variable modes (for example, Light/Dark themes) in the Variables panel or via MCP.
- **Icons:** Search **6,990 Hugeicons**, **2,100 Lucide** and **1,512 Phosphor** icons in the Icons tab. Use the library and style menus below search to preview Phosphor in thin, light, regular, bold, fill or duotone. Change a placed icon’s style in the Design tab. Choose SVG to paste and preview your own artwork. Icons insert as editable `svg` nodes using `currentColor`.
- **Paper shaders:** Choose from **30 live GPU Paper shaders** (including `mesh-gradient`, `static-mesh-gradient`, `grain-gradient`, `swirl`, `voronoi`, `waves`, `god-rays`, `metaballs`, and more) in the Shaders tab. Ten of them, such as `halftone-dots`, `fluted-glass` and `liquid-metal`, work on a picture you give them with the `image` param. Customize colors, speed, and shader parameters live on the canvas.
- **Assets:** Drag and drop images onto the canvas or manage uploads in the **Assets** tab. Agents can add a still PNG, JPEG or WebP with `uploadAsset` and place the returned URL separately. Enable **Shared assets** in **Settings → General** to show uploads from every design in the Assets tab without changing design ownership. Agents can retry a lost upload response by repeating the original `idempotencyKey`, design, name and image bytes.
- **Artwork placement:** Newly inserted icons, SVGs, and assets without an explicit target land clear of existing designs and the camera follows to reveal them; intentional canvas drops and explicit slot or paste targets are respected.

### Editing a shader fill

Select a shader and click its name under [**Fill**](images/shader-inspector.png) to open the [preset picker](images/shader-fill.png). You can also use the sparkle button beside **Fill** on a box. Try **Liquid metal**, choose a picture from Assets or upload one, then adjust the tint, scale and speed. Drag a slider or type a value. The canvas previews your changes. **Apply** saves them together in one undo step. **Cancel** or Escape discards the draft. Uploaded pictures stay in Assets.

Drag the percentage beside the shader name to fade just that fill. The eye hides it and the minus removes it. Both leave the box, its other backgrounds and its children in place. **Blend** sets the layer’s CSS blend mode.

Choose **Edit shader** or **Edit WGSL** for the [code editor](images/shader-code.png). The editable `shade(uv, t, res)` function receives coordinates from 0 to 1, the shader clock in seconds and the resolution in pixels. Use `base` for the preset’s straight-alpha sRGB colour or return your own `vec4f`. For example, this function fades a preset along its horizontal axis.

```wgsl
// @param name="amount" label="Fade" type="float" default=0.5 min=0 max=1
fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f {
    return vec4f(base.rgb, base.a * (1.0 - uv.x * u_params[0].x));
}
```

**Preview** checks the WGSL and updates the controls. Define up to eight `@param` lines. They map to `u_params` in order, starting at zero. Read a `color` as RGBA and a `float` or `bool` from `.x` (0 or 1 for a boolean). Fix any errors before applying. **Back to fill** keeps the draft open.

### Layer effects

Use the [plus beside Effects](images/shader-effects-menu.png) to add a drop or inner shadow, outer or inner glow, bevel and emboss, colour overlay, layer blur, background blur or noise. Click a row to [edit its settings](images/shader-effects.png). You can hide, show or remove each effect independently. Background blur needs visible artwork behind the layer.

Sheet stores the stack in `-sheet-effects`, separate from existing CSS filters and shadows. For a still that includes the shader and effects, export a PNG, JPG or WebP. Browser CSS alone cannot reproduce Sheet’s WGSL and named effect stack.

## Three.js scenes

Ask a connected agent to [build a scene](mcp-and-agents.md#build-a-threejs-scene). Resize and arrange the resulting layer like an image. In **Live**, drag across the scene to orbit the camera. Click or drag the scene first to activate its frame, then scroll over it to zoom; until then, scrolling pans the canvas. Switch to **Design** to restore the authored view. Automatic rotation respects reduced motion.

Select the scene or a frame that wraps just that scene. [**Export**](images/inspector-three.png) opens directly to **Export Three.js…**. Use **Preview** to check the TypeScript. For a web page that mixes a scene with other content, select the scene layer itself.

Save the `.ts` file, install `three` and its TypeScript declarations in your project, and give your canvas a CSS width and height. With a file named `scene.ts`, use `import mount from './scene'` and call `const dispose = mount(canvas)`. Call `dispose()` on unmount. If your app owns the render loop, import `createScene(aspect)` and call its returned `update(elapsedSeconds)` before rendering.

The canvas and image exports use a fast vertex-lit preview. The module uses the Three.js WebGL renderer, so lighting and specular highlights can differ.

## Component libraries

Open **Components** in the left panel. **This design** lists your local components, followed by [shadcn/ui](https://ui.shadcn.com) and any libraries you’ve added. Search covers all of them, including collapsed sections.

- **Create a custom library:** On desktop, choose **Add library → Create library**. Name it and select components from **This design**, or add them later. Search by name and use **Select all** or **Clear** on the matching rows. Click the selected count to review your choices. You can also right-click a component under **This design** and choose **Add to library…**. Choose **… → Edit library** to rename it or change its contents. Click or drag an entry to reuse it in any design on this computer. The library stores copies, so editing or deleting it won’t affect components already placed.
- **Browse:** In shadcn/ui and other registry libraries, click a component to see its variants, sizes and available examples drawn live, then click one to add it. In a custom library, clicking a component adds it right away. You can drag either onto the canvas.
- **Edit:** What you place is ordinary layers. Buttons, badges and other simple pieces stay linked, so you can switch their variant in the Design tab.
- **Browse registry libraries:** Choose **Add library → Browse libraries** on desktop or **Add library** in the browser to search shadcn’s directory or paste a registry link. Components that need a browser, such as cursor effects, are left out.
- **Manage registry libraries:** Open **…** beside a library to update or remove it. Designs keep the components they use. The built-in shadcn/ui library stays.
- **In a browser:** The web editor shares registry libraries with your computer, which must be running.

## Components and linked JSX/TSX code sync

### Visual components

- Create reusable components (highlighted in purple in Layers) with **props**, **variants**, and **slots**.
- In **Components → This design**, drag a component or click its insert button to place a linked instance.
- Expand an instance in Layers to override text, styles, or slot content.
- **Duplicate** preserves the component definition link (never copying a source call-site link). **Detach** removes the outer link only. **Reset** restores a single slot or the whole instance without moving it.

### Responsive components

Select a group or frame and choose **Create component**. In the Design inspector, choose **Responsive layout → +**. Pick a layer, a width or height condition and an action. **Row** and **Column** change the direction of a layout. **Hide** leaves the layer in the component and hides it while the condition matches.

For example, start with a vertical card. Set **Component layout** to **Row** when the width reaches 420 px. Add a second rule to hide the description at 419 px or less. Drag an instance’s edge to try both layouts. The inspector highlights matching rules based on the content box, which excludes padding and borders. Click a rule to edit it or **−** to remove it.

[See the same card at three sizes](images/responsive-components.png). Each instance keeps its own dimensions. Choose **All instances** before changing a shared style such as the corner radius. Selecting another layer returns to **This instance**. Size rules belong to the component and apply to all its instances.

### Pasting JSX or TSX

Copy a single named JSX or TSX function and choose **Components → + → Paste JSX or TSX**:

- Sheet parses and compiles supported JSX into native layers, props, and expression bindings in one undo step — **without executing JavaScript**.
- Paste child dependencies before components that reference them.
- Right-click any component in the library and choose **Copy as TSX** to copy it back out.

### Agent-assisted code sync

To link a Sheet component to a real source repository, ask a connected MCP agent to import and sync it:

1. The agent calls `sync` with `op:"importComponent"` to bring supported JSX from your project into Sheet as editable native nodes.
2. The agent calls `sync` with `op:"linkComponentUsage"` to link a placed instance to an unambiguous call site.
3. After editing in Sheet, click **Connect to code** or **Copy sync request** in the inspector and pick the sync scope: **This usage only**, **Shared component**, or **New variant**.
4. The agent calls `catalog` with `op:"previewComponentSync"` to propose scoped patches. Once you approve and the agent edits your project files, it calls `sync` with `op:"confirmComponentSync"` to verify the updated files and record the sync in Sheet.

Sheet runs no JavaScript runtime and never writes to your source files automatically. Only designs in an open [project folder](./projects.md) sync to files. See [web-authoring.md — Linked code components](../skills/sheet-design-guide/references/web-authoring.md#linked-code-components) for detailed rules and limits.

## Motion and Play

### Motion inspector

Select a frame to see [the transitions and animations inside it](images/inspector-motion.png). Click a child layer’s row to [see its controls](images/inspector-motion-layer.png). The inspector also lists prototype transitions, animation actions and automatic rotation in Three.js scenes.

Motion that runs only on hover, press or focus shows its trigger. A rule like `button:hover:active` appears under [**Hover + press**](images/inspector-motion-combined.png). Effects that already run on hover stay in the hover row.

The selected layer’s first CSS transition and animation have editable controls.

- Pick properties, easing curves, keyframes, and repeat counts from menus, or drag-to-scrub timing values.
- Save animation presets as reusable `@keyframes` rules.
- Preview transitions to `:hover` states and back whether the motion is authored inline or via CSS classes.

### Native Play and browser preview

A page with working controls, prototype interactions, interactive CSS or playable animations opens in **Live**. Blank and static designs open in **Design**. The switch appears at the top right of the canvas when the page has something to try, and always when it holds a phone or tablet screen.

[![Three weather screens in Live, with the Kyoto frame active and its expand button above it](images/live-canvas.png)](images/live-canvas.mp4)

[Watch the 17-second demo](images/live-canvas.mp4) to see all three frames respond, one expand and return, and the canvas switch back to layer editing.

- In **Live**, point at a frame to see its hover states, and click it or its name to use it. The first click on a control already works, and scrolling inside a frame starts after a click so the wheel keeps moving the canvas until then. Click another frame to try it alongside the first one. Form values, toggles and scroll positions stay in the session.
- Drag an empty part of the canvas to pan. Scroll over a list in the active frame to move through its content. Use a pinch or `⌘` + wheel to zoom the canvas.
- Click the expand arrows above the active frame or press `⌘↩` to see it on its own. In **Design**, selecting an interactive layer also gives you the expand arrows above its frame. The return arrows or `Esc` bring you back to the same canvas position and zoom. Reduce Motion skips the camera animation.
- Click or drag the switch to **Design** to resume editing. Pressing `Esc` from the live canvas also ends the session. Trying controls leaves the document and undo history unchanged.
- Test pointer hover and press, Tab focus traversal, timed `afterDelay` triggers, combined CSS states, resized `@container` query containers and frame-to-frame navigation.
- With a frame maximized, open **Browser previews** to launch **Open in browser** or **Compare**. Browser Play runs on a signed loopback URL (`/api/play/:token`) and refreshes whenever Sheet or an agent saves edits. **Compare** shows a native Sheet capture and the browser render side by side at the same size.
- **Phone** uses the frame’s width and the selected phone’s proportions. Long designs scroll vertically. A phone-sized frame without a preset uses iPhone proportions. Larger drawings default to `402 × 874` when you switch to Phone. You can also choose **Frame size**, **Tablet** (`820 × 1180`) or **Desktop** (`1440 × 900`).
- **UI kit controls:** Comboboxes, selects, menus, popovers, dialogs, tooltips, tabs, accordions, checkboxes, switches, radios and toggles from a UI kit work in both native and browser Play. What a closed control opens is a hidden layer beside it. Their motion comes too: opening and closing animations, transitions, loops, and what the `motion` package animates on load, hover and press. Place the **Closed** example of a dialog to open it from its button. Controls placed with an earlier version of Sheet have to be placed again.
- **No JavaScript execution:** Imported JSX layers play through Sheet's native interaction records and CSS engine, not a JS runtime.

### Try a mobile app on the canvas

Choose **Live** at the top right of the canvas. Phone and tablet presets offer the switch even with the casing hidden. Tap a control directly or use the expand arrows above the screen. Return to **Design** to discard the preview state and edit the same layers.

| [Watch the iPhone demo · 18 seconds](images/mobile-live-iphone.mp4) | [Watch the Pixel demo · 16 seconds](images/mobile-live-pixel.mp4) |
| --- | --- |
| [![Tide alerts, switches and a slider above the Liquid Glass tabs](images/mobile-live-iphone.png)](images/mobile-live-iphone.mp4) | [![A departure list with two saved trains, alerts on and a station name entered](images/mobile-live-pixel.png)](images/mobile-live-pixel.mp4) |
| Drag across a fixed tab bar and release on a tab to select it. Release outside the bar to cancel. | Swipe a list without tapping its rows. A vertical swipe starting on a switch scrolls the list. A horizontal drag moves the switch. |

Use native inputs for sliders and switches. A label can wrap its checkbox or reference it with `for`. For custom controls, use `aria-pressed` on a toggle button or `role="switch"` with `aria-checked`. A glass material gives a surface its appearance. Add a control or prototype action to define what a tap does.

To try a two-tab prototype, paste this HTML inside a phone frame. Each tab names its panel with `aria-controls`. The selection moves on release and the inactive panel stays hidden.

```html
<style>
  .modes { display:flex; padding:5px; border-radius:28px; -sheet-material:liquid-glass }
  .modes button { flex:1; height:44px; border:0; border-radius:22px; background:transparent }
  .modes [aria-selected=true] { background:#173653; color:white }
  .modes button:active { background:#407598; color:white }
</style>
<div style="padding:80px 24px; background:#dcecff; height:100%">
  <nav role="tablist" class="modes">
    <button role="tab" aria-selected="true" aria-controls="today">Today</button>
    <button role="tab" aria-selected="false" aria-controls="alerts">Alerts</button>
  </nav>
  <p id="today">High tide at 8:16 am</p>
  <div id="alerts" hidden>
    <label style="display:flex; align-items:center; gap:12px; height:64px">
      High tide <input type="checkbox" role="switch">
    </label>
    <input type="range" min="15" max="120" value="45" step="5" aria-label="Minutes before high tide">
  </div>
</div>
```

Live runs the editable Sheet design. Use [Expo](#expo-and-react-native) to try the exported React Native code on a device.

## Import designs and HTML

- **Figma clipboard:** Copy layers in Figma Design and paste directly on the Sheet canvas. If image fills are missing from clipboard data, import a local `.fig` file or a Figma link instead.
- **Local `.fig` file:** Save a local copy in Figma. On Home choose **Import → Figma → Choose .fig file…**. You can also drop the file onto the canvas or choose **File → Import Figma File…**. Figma pages become Sheet pages, auto layout maps to CSS flexbox, text stays editable, vectors convert to SVG, and supported components/instances and variable modes remain linked.
- **Figma link:** Choose **Import → Figma** on Home or **File → Import Figma Link…** in the editor and paste a Figma design or layer (`node-id`) URL. Enter a Figma personal access token with `file_content:read` scope in the dialog, or leave the field blank to use the `FIGMA_TOKEN` environment variable. Sheet sends the token directly to Figma's API for that import only ([Figma token docs](https://developers.figma.com/docs/rest-api/personal-access-tokens/)).
- **Import destination:** Importing from Home creates a new design; importing with a design open adds to the active design in a single undo step. Review the import report in the Export panel for layout counts, omissions, or approximations. It says when an import contains no Auto Layout, and names the layers whose Auto Layout (such as grids) was imported with fixed positions.
- **Import progress:** The import dialog names the current file and stage and shows elapsed time. Applying layers and components shows a percentage of completed design changes for that stage. Reading, preparing, saving, and preparing the page show an indeterminate indicator when no reliable total is available. Imports run in the background so the window keeps responding; editing resumes when the batch finishes. Each file's layers and assets save together, with no partially imported document exposed.
- **Public Paper links** are available on desktop. Choose **Import → Paper** on Home or **File → Import Paper Link…** in the editor. Paste a public `https://app.paper.design/file/…` link and choose **Import**. Sheet copies every page, even when the link points to a selection. Home creates a design. With a design open, you can undo the entire import in one step. The [imported pages](./images/paper-posters.png) are a one-time copy. Components become [editable layers](./images/paper-text.png). Sheet saves pictures with the design and omits any it cannot save locally. Check **Export** for import notes and add missing pictures from your computer.
- **Paper clipboard:** Copy layers in Paper and paste on the Sheet canvas. Layer names, layout, text, SVGs, shaders and tokens come over as editable layers and variables, and pictures are saved in the design. Components become plain layers. The import report in the Export panel lists what was left out.
- Choose **Import → Sketch** on Home and select a `.sketch` file. In the editor, use **File → Import Sketch File…**. Check **Export** for any unsupported effects.
- Choose **Import → Penpot** on Home or **File → Import Penpot File…** in the editor. The `.penpot` reader accepts the verbose archive layout (manifest version 1), including boards, groups, rectangles, circles and text. Compact manifests (versions 2 and 3) are unsupported. Sheet skips files with no editable layers and keeps the successful imports in the batch.
- **HTML:** Paste HTML directly on the canvas, choose **File → Import HTML…**, or open `.html` files from Export. Agents can write HTML via `writeHtml`.
- **Live websites:** See [Browser Capture](./browser-capture.md) for the Chrome extension and the MCP `captureWebsite` operation.

## Comments and history

### Canvas review comments

- Press **C** (or right-click a layer → **Comment**) to pin a thread: click a layer or canvas point, drag a region, or `Shift`-drag a text range.
- Attach **Markup** drawings (Arrow, Box, Highlight, Freehand) or image attachments to comments and replies.
- Assign individual threads with an `@agent` mention, or use **Select for batch → Send … to agent** to group multiple pins into one request.
- Agents claim a thread, fix the design and resolve it. Undo works on their edits as on yours, newest first, while the design is open in the desktop app; reopen a thread from **Resolved** if it needs more.

### History

Every edit saves as an undoable transaction (undo/redo via `⌘Z` / `⇧⌘Z`). `⌘S` / `Ctrl+S` confirms where the design is saved.

Git is the only version history. Keep the design in a [project folder](./projects.md) and commit it with your code. **History** then shows uncommitted changes and every commit that touched the design. Use the split view icon to compare frames, or **Restore** to put a commit back on the canvas. See [Git and visual review](./git.md).

## Open Sheet in a browser

The web version is the desktop editor running in a browser. Your desktop library is the source of truth. Open Sheet to pair. After that, browsers and public links stay connected [while its window is closed](mcp-and-agents.md#when-sheet-is-closed), as long as **Settings → Agents → Allow Sheet MCP to run in the background** is enabled and the computer is on and online.

1. On the desktop home screen, click **Pair** beside search.
2. To keep editing while the computer is off or offline, enable **Cloud sync for this code**. This lets [Cloudflare store temporary copies](legal/PRIVACY.md). You can change this setting until the browser pairs, even after copying the code. Each new code starts with cloud sync off.
3. Open [web.usesheet.xyz](https://web.usesheet.xyz) in your browser and enter the current code. It works once for up to 10 minutes. Closing the panel or choosing **New code** cancels the old code.

The browser signs out **seven days after pairing**, even if you use it every day. Pair again with a fresh code for another seven days. The interface follows the desktop language while connected and uses the last synced language while the desktop is away.

To log out sooner, choose **Log out…** in the **…** menu on the home screen or in the **File** menu. Sheet ends the pairing and tries to remove this browser’s copies. If cleanup fails, the pairing screen warns you. Reload to retry or clear this site’s data in your browser. With cloud sync this also works while your computer is off. Without it, a computer that is off can't be told. The browser says so and can log out **only here**; remove it in **Pair** once the computer is back.

**A paired browser can open, change and delete every design in the library.** Pair only browsers you control. Click **Remove** to revoke a browser. The desktop refuses further edits immediately. Cloud access and undelivered edits for that browser are removed when the relay receives the change. This cannot take back anything already downloaded.

- Edits save to your library and appear on both sides as they are made. **Saved** in the corner means your library has the edit.
- Without cloud sync, keep Sheet running on your computer. If the connection drops, keep the page open until your edits save. The page reconnects automatically. Click **Offline** to retry immediately.
- With cloud sync, Sheet copies the active library in the background, including designs you haven't opened in the browser. **Saved to cloud** means Cloudflare has the edit. You can close the tab and reopen it within the session. Start Sheet with an internet connection within 30 days to deliver queued edits, even if the browser has signed out or closed.
- If the desktop rejects a change, choose **… → Recover edits** on the web home screen. This downloads rejected edits and attachments as JSON, including edits to deleted designs. It won’t restore a deleted design. For a large recovery, choose a file from the list. Open **Recover edits** again for each remaining file. You can retry one file independently. If **Recover edits** appears inside an open design, it downloads just that design’s edits. After logging out, pair again with cloud sync enabled. The 30-day deadline runs from when the cloud accepted each edit.
- While the desktop is unavailable, you can browse synced designs, create designs, change visibility and export the browser's current copy. Public links start reflecting visibility changes once Sheet reconnects. A confirmed offline deletion removes the design from the active list and archives it on reconnect rather than permanently deleting project files.
- Each snapshot, image or queued edit can be up to 4 MiB. Each library can cache up to 64 MiB and queue up to 8 MiB or 1,024 edits. Pending and rejected edits together have a recovery limit of 32 MiB or 4,096 edits across all paired browsers. Downloading a file leaves the cloud copy available until its deadline. If the cloud fills up, keep the page open and reconnect the desktop to save directly. Larger or not-yet-synced items need the desktop. Browser-rendered exports may differ for GPU effects or unavailable images.
- **Offline**, **Saving…** or **Not saved** is not a receipt. If the browser loses internet access, cloud sync is off, a design wasn't cached or a limit is reached, keep the page open and reconnect. Edits that haven’t reached the desktop or cloud can be lost if the tab closes or the session ends.
- When two people change the same thing, the later save wins. An edit that no longer fits, such as one to a deleted layer, is undone with a message.
- Pictures, `.fig` and HTML files are uploaded from the computer the browser is on, and exports download to it. An edit can be up to 64 MB.
- Project folders, switching branches, comparing or restoring commits, Figma and Paper link imports, component relinking, web-page prototype play, agent setup and updates stay on the desktop.

The browser needs WebGPU, which current versions of Chrome, Edge and Safari have. The first visit fetches the editor, about 10 MB. Your designs show while it does, and you can already choose one to open. After that the browser keeps it, along with your list of designs, their thumbnails and the designs it has opened or fetched ahead, so later visits start from those copies and catch up with the desktop (or its cloud copy) in the background. Sheet tries to clear these copies when you log out or pair again. Settings has only Shortcuts there; accent and language follow the desktop.

### Let someone view a design

Open the design's **…** menu on the home screen and choose **Visibility → Public**, then **Copy design link**. You can also copy the address of the open design in your paired browser. Anyone with the link can view the design and follow changes, but cannot edit it, see your library or read comments or Git history. Do not put secrets in a public design: viewers can inspect the design data, styles and images they receive.

Designs start **Private**. Only your desktop and your own paired browsers can open them. Choosing **Visibility → Private** or archiving the design ends public access. It cannot erase copies already downloaded.

Agents can do the same over MCP: `design` with `op:"shareDesign"` makes a design public and returns its hosted view-only link, `context` with `op:"listShares"` lists public designs or checks one design, and `stopSharing` ends public access after confirmation. The link opens only the read-only viewer, never the loopback MCP server, and it stays live only while Sheet or its background MCP process connects to the relay.

## Exports and hand-off links

All exports are **one-way** (they do not create a two-way synced file).

An ordinary frame exported on its own fills the browser viewport in HTML, JSX, or TSX. The same applies to an open page with one visible frame. A resized component instance keeps its own dimensions and drops the canvas offsets. Its CSS container queries travel with it, so changing the size again in the browser still switches layouts.

The [page inspector](images/inspector-page.png) shows **Design**, **Comments** and **History**. Select a layer or frame to reveal **Export**. For a [web design](images/inspector-web.png), choose **Image** or **Code**. The file starts with the selected layer’s name. Choose **Page** to export the current page.

Image and PDF exports use the artwork’s bounds on open pages. A bounded page keeps its own edges. Right-click a frame and pick **Export as PNG…** to skip the panel. Agents pass a `rootId`.

| Format | Where to use it | Behavior |
| --- | --- | --- |
| **PNG / JPG / WebP** | Export panel (WebP), layer presets PNG/JPG (1×/2×/3×), or MCP (`exportDesign`, `getWebScreenshot`) | GPU-rendered raster; WebP keeps alpha like PNG. Paper shaders render a still frame. |
| **SVG** | Export panel, layer presets, right-click **Copy as SVG**, or `exportDesign` with `svg` | SVG 1.1 keeps supported shapes, gradients, shadows, blurs, icons and text editable. Smooth conic gradients and blended backgrounds become images. Shaders become still images on a desktop with a usable GPU. Without one, or when the browser renders locally, shaders are omitted. Backdrop blur is omitted and some apps ignore blend modes. Use PNG, JPG or WebP when those effects must stay visible. |
| **PDF** | Export panel, layer presets or `exportDesign` with `pdf` for one page | One flattened raster per page at the selected scale. For a [PDF deck over MCP](./mcp-and-agents.md#export-svg-or-pdf), use `format: "pdf-deck"` with ordered `rootIds` and a `.pdf` filename. |
| **HTML** | Export panel, right-click → **Copy as HTML**, or MCP (`exportDesign`) | Embeds local images. **Embed licensed fonts** packages supported Inter, IBM Plex Mono and Space Mono faces with notices. Agents can ask for Tailwind classes, whose browser script needs network access. |
| **Three.js (.ts)** | Export panel or MCP (`format: "three"`) | One scene with orbit, zoom, optional spin and cleanup. PNG, JPG, WebP, SVG and PDF capture the authored still. |
| **React (TSX / JSX)** | [**Export → Code → React**](images/responsive-react.png) for TSX, or MCP (`exportCode`, `exportDesign`) | Preview, copy or save TSX with component props, size rules and embedded images. MCP also offers JSX and Tailwind. |
| **Expo / React Native** | **Export → Code → Expo** or [MCP](./mcp-and-agents.md#export-an-expo-project) | Mobile screens only. Save an Expo project ZIP or copy a standalone TSX module with embedded artwork. |
| **JSON** | Export panel or MCP (`exportDesign`) | Exports the entire document (all pages); local assets stay references. |

The file name and output illustration update with your choices. Use **Preview** to replace the illustration with the image or a syntax-highlighted sample of the generated code. Expand **Font substitutions** or **Export checks** to see details. Save and copy stay at the bottom of the inspector as you scroll.

### Expo and React Native

Select a visible top-level phone or tablet frame and open [**Export → Code → Expo**](./images/export-expo.png). Sheet recognizes device frames, phone-shaped custom frames and mobile presets. A desktop, watch, poster or nested layer won't offer this format. Select the outer frame even when its casing is hidden. For older landscape tablets whose dimensions match a desktop, restore the original preset name (for example, `Google Pixel Tablet`) if Expo is missing.

- **Selection** starts on that screen and follows links to other mobile frames on the same page.
- **Page** includes only the mobile frames on that page. Multiple screens open in a picker.
- **Preview** shows the start of the TSX. **Copy TSX** puts the complete module, including inline images, on the clipboard. Install the packages listed at the top in your existing Expo app. The default component can serve as your app entry point. If you already have a navigator, register the individual screen functions with it and keep your own navigation container.
- **Export ZIP…** packages the project with local artwork. Unzip it, run `npm install` and `npm start` in the project folder, and open it on iOS or Android. Run `npm run typecheck` after editing.

Edit the screen functions and React Native styles in `App.tsx`. They use measured positions scaled to the device width, native scrolling, safe areas, inputs and supported prototype actions. The [same design running in Expo Go on Android](./images/export-expo-android.png) uses the device’s own status bar. Sheet’s simulated clock, camera, battery and signal indicators stay on the canvas. Imported status-bar groups explicitly named at the top of a screen are omitted too. Review text wrapping with the device fonts. Icons and pictures become PNGs. Add remote images to Assets before exporting.

Timed actions start when a screen opens. Changing the visible content keeps the original deadlines. An interaction that changes another screen’s layers needs shared state in your app. Sheet flags these interactions and missing artwork in `export-notes.json` and in comments above the copied TSX.

For long settings lists, prefer native inputs such as `<input type="checkbox" role="switch">`. Each one keeps its own value on the device. Custom ARIA toggles can require a separate layout for every combination. If they exceed the export budget of 24 states per screen or 4,096 layers per project, Sheet retries with those inferred toggles static and reports a warning. They still work in Live.

Sheet generates this code on request. Changes to exported files stay in the Expo project.

### Copy or export SVG

Right-click **Copy as SVG** to copy one layer or several together, without grouping. Sheet keeps their positions and crops the SVG to their combined artwork, with no stage background. With nothing selected, right-click blank canvas and choose **Copy as SVG** (or press your assigned shortcut) to copy the current page with its stage. The command has no shortcut by default. You can assign one in **Settings → Keyboard shortcuts**.

In **Export → Image → SVG**, **Export SVG…**, **Copy SVG** and **Preview** use the same **Selection** or **Page** area. The right-click command always follows the selection instead. **Outline text** converts glyphs to paths where possible for files, layer presets and copies in this tab. Leave it off for editable text. **Raster scale** affects embedded raster effects (minimum 2×), not the SVG dimensions.

Sheet prepares the artwork in the background. The status message and **Last SVG export** in the panel report what the renderer flattened or left out. A saved file's notes come from the render that produced that file, not the preview. Copy offers both SVG artwork and plain text markup. If a browser accepts only text, or the desktop SVG exceeds 32 MiB, use **Export SVG…** for a file.

For MCP, check `exportDesign`'s `warnings` for rasterized effects and omitted features. Linked SVG image files rasterized as PNG are not listed.

### Hand-off links

Ask a connected agent for a local **hand-off link** (`design` with `op:"createHandOffLink"`) to give an external tool read-only access to one design's document (`sheet.design-handoff` schema v4), HTML/CSS, and assets at `http://127.0.0.1:4100/api/handoff/<token>` without requiring MCP. Tokens are HMAC-SHA256 signed with `handoff.key` (or `SHEET_HANDOFF_SECRET`) and expire after 7 days. A link opens only on this computer and cannot be revoked on its own; changing the signing secret invalidates every hand-off and browser Play link: delete `handoff.key`, or change `SHEET_HANDOFF_SECRET` if you set it (it takes precedence over the file), then restart every Sheet and `sheet-mcp` process.

Agents can get browser Play links by calling `inspect` with `op:"getPlayUrl"`. Over stdio, both operations need Sheet (or an HTTP `sheet-mcp`) running on the same library to serve the link.

## Settings and keyboard shortcuts

Open Settings with `⌘,` (`Ctrl+,` on Windows/Linux):

- **General** includes appearance, accent color, app icon, interface size (80%–150% in 5% steps), and shared assets. Pick an icon thumbnail to change the running app and remember it on this device. Choose **Field Kit** to restore the default. The installed app and pinned shortcuts keep their original artwork.
- On macOS, **Always show editor title bar** is on by default. Turn it off to reveal the window controls and file switcher by moving the pointer to the top-left corner. Transparency follows the macOS Reduce Transparency setting. Windows and Linux offer a **Vibrancy** switch.
- **Agents** lets you [set up or repair connections](./mcp-and-agents.md#connecting-supported-agents) for all nine supported clients, check the shared HTTP endpoint or the on-demand stdio launcher, and install the Sheet Design Guide.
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
| | `⌘↩` | Maximize the active or selected interactive frame, or return to the canvas |
| **Tools & canvas** | `V` / `H` / `F` / `R` / `P` / `T` / `C` | Select / Hand / Frame / Rectangle / Pen / Text / Comment |
| | `Space` + drag | Pan canvas |
| | `Z` + click (`⌥` zooms out) | Zoom about the pointer |
| | `Z` + drag | Marquee zoom to fit the dragged area |
| | `⌘+` / `⌘-` / `⌘0` | Zoom in / Zoom out / Zoom to fit |
| | `⇧0` | Actual size (100%) |
| | `N` / `⇧N` | Next / previous top-level frame |
| | `⌘` + right-click | Pick layer under pointer |
| | `Esc` | Return from a maximized frame, leave Live, deselect or finish editing text |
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
