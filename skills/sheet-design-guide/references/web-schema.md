# Web document and transaction schema

Use `writeHtml` for new content. Use `applyWebTransaction` for precise
patches, structural changes, components and revision-checked edits. Route MCP
operations through the [tool mapping](mcp-tools.md#tool-mapping). The nested
transaction operation `type` values below are not MCP tool names.

## Contents

- [Envelope](#envelope)
- [Document shape](#document-shape)
- [Nodes](#nodes)
- [Stylesheets and rules](#stylesheets-and-rules)
- [Components and instances](#components-and-instances)
- [Operations](#operations)
- [Validation limits](#validation-limits)
- [Pages and layer names](#pages-and-layer-names)
- [Icons and shaders](#icons-and-shaders)

## Envelope

Arguments for `edit`:

```json
{
  "op": "applyWebTransaction",
  "designId": "design_demo",
  "expectedRevision": 3,
  "dryRun": true,
  "transaction": {
    "id": "booking-wrap-01",
    "label": "Give the fare label room to wrap",
    "operations": [
      {"type":"node.patch","id":"element_fare","patch":{
        "kind":"element","styles":{"min-width":"0","height":null}
      }}
    ]
  }
}
```

- Substitute actual IDs and revision. `expectedRevision` is the `revision`
  from your last `getWebDocument` (or the
  previous transaction's result). A stale value returns `applied: false` with
  reason `stale`; nothing is written.
- `transaction.id` is an idempotency key: reuse it only to retry the identical
  transaction. `label` names the undo step.
- Operations run in order; the whole transaction applies or none of it does.
  1–2000 operations.

A committed write returns `{ applied: true, revision, changedNodeIds }`.
Pass top-level `verbose: true` to include the full document on a new write.
An identical retry already recorded returns `duplicate: true` and an empty
`changedNodeIds`. `revision` and `originalRevision` refer to the first commit;
`currentRevision` is the design's latest revision. Reusing the ID with a
different label, operation or operation order is a conflict, not a retry.
JSON object key order doesn't matter. A stale write returns `{ applied: false, reason: "stale",
revision }`. Re-read and replan before sending a new transaction.

Use top-level `dryRun: true` to validate against the current stored document
without saving, advancing the revision, or recording the transaction ID.
Check for `dryRun: true, valid: true` and `fresh: true`. A valid dry run with
`fresh: false` checked a newer or different revision, not `expectedRevision`.
Re-read and replan. A preview never reserves the revision or key. Remove
`dryRun` to save against the same revision.

`writeHtml` and `setText` accept the same optional revision check and a
top-level `idempotencyKey` (non-blank, at most 256 characters). Keys are
shared with transaction IDs within a design.
The key identifies the request before layer IDs are allocated. Replaying a
committed replacement returns its original `rootIds` even if the old target
is gone. Use a different key for an intentional second copy. Omitting
`expectedRevision` edits the latest document; omitting the key gives no
retry protection. Don't add these arguments to tools that don't declare them.

## Document shape

`getWebDocument` returns `{ status: "ready", revision, document }`.

```ts
document = {
  model: 'web', schemaVersion: 3, id, name,
  nodes: Record<id, WebNode>,      // flat, keyed by id
  roots: id[],                     // top-level nodes
  stylesheets: Record<id, WebStyleSheet>,
  stylesheetOrder: id[],           // cascade order
  components: Record<id, WebComponent>,
  instances: Record<id, WebInstance>,
  metadata: { page?: { width, height }, pageOneName?, stageColors?, ... }
}
```

A new design is empty: no roots, no stylesheets. Its first node must have
`parentId: null`. A scoped `getWebDocument` trims `nodes` to the requested
subtree and sets `roots` to that ID; a node can still name a parent outside
the result. It retains the design's stylesheet, component and instance maps.

## Nodes

```ts
type WebNode =
  | { id, kind: 'element', namespace: 'html' | 'svg', tag, parentId, order,
      attributes: Record<string, string>, styles: Record<string, string> }
  | { id, kind: 'text', text, parentId, order }
```

- `parentId: null` makes a root. Otherwise the parent must be an element.
- `order` is a sortable number among siblings. Space siblings by 1024 so later
  inserts can use midpoints or `node.move`.
- `styles` are inline declarations by property name: kebab-case
  (`background-color`) or custom (`--accent`). Supply strings, including
  numeric CSS values (`"1"`, `"16px"`), not JS style objects.
- Use standard attributes, `aria-*` and `data-name`. Don't put `style`,
  `srcdoc`, scripts, executable URLs, event handlers or renderer identity
  fields in `attributes`. Use Sheet operations for interactions.
- Use `class` to attach stylesheet rules. Uploaded assets are `/api/asset/<id>`
  urls (ids from `listAssets`).
- Void tags (`img`, `input`, `br`, `hr`, …) take no children.
- SVG elements use `namespace: 'svg'`, including the children of an `svg`.
- Text is its own node: a `p` with copy is an element plus a child text node.
- `kind` is only `"element"` or `"text"`. The tag name goes in `tag`
  (`{ "kind": "element", "tag": "span", ... }`), never in `kind`.

## Stylesheets and rules

```ts
stylesheet = { id, name, order, rules: Record<id, Rule>, ruleOrder: id[] }
rule = { id, selector, declarations: Record<string,string>,
         conditions: Array<
           { kind: 'media' | 'container' | 'supports', query: string }
           | { kind: 'keyframes', name: string, definition?: string }
         >,
         order }
```

- `ruleOrder` is optional. Prefer distinct numeric orders. If supplying
  `ruleOrder`, list every rule ID in `rules` exactly once in cascade order.
- Declaration names are lowercase CSS properties (`font-size`), vendor-prefixed
  properties (`-webkit-font-smoothing`), or `--custom-properties`. Values are
  CSS strings, not markup or scripts.
- Conditions hold the prelude without `@` or braces:
  `{ "kind": "media", "query": "(max-width: 720px)" }`. For
  `@keyframes reveal`, use `{ "kind": "keyframes", "name": "reveal" }`
  with an offset selector such as `from`, `50%`, or `to` on each rule.
- Use selectors without braces. `:root`, `html` and `body` target the design
  scope, not just the frame being edited. Prefer `setVariables` for tokens.
- Later stylesheets in `stylesheetOrder` (then higher rule `order`) win ties,
  like a normal cascade.
- Insert a stylesheet with its rules in one op, or insert an empty one and add
  rules with `rule.insert`.

## Components and instances

```ts
component = { id, name, templateRootIds: id[], stylesheetId: id | null, description?, props?, program? }
```

`component.define` carries the component, its `template` nodes (flat list, root
has `parentId: null`, every other node's parent is inside the template), and an
optional `stylesheet`. Template node IDs must be new and unique. Exactly
one template root, an element. Namespace selectors to avoid unrelated matches.

`instance.create` places a live copy with
`{ componentId, parentId, order, id?, rootId?, props?, slots? }`.
`id` identifies the instance record. Use `rootId` when a later operation in
the same transaction needs the root element's ID.
The server clones the template into live nodes and records `bindings`
(live id → template id). Read `document.instances[instanceId].bindings`:
to override a particular template child, find the **key** whose **value** is
the template ID. Don't synthesize live IDs; collisions and later template
edits can change how they are allocated.

For a [linked component](web-authoring.md#linked-code-components), `program`
holds typed expression bindings, not executable source. Let `importComponent`
maintain them. For a canvas definition declare props with
`component.setProps { id, props }`; each prop is `{ name, kind, … }`:

| `kind` | Fields | Effect |
|---|---|---|
| `text` | `target` (template text node) | The instance's text there; the template text is the default |
| `string` | `default` | String input to one or more JSX expressions |
| `number` | `default`, `options?` | Numeric expression input, e.g. `columns: 2` (not `"2"`) |
| `variant` | `options`, `default` | Sets `data-<name>` on the root; style each option with rules such as `[data-size="lg"]` in the component stylesheet |
| `boolean` | `default`, `target?` | `false` hides `target` |
| `attribute` | `target`, `attribute` | Sets that attribute (an `src`, an `href`) |
| `slot` | `target` (template element) | That element's children belong to each instance and edit freely; name the main slot `children` |

Names are camelCase identifiers; `key`, `ref`, `style` and `class` are
reserved. Set values with `instance.create` `props: { label: "Buy", size: "lg",
featured: true }` and `slots: { children: [WebNode…] }` (parentless nodes go
in the slot), or later with `instance.setProps { instanceId, props: { size:
"sm", label: null } }` (`null` returns to the default).

Overrides diverge one bound node from its template:

```json
{ "type": "instance.setOverride", "instanceId": "inst_1", "id": "<live node id>",
  "override": { "kind": "text", "text": "Buy now" } }
```

`override.kind` is `text` (`text`), `attributes` (`attributes`, `null` removes
one, plus optional `properties`), or `custom-properties` (`properties`,
`null` removes one). Preserve existing override keys when adding a field.

## Operations

| Operation | Payload |
|---|---|
| `page.resize` | `width`, `height` in logical px for Page 1 metadata, not a frame |
| `page.reset` | none |
| `page.setName` | `name`, string or `null` to restore the Page 1 default |
| `page.setStage` | `pageId` (named page root or `null` for Page 1), `color` (CSS color string or `null` to clear) |
| `node.insert` | `node` (full `WebNode`; id must be new) |
| `node.patch` | `id`, `patch`: element `{ kind:'element', tag?, attributes?, styles? }` or text `{ kind:'text', text }`. A `null` value deletes that key |
| `node.move` | `id`, `parentId`, `order` |
| `node.delete` | `id` (removes the subtree) |
| `interaction.set` | `id` of source element, `interactions` (full list; `[]` clears it) |
| `interaction.add` / `interaction.update` | `id` of source element, `interaction` (update matches its existing interaction ID) |
| `interaction.remove` | `id` of source element, `interactionId` |
| `stylesheet.insert` | `stylesheet` |
| `stylesheet.patch` | `id`, `patch: { name?, order? }` |
| `stylesheet.delete` | `id` |
| `rule.insert` | `stylesheetId`, `rule` |
| `rule.patch` | `stylesheetId`, `id`, `patch: { selector?, declarations?, conditions? }`; `null` declaration deletes it |
| `rule.move` | `stylesheetId`, `id`, `order` |
| `rule.delete` | `stylesheetId`, `id` |
| `component.define` | `component`, `template`, `stylesheet?` |
| `component.rename` | `id`, `name` |
| `component.setProps` | `id`, `props` (the full list; see above) |
| `component.delete` | `id`. Rejected while any instance exists; `instance.delete` them first |
| `instance.create` | `componentId`, `parentId`, `order`, `id?`, `rootId?`, `props?`, `slots?` |
| `instance.setProps` | `instanceId`, `props` (`null` resets one) |
| `instance.delete` | `id` |
| `instance.setOverride` / `instance.clearOverride` | `instanceId`, `id` (+ `override`) |

The model provides undo inverses. `instance.restore` is used for replaying
an inverse; author `instance.create` for new instances. See the
[prototype schema](prototypes.md#interaction-schema) for trigger and action
fields.

Ordering matters inside one transaction: insert a parent before its children,
and a stylesheet before its rules.

## Validation limits

- Up to 1,000,000 nodes per document across all pages, including component templates and expanded instances. Figma imports warn above 25,000 nodes because editing and rendering may slow down.
- At most 128 nested elements in HTML and in the resulting layer tree, including existing parents and expanded components. Flatten wrappers or move sections closer to the root; splitting a deep chain across writes won't help.
- Up to 4,096 component definitions, 64 props per component and 20,000 instances.
- Patching a node that is bound to a component instance is rejected: edit the
  template or use `instance.setOverride`.
- Inserting under a bound node is rejected; insert into the template instead
  and the change propagates to every instance. Slot elements are the
  exception: insert into an instance's slot freely.
- Prefer short, unique ASCII IDs with letters, digits, `_` and `-`. Use the
  actual stored IDs for later edits, including generated rule IDs.
- `writeHtml` imports at most 5,000 nodes per call. `applyWebTransaction`
  accepts 1–2,000 operations. Split at section boundaries, not halfway
  through a component. A valid payload still needs a visual check.

## Pages and layer names

A design holds any number of pages. A page is a root element with a
`data-sheet-page` attribute (its value is the page name) whose own `width`,
`height` and `background` styles are the canvas. Its descendants are that page's
layers; no page can see or select another's content. Page 1 is the original
unnamed page: roots without the attribute. It is always listed first, starts
empty, and has no size or edge of its own; its roots are top-level frames
placed with `position: absolute`, `left` and `top`. Pages made in the editor are
open the same way (`overflow: visible`, transparent); pages made by `createPage`
are bounded by default. Pass `open: true` to make one unbounded.

- `createPage { designId, name?, width?, height?, background?, open? }`
  returns `pageId`, the page root node id.
- `listPages { designId }` returns `{revision, pages: [{pageId, name, bounded}]}`;
  `pageId: null` is the original page. Read a named page's node for dimensions.
- Use `pageId` as `parentId` for `node.insert`, or pass it as `pageId` to
  `insertIcon` / `insertShader`, and as `rootId` to `getWebScreenshot` and
  `exportDesign` to capture one page.
- Page 1 has no root node, so two document fields hold what a node would. The
  name of Page 1 is `metadata.pageOneName`, set by the operation
  `{ "type": "page.setName", "name": "Landing" }` (`null` clears it). The colour
  behind a page's frames is `metadata.stageColors`, set by
  `{ "type": "page.setStage", "pageId": null, "color": "#272727" }`, where
  `pageId: null` is Page 1 and `color` is `#rrggbb` (`null` clears it).
  Read `document.metadata.stageColors` for stage colors. Page 1's becomes
  the body background of the HTML export and the ground
  of a whole-document screenshot, and a named open page's paints that page when
  you capture it by `rootId`. A screenshot of one frame shows the frame alone.
- Rename: `node.patch` the root's `data-sheet-page`. Resize: `node.patch` its
  `width`/`height` styles (`page.resize` is only for the original page). Resize to correct one design's size, never to fit several variants side by side; variants are separate top-level frames on Page 1.
  Delete a named page with an authorized `node.delete` of its `pageId`.
  Use the desktop page menu for Page 1 promotion.

Layer names come from `data-name`. Without it the editor shows: the icon or
shader label, a text element's own text, otherwise the kind: Frame, Image, SVG,
Path, Link, Button, Input. Set it with `node.patch`
`{ "kind": "element", "attributes": { "data-name": "Hero" } }` or at insert time.

## Icons and shaders

Prefer dedicated tools over hand-built nodes.

- `listIconLibraries {}` reports names, counts, styles and stroke support.
  `searchIcons { query, library?, variant?, limit? }` finds names. Compare
  `previewIcons { icons: [{library, name, variant?}], size? }` before writing.
- For a new icon,
  `insertIcon { designId, library, name, parentId?, color?, size?, strokeWidth?, variant? }`
  inserts a validated `svg` node tagged `data-icon-library` / `data-icon-name`.
  Restyle with `styleIcon { designId, nodeId, color?, size?, strokeWidth?, variant? }`.
  For another glyph use `replaceIcon { designId, nodeId, library, name, variant?, expectedRevision, confirmed:true }` after confirmation. This retains the SVG root, not its paths.
- `listShaders` returns every Paper shader's name; `listShaders {shader}` adds
  its params' type, range or options, and default. `insertShader { designId, shader, parentId?,
  left?, top?, width?, height?, params? }` inserts a `div` tagged `data-shader` /
  `data-shader-params`; with no `parentId` it is a free-positioned top-level object. `styleShader { designId, nodeId, width?, height?, params? }`
  merges params over the current ones. Out-of-range numbers are clamped and
  unknown keys dropped. Params: numbers (`speed`, `distortion`, …), a `colors`
  list of up to 10 CSS colors, single `colorBack`, and enums such as
  `grain-gradient`'s `shape`.
- Always give icons a `parentId` when placing them in a frame. Without it or
  `pageId`, `insertIcon` and `insertSvg` choose the only top-level element on
  Page 1, reject ambiguity if several exist, or place at top level if empty.
  `insertShader` without a parent is a free object. All three insertions
  return `nodeId` and `result.revision`.
