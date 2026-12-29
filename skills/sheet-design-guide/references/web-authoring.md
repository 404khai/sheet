# Authoring in the web-native model

Route operation names through the [tool mapping](mcp-tools.md#tool-mapping).
See [web schema](web-schema.md) for transactions and
[design craft](design-craft.md) for visual judgment.

## Contents

- [The mental model](#the-mental-model)
- [Write HTML into a design](#write-html-into-a-design)
- [Pages and naming](#pages-and-naming)
- [Set up the system first](#set-up-the-system-first)
- [Layout with flex and grid](#layout-with-flex-and-grid)
- [Responsive rules](#responsive-rules)
- [States and motion](#states-and-motion)
- [Components](#components)
- [Icons](#icons)
- [Native materials](#native-materials)
- [Shaders](#shaders)
- [Images and assets](#images-and-assets)
- [Semantics and accessibility](#semantics-and-accessibility)

## The mental model

A design is an editable tree of HTML and SVG nodes with authored CSS. Use
real tags: `header`, `nav`, `main`, `section`, `h1`–`h3`, `p`, `a`, `button`,
`ul`, `img`, `form`, `input`. Sheet computes styles, lays out through Taffy
and paints with Rune. It is **not Chromium**. A CSS declaration can survive
import without painting as expected. Prefer simple, explicit properties and
compare the native screenshot with browser output when both matter.

Split styling between two places:

| Put it in | When |
|---|---|
| Node `styles` (inline) | A one-off value on one element |
| A stylesheet rule | Anything shared, themed, responsive, or stateful: classes, media/container queries, `:hover`, `:focus-visible`, `@supports`, keyframes |

Default to classes for repeated things. Inline `styles` cannot express pseudo
classes or conditions. They can also mask a later responsive rule.

## Write HTML into a design

`writeHtml` imports plain HTML and optional `<style>` in one undoable step.
Build a screen in one write when it fits. On a long page, split at section
boundaries and reuse the shell's `namedIds` and shared CSS. Pass
`preview:"frame"` to keep working or `preview:"final"` to finish with a
complete frame PNG. Inspect the result before making another edit.

```json
{
  "designId":"D","expectedRevision":1,"idempotencyKey":"activity-shell-1",
  "parentId":"F","label":"Add activity shell",
  "html":"<style>:root{--ink:#172523;--paper:#faf8f1}.activity{display:flex;flex-direction:column;gap:12px;width:100%;height:100%;padding:24px;box-sizing:border-box;color:var(--ink);background:var(--paper)}.bar{display:flex;align-items:center;gap:8px}.tick{width:6px;background:currentColor}</style><main class='activity' data-name='Activity'><header class='bar' data-name='Header'><sheet-icon name='activity' size='20'/>Activity<i class='tick' data-sheet-repeat='height:8 24 12 32'/></header></main>"
}
```

- `<sheet-icon name='search' size='18'/>` expands into the same editable SVG
  as inserting a bundled icon. Defaults are Lucide and 24 px. For Hugeicons
  use `library='hugeicons'`; for Phosphor `library='phosphor'`, with
  `variant='thin|light|regular|bold|fill|duotone'`. Check unfamiliar names with `searchIcons`.
- Turn an empty `i`, `b`, `div` or `span` into independent sibling layers with
  `data-sheet-repeat='6'` or `data-sheet-repeat='width:10% 30% 60%'`.
  Only `class`, `style` and `data-name` may accompany it (1 KiB combined).
  Use space-separated nonnegative widths or heights in px (default) or %.
  The generated size overrides that inline dimension. Each layer counts
  toward the 5,000-node import limit. Export contains ordinary elements.

Here's a **section** inside an existing shell, assuming the variables exist:

```json
{
  "designId":"D","expectedRevision":7,"idempotencyKey":"add-pickup-details-1",
  "parentId":"S","label":"Add pickup details","cssScope":"local",
  "html":"<style>.pickup-note{display:flex;gap:var(--gap);justify-content:space-between;color:var(--ink)}</style><section class='pickup-note' data-name='Pickup'><strong>Collect at counter 4</strong><span>Ready at 12:40</span></section>"
}
```

- Pass the `revision` you last read as `expectedRevision` and a fresh
  `idempotencyKey` per intended write; retrying with the same key after a lost
  response replays the original result instead of inserting a second section.
- Choose **one placement**: `parentId` appends inside an element, `pageId`
  appends directly to a named page, `replaceId` replaces a subtree. Without
  one, page-level elements become separate top-level objects on Page 1.
- The response includes `rootIds`, `revision`, `nodes`, `rules` and `warnings`.
  An HTML `id` or `data-name` is **not** a Sheet node ID. Get nested IDs via
  the returned `namedIds` for up to 32 distinct `data-name` labels, or use
  `getTreeSummary` for other IDs. Save `stylesheetIds` for later edits.
- Allow up to 5,000 imported nodes per write.
  `cssScope:"local"` restricts new selectors to the inserted elements
  and their descendants; `:root` binds to the new roots. Wrap bare text in an
  element. Keyframes require shared CSS. Existing rules still cascade in.
  The default `cssScope:"global"` appends rules to `Imported CSS` across
  the design, even with a parent or replacement target. Use it only for
  intentional shared changes. For later edits, patch the original rule.
- Use explicit CSS, not JSX, utility classes without definitions, external
  stylesheets, scripts, event handlers or remote font imports. Inspect
  warnings for dropped content or component props. For interactive behavior,
  use [prototype records](prototypes.md), not inline scripts.

### Repeated rows

If the live `writeHtml` description includes `rows:`, write the repeated
structure once. Each row becomes separate, editable layers. For example,
the following creates two buttons with different icons and text.

```html
<nav>
  <button data-sheet-repeat="rows:Search|search;Save|bookmark" data-name="{0}">
    <sheet-icon name="{1}" size="18"/>{0}
  </button>
</nav>
```

Separate rows with `;` and cells with `|`. Reference every column by its
zero-based index, starting at `{0}`. Each row must have the same number
of cells. Use ordinary HTML for values containing either separator.
Cells fill text and attribute values once. A cell cannot complete an HTML
entity in the template. With cell `#65`, `&{0};` displays the literal `&#65;`.

Use lowercase HTML with `class`, `style`, `data-name`, `title` or `aria-label`.
Icons also accept `name`, `library`, `variant`, `size` and `stroke-width`.
Only numbers can fill inline style placeholders. Keep units in the template,
as in `style="height:{1}px"`. Put shared rules in `<style>` outside the group.
Leave out IDs, nested repeats and component tags. A group can have up to
128 rows with up to 16 cells each. A template text node can contain up to
5,120 bytes before entity decoding. After substitution, keep each decoded
text node and each layer's combined attributes within 1 KiB of UTF-8.
Expanded layers count toward the import limit.

## Pages and naming

Page 1 starts empty and has no edge. For an independent variant, pass
`cssScope:"local"` and reuse existing tokens and components. For custom
placement, call `design` with `op:"createFrame"` and a preset or dimensions.
Write inside the returned `frameId`. Omit `left` and `top` to find free
space, or set one to align a row or column. Supplying both sets the exact
position and can cover existing work. Use canvas coordinates from
`getComputedStyles` when a specific location is requested. On open pages
negative values place frames left of or above the origin.

For a small single-element graphic or standalone card, you can also omit
`parentId`, `replaceId` and root insets in `writeHtml` so Sheet places that
sized root in free space on the page.

Extra pages (`createPage`) are for
separate canvases, not adjacent screens. Use `open: true` for an unbounded
page, or size a bounded page to fit its frames. Each has its own layers;
rules and tokens can still affect other pages.

Name layers you will want to find again with `data-name` (`"Nav"`, `"Hero"`,
`"Pricing card"`). Unnamed frames show as "Frame" and text shows its own copy.

### Phone mockups

When the live `writeHtml` schema includes `preset`, create a frame and its
content in one undoable step. Use the requested phone or default to
`iPhone 18 Pro` (402 × 874, safe top/bottom 62/34 px) or `Google Pixel 11`
(412 × 924, 60/24 px). `name` labels the frame. Use `pageId` for another page.
Omit `parentId` and `replaceId` when creating a preset. For example, this
section starts a new screen.

```json
{"designId":"D","expectedRevision":0,"idempotencyKey":"wallet-1","preset":"iPhone 18 Pro","name":"Wallet","statusBar":{"tone":"light"},"html":"<main data-name='Wallet body' style='height:100%;box-sizing:border-box;padding:78px 24px 48px;background:#123734;color:white'>Wallet</main>","preview":"frame"}
```

The response gives the enclosing `frameId` and the content's `rootIds`.
For a later append or replacement, omit `preset`, `name` and `statusBar`
and target the existing layer. With an unfamiliar safe area, explicit
coordinates or an older server, use `createFrame` first and pass its
`frameId` as `parentId` to `writeHtml`. Both paths support inline-size
container queries and include the device, camera and editable status bar.

Read `device.safeArea` from the response. Fill the entire screen with the app
background. Apply the top inset once inside the header and the bottom inset
once below the last control. For example, on the Pixel, 60 px above content
plus 12 px of breathing room means 72 px of header padding. Keep the clock,
connection icons and camera clear. Check both ends of the bar in the final
preview, especially over a photo. Never add duplicate system UI.

The default icon colour adapts to solid and linear-gradient headers. For a
dark photograph you can specify light icons when creating the frame.

```json
{"designId":"D","preset":"Google Pixel 11","statusBar":{"tone":"light","time":"9:30","battery":86,"signal":4,"wifi":true}}
```

Designers can select the frame and edit **Design → Status bar**. Agents can
use a [transaction](web-schema.md) to change a single frame attribute. Valid
suffixes for `data-sheet-status-` are `time` (0:00–23:59), `battery` (0–100),
`signal` (0–4), `wifi` (`on` or `off`) and `tone` (`auto`, `light` or `dark`).
Use strings, or `null` to reset an override.

```json
{"type":"node.patch","id":"F","patch":{"kind":"element","attributes":{"data-sheet-status-tone":"light"}}}
```

For a frame bound to a component, use `instance.setOverride` with an
`attributes` override on the live node. Keep existing attributes and
properties, including placement. If the current override is
`custom-properties`, clear it with `instance.clearOverride` first in the
same transaction and carry its properties into the new override.

## Set up the system first

`listVariables` returns `variables` and `modes`. Reuse them first. To extend
an existing theme call `edit` with `op:"setVariables"`.

```json
{
  "op":"setVariables","designId":"D",
  "variables":{"paper":"#F8FAF7","ink":"#142821","gap":"12px","label":"600"},
  "modes":{"dark":{"paper":"#142821","ink":"#F8FAF7"}}
}
```

Pass bare names, then reference `var(--paper)` etc. in CSS. Use short names
starting with a letter, followed by letters, digits, hyphens or underscores.
Give dimensions units. New variables go on `:root`; existing ones change
where declared. `rename: {"ink":"text"}` rewrites references. `null` deletes
a token; `deleteModes` removes named modes. Check all uses before changing
shared values.

Modes override base variables. Put `data-theme="dark"` on a frame or wrapper
for a persistent variant, or use `setVariableMode` in Play. Capture each
authored mode and check contrast separately. Use available fonts with a
fallback stack. Set typography on the content shell and explicitly style
headings, paragraphs and controls where defaults affect the result.

## Layout with flex and grid

- `createFrame` gives a positioned white box with fixed width and height and
  `overflow: hidden`. Give the inner `main` a background, `width:100%`,
  `box-sizing:border-box` and `min-height:100%` for a page or `height:100%`
  for a viewport. `page.resize` doesn't resize a frame.
- For a centered column, use a full-width section with padding around an
  inner `max-width` and `margin:0 auto`. Set `box-sizing:border-box` on
  padded elements that have an explicit width.
- Rows: `display: flex; gap`. Card grids: `display: grid;
  grid-template-columns: repeat(auto-fit, minmax(240px, 1fr)); gap`.
- For a header, scroll area and persistent footer use a column flex shell.
  Keep header and footer from shrinking and set `flex:1;min-height:0;overflow:auto`
  on the middle region. Check scroll behavior in Play. For a long static page,
  measure the final content extent and adjust frame height intentionally.
- Reserve `position: absolute` for badges, overlays, and decorative layers; give
  the parent `position: relative`.
- Right-to-left (Hebrew, Arabic): put `dir="rtl"` on the root, not
  `row-reverse` on every row. Rows, grids, `text-align: start` and logical
  properties (`margin-inline-start`, `padding-inline`, `inset-inline-end`) then
  mirror as in a browser. Wrap embedded LTR runs (numbers with signs, codes) in
  `<bdi>` (direction from its text) or give them both `unicode-bidi: isolate`
  and `direction: ltr`; an isolate alone inherits RTL.

## Responsive rules

Choose breakpoints from where the actual content stops fitting. **Frames
sharing a page can have different widths but the same media viewport.** Put
`container-type:inline-size` on an ancestor, not the element you want to
restyle. Here `.stay` fills a frame and `.stay-body` is its child:

```css
.stay { width:100%; container-type:inline-size }
.stay-body { display:grid; grid-template-columns:2fr 1fr; gap:32px }
.stay-summary { min-width:0 }
@container (max-width:720px) {
  .stay-body { grid-template-columns:1fr; gap:16px }
}
```

Use `@media` for actual viewport changes in exports and preferences such as
reduced motion. Use `rule.patch` to adjust an existing breakpoint. Check both
sides of the transition with **real content widths**, not just a change to
`getWebScreenshot.width` or `pixelRatio`. Inspect the last row and longest
label at each size.

## States and motion

The document model holds style rules with a selector, declarations, and
media/container/supports/keyframes conditions. A `@keyframes name` block is
stored as one rule per offset (selector `from`, `50%`, `to`) with the condition
`{ "kind": "keyframes", "name": "<name>" }`; HTML/CSS import does this for you.
It does **not** hold `@font-face`. So:

- Hover, press, focus: rules with `:hover`, `:active`, `:focus-visible`, plus a
  `transition` on the base rule (for example `transition: transform .2s ease,
  background-color .2s ease`).
- Entrance and looping motion: an `animation` that names `@keyframes` in the
  design. Write the keyframes in the same `<style>` block.
- The canvas stays still. The person presses Play in the inspector's Motion
  section to watch a layer's animation, or its transition to the `:hover` look
  and back.
- Add a `prefers-reduced-motion: reduce` media condition on a rule that sets
  `transition: none !important` and `animation: none !important` for the same
  selectors. Keep inline motion declarations at normal priority so this rule
  can override them.
- Judge the static composition before adding motion, and keep it to a few
  meaningful moments.

## Components

Make a component when a structure repeats with shared identity: a nav item, a
pricing card, a button with variants. Not because two rectangles look alike.

- `listComponents` gives `tag`, `props`, `instances`, `templateRootId` and
  a preview. In `writeHtml`, `<PricingCard plan="pro">…</PricingCard>` places
  an instance **only if** the tag exists. Attributes set declared props, `style`
  places it, children fill the `children` slot, `slot="name"` selects a named
  slot. Unknown tags, props or missing slots can produce warnings.
- `component.define` needs a single template root, its template nodes, and
  optionally a stylesheet. Use specific classes; CSS participates in the
  normal cascade. See [a definition with text props](worked-examples.md#define-once-place-with-html).
- `instance.create` to place copies. Use `instance.setOverride` for per-instance
  text, attributes, or custom properties (`--accent` is a good variant switch).
- Edit the template to change all instances at once. Do not patch bound nodes
  directly.
- `setText` on a live text node sets its matching prop or overrides that
  instance only. `instance.setProps` uses the instance **record** ID, not
  the root's node ID. Inspect `document.instances` and `bindings` when unsure.

### Linked code components

**Read, don't run.** Take the current source from the checked-out repo. Pass
the module text to Sheet; the MCP server doesn't load imports or touch repo
files. Use a logical `repository` name (e.g. `team/dashboard`) and paths
relative to that repo, never a user's home directory.

1. Check `listComponents` for the same repository, path and symbol. Start
   with dependencies, then their parents. Use the current **Sheet revision**
   as `expectedRevision` on each write. For example, call `sync` with:

   ```json
   {"op":"importComponent","designId":"D","expectedRevision":0,"path":"src/Badge.tsx","symbol":"Badge","code":"export function Badge({ tone = 'ink', label }: { tone?: 'brand' | 'ink'; label: string }) { return <span style={{color: tone === 'brand' ? 'var(--brand)' : 'var(--ink)'}}>{label}</span> }"}
   ```

   `importComponent` returns `componentId` and a **sourceRevision** (SHA-256 of
   the complete file). A later import using that source identity updates the
   same component. Pass the previous `sourceRevision` as `baseRevision` for
   changed files. Repeating identical input makes no new revision. Omit `path`
   for a canvas-only JSX definition; update it by `componentId`.
2. Reuse with `writeHtml`: `<Badge tone="brand" label="Paid" />`. For a
   selected instance, `getComponent {designId, instanceId}` gives the JSX
   view, prop values, live slot IDs, overrides and linked source. Its `code`
   is **not the original module**. For a component created on the canvas,
   write its definition to the repo after review, then `importComponent`
   with the same `componentId`, `path`, `reviewedBaseline` from `getComponent`
   and `confirmed:true`. Link before rearranging layers.
3. To edit a specific use in code, `linkComponentUsage` takes the instance
   record ID, `path` of the caller, `owner` function, and its full `code`.
   `tag` is the JSX name if aliased. Supply a unique literal React `key` if
   there are several uses. Don't guess which call site a copy represents.
   Duplicate instances share a definition but never the same usage link.
   A call inside a loop or render callback is not a unique instance. For a
   changed caller, re-read its `source.revision` and pass that `baseRevision`.
   Keep edits made on the canvas: resolve conflicts with the person rather
   than automatically unlinking and relinking.
4. Call `previewComponentSync`. For `scope:"instance"` pass `instanceId` and
   the current caller as `code`; computed values aren't safe to overwrite.
   Set `includeSlots:true` only when replacing the original slot contents is
   intended. For `scope:"component"` pass `componentId` and the definition
   file as `code`; specify `instanceId` to promote that instance's overrides.
   For `scope:"variant"`, pass the instance, `variantValue`, optional
   `variantName` (default `variant`), definition `code` and the current
   `usageCode` if the caller is a different file. A `proposedDefinition` is
   a single reviewed function declaration without `export`, never a module.
5. Show the proposed edits and get approval. Check every original file's
   SHA-256 against `baseRevision`. Apply the returned edits **in listed order**
   to UTF-8 bytes `[startByte,endByte)`, checking `before`. If any file,
   target, or design changed, stop and replan. Verify the resulting files
   and run the project's checks. Call `confirmComponentSync` with the same
   **original** preview inputs, its `previewId`, the preview's Sheet revision
   as `expectedRevision`, `confirmed:true`, and `appliedFiles` mapping each
   changed path to its entire updated file text. Only this step advances
   Sheet's links. Sheet undo does not undo separate edits to project files.

In the native app **Components → + → Paste JSX or TSX** imports one copied
definition without a source link. **Connect to code** and **Copy sync request**
in the inspector copy a request to paste into an agent, not permission to
apply a patch. Read the state again even if the request includes an ID.

Use static named functions with destructured props, literal defaults,
renamed props such as `'aria-label': ariaLabel` (an `aria-*` or `data-*`
value prop of lowercase letters and digits in hyphen-separated words, at most
48 characters, so not `data-test_id`), conditions, style objects, CSS tokens, children or named `ReactNode` slots,
and nested components with value props. Nested calls accept static children
(including other component instances) and literal root styles. For changing
content, pass a value prop to the nested component instead of using an
expression inside the call's children. Map aliases via `dependencies`
(tag → component ID), imported union types via `options` (prop → list of
strings), and example values via `defaults`. Supply scoped `css` explicitly.
Give repeated parts stable literal keys. If a hook, handler, dynamic loop,
spread, or other unsupported expression blocks import, isolate the pure
rendering part in the project or offer an unlinked example. Don't silently
strip behavior, call a static drawing linked, or use `exportCode` as sync.

## Icons

Use a library for common UI glyphs. Reserve original SVG for artwork and
custom marks; don't approximate familiar icons with emoji or text characters.

**Choose by action, then by drawing.** Read the selected SVG’s `icon` in `getSelection` or look at its neighbours with `getWebScreenshot`. Match the same library, optical size, weight, colour and active-state convention. Keep one family per toolbar. If the action is already clear, don't add an icon just to fill space.

- Name the action first: magnifier for search, sliders for filters, pencil for edit, bookmark for save-for-later, heart for favourite, trash for delete. Don't use a gear for every configuration task or a heart for every save action. Use text alongside unfamiliar or destructive actions.
- For several proposed names, call `catalog` once with `{"op":"searchIcons","names":["search","arrow-right","heart"]}`. This checks Lucide regular by default. Choose one `library` and `variant` per batch of 1–64 names. Only misses appear in `missing`. Case, spaces and hyphens follow the same rules as inline icons. Omit `query` and `limit`.
- Check `listIconLibraries {}` for supported variants. Search for a **shape** as well as a verb: `searchIcons {"library":"phosphor","query":"magnifying glass","limit":4}`. Names vary by family; a generic magnifier is not the zoom-in icon. Use returned names, not guesses.
- Compare unfamiliar candidates at the intended size before inserting. Call `catalog` with `op:"previewIcons"` for a left-to-right PNG and a legend without writing to the design:

```json
{"op":"previewIcons","size":20,"icons":[{"library":"phosphor","name":"Bookmark","variant":"regular"},{"library":"phosphor","name":"Bookmark","variant":"fill"}]}
```

- Start with regular at 16–20 px for dense controls or 20–24 px in navigation. Use fill for a selected state only when the system uses it; keep the same silhouette. Check thin strokes and duotone at actual size on the real background. Give icon-only controls an action label (`aria-label`), a comfortable target, and a visible state that doesn't rely on colour alone.

**Place or edit:**

1. `searchIcons { query, library?, variant? }` (libraries: `hugeicons`, `lucide`, `phosphor`). A variant filters out libraries that do not offer it.
2. `insertIcon` with the returned `library` and `name`, plus `parentId`, `size`,
   `color`, `strokeWidth`. Phosphor takes `variant` (`thin`, `light`, `regular`,
   `bold`, `fill`, `duotone`) instead of `strokeWidth`.
3. Restyle with `styleIcon` (`variant` redraws a Phosphor icon in place). Icons draw with `currentColor`, so `color` (or the
   parent's text color) tints them.
4. For a different glyph, preview first and get confirmation. `replaceIcon {designId,nodeId,expectedRevision,confirmed:true,library,name,variant}` swaps the drawing without replacing the SVG layer. Pass the desired variant explicitly; the default is regular. Don't overwrite custom SVGs or manually edited paths. Check the enclosing frame with `getWebScreenshot` afterwards.

The result is an `svg` node with child shape nodes; treat it as one unit and
move or delete the `svg` node id returned as `nodeId`.

Icons, images and shaders are objects of their own. In the editor the person can
drag any of them out of the layout they sit in and place or resize it freely; the
first drag pins it with `position: absolute`. So decide on purpose. An icon that
is part of a row or a button belongs in flow (inside that element, no position).
One that is a free-standing element of the design belongs on its frame with
`position: absolute`, `left`, `top`, `width` and `height`, since a frame is
positioned and its children measure from it. Pass `parentId` explicitly.
`insertSvg` accepts SVG markup for a custom icon or logo. For a larger
illustration, inline `<svg viewBox="…">` in `writeHtml` with explicit CSS size;
use simple shapes and `currentColor`. Inspect the actual render.

## Native materials

Use `-sheet-material` on the foreground box when someone asks for Liquid Glass
or macOS window vibrancy. The canvas and PNG preview sample the artwork behind
the layer as you edit. A plain stage gives glass very little to refract.

```html
<main style="position:relative;width:920px;height:560px;background:linear-gradient(125deg,#332259,#cb5d78 52%,#ffc281)">
  <aside data-name="Sidebar" style="position:absolute;inset:0 auto 0 0;width:220px;-sheet-material:vibrancy-sidebar dark;color:white;padding:24px">Library</aside>
  <nav data-name="Toolbar" style="position:absolute;top:24px;right:24px;padding:14px 24px;border-radius:32px;-sheet-material:liquid-glass">Edit photo</nav>
</main>
```

Choose `liquid-glass` for legible controls, `liquid-glass-clear` for a clearer
lens over imagery, `vibrancy` for a window, `vibrancy-sidebar` for a sidebar or
`vibrancy-popover` for denser menus. Append `dark` for a dark appearance.
Light is the default regardless of the editor theme. Set text colour for
contrast and use a uniform corner radius for the lens. A solid background
tints the material. Put full-strength images and gradients on a layer below it.
`backdrop-filter:blur(12px) saturate(140%)` adjusts the preset.

Use `node.patch` or `rule.patch` to change the property. Set it to `none` to
disable a shared material on one layer, or remove the local declaration to
reveal the rule again. Inspect it with `getComputedStyles`. In the editor,
select the box and use **Effects → Material**. Preview the whole frame so the
backdrop is present.

## Shaders

Paper shaders give animated gradients and textures for backdrops and accents.

1. `listShaders` for names, then `listShaders {shader}` for one shader's params,
   ranges, and defaults.
2. `insertShader { designId, shader, parentId?, left?, top?, width?, height?, params? }`.
   It inserts a `div` with `data-shader` and `data-shader-params`. With no
   `parentId` it is its own free-positioned object on the page, set beside the
   other top-level objects, so the person can move and resize it like a frame;
   pass `left` and `top` to place it yourself. With a `parentId` it goes inside
   that element, in flow. People pick shaders in the editor from the Shaders
   tool, which shows each one running live; the names there are the names
   `listShaders` returns.
3. Tune later with `styleShader`; params merge over the current ones.

Guidance:

- A shader is a box. To use it as a full-bleed background, set the parent to
  `position: relative; overflow: hidden`, then patch the shader node with
  `position: absolute; inset: 0; width: 100%; height: 100%; z-index: 0`, and
  give foreground content `position: relative; z-index: 1`.
- Keep foreground text contrast high over moving color; prefer muted palettes
  and a low `speed` for backdrops behind copy.
- `speed: 0` (or the `static-mesh-gradient` shader) gives a still image with no
  animation cost.
- `getWebScreenshot` and PNG/JPG
  `exportDesign` show one still frame, so a screenshot is a fair check of the
  colors and shape but not of the motion. JSON preserves the authored shader
  data. Don't rely on an animated shader in exported markup; give the parent
  a matching fallback `background` and inspect the actual export.
- Only the shaders `listShaders` returns are available; do not invent names.

## Images and assets

- Uploaded assets: `listAssets {designId}`, then an `img` with `src: "/api/asset/<id>"`, an
  `alt`, and explicit `width`/`height` or `aspect-ratio` plus `object-fit`.
- Prefer local assets. Use trusted HTTPS sources only when appropriate and
  check they actually load. For embedded raster images prefer base64 PNG,
  JPEG or WebP. Don't depend on paths local to the agent.
- No `script`, `iframe`, `object`, `embed`, or `link`.
- Give an image a pixel `width` and `height` (not `auto`) when it is a freely
  placed piece of the design. The editor can resize one with `auto` sizing, but
  it then writes pixels, so state them yourself. A free-standing image sits on
  its frame with `position: absolute`, `left` and `top`; one that is part of a
  card or a row stays in flow. A frame that clips (`overflow: hidden`) hides any
  part of the image that sticks out of it.

## Semantics and accessibility

- One `h1`; headings descend in order. Landmarks for `header`, `nav`, `main`,
  `footer`.
- Buttons are `button`, links are `a` with `href`. Do not style a `div` as a
  control.
- Provide `alt` on images and `aria-label` on icon-only controls.
- Keep body text at a readable size and contrast, and visible `:focus-visible`
  styles.

Use [prototypes](prototypes.md) for interaction records and screen flows.
Use [assets and exports](assets-and-exports.md) for images and delivery
formats. These authoring paths can share the same variables,
classes and layout as ordinary layers.
