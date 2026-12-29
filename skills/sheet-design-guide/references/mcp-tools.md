# Sheet MCP tools

## Connect from any client

1. Use the Sheet tools exposed by your client. They may appear as
   `sheet.writeHtml`, `mcp__sheet__writeHtml` or a searchable catalog. Match
   the final tool name exactly, including case. Send **one arguments object**
   per call. Don't send an MCP envelope through an already-wrapped tool.
2. If the server isn't connected, open Sheet on the same machine. Use
   **Settings → Agents** to connect the client or copy the live MCP address.
   The default HTTP endpoints are `http://127.0.0.1:4100/mcp` for `sheet`
   and `http://127.0.0.1:4101/mcp` for `sheet-dev`. They serve separate
   libraries. Refresh the client's tools after setup. `GET /ready` checks
   whether the server is running. Verify access to the design separately.
   A remote runner's `127.0.0.1` points to the runner itself. Don't expose
   the local server publicly.
3. A stdio client can launch an installed `sheet-mcp --stdio`. A source
   checkout can use `cargo run -p sheet-server --bin sheet-mcp -- --stdio`
   from `apps/native`. Use the intended database and a single session.
   Don't start another server to work around a permission denial. Never
   write the SQLite file directly.
4. **No MCP wrapper, but authorized local HTTP access?** See the
   [protocol recipe](#local-protocol-recipe). If no authorized path exists,
   name the missing capability and the step to reconnect. Don't claim a
   canvas write, create an unrelated substitute, or ask for credentials.

| Available capability | What still works |
|---|---|
| Read-only | Review a frame, explain a binding, or plan an edit. Don't claim it was applied. |
| `setText` but no `edit` | Edit a single unambiguous text value. Not a way to resolve feedback that requires a known transaction ID. |
| `edit` but no `writeHtml` | Set `op:"applyWebTransaction"` and use `node.insert` and `rule.insert` from the [web schema](web-schema.md); insert parents first. |
| No `context` | For an explicit design and frame use scoped reads. For an ambiguous “this” ask for the target; don't guess from list order. |
| No visible image blocks | Use [file or geometry checks](tool-workflows.md#without-image-vision). Report the level of verification. |

## Tool mapping

The live `tools/list` exposes 19 callable tools covering 67 operations. Names in the `op` column are
operation selectors, not callable tool names. This guide uses operation notation:
`listPages {designId}` means call `context` with
`{"op":"listPages","designId":"…"}`. For grouped tools, pass the original
operation name in `op` and its fields alongside `op`, never inside `args`.
Standalone tools take their original fields without `op`.

| Grouped tool | `op` values |
|---|---|
| `context` | `listDesigns`, `getSelection`, `listPages`, `listAgents`, `listShares` |
| `inspect` | `getTreeSummary`, `getWebDocument`, `getWebHTML`, `getWebCSS`, `getComputedStyles`, `listVariables`, `getPlayState`, `getPlayUrl` |
| `catalog` | `listFramePresets`, `searchIcons`, `listShaders`, `listAssets`, `checkFonts`, `listComponents`, `getComponent`, `previewComponentSync`, `listIconLibraries`, `previewIcons`, `listUiKits` |
| `review` | `listComments`, `waitForComments`, `getCommentContext` |
| `design` | `createDesign`, `renameDesign`, `createPage`, `createFrame`, `createHandOffLink`, `finishWork`, `shareDesign` |
| `edit` | `editLayer`, `styleTextRange`, `applyWebTransaction`, `setVariables`, `setInteractions`, `styleIcon`, `styleShader` |
| `insert` | `insertIcon`, `insertThree`, `insertShader`, `insertSvg`, `captureWebsite`, `addUiKit`, `insertUiKit` |
| `comment` | `createComment`, `replyToComment`, `editCommentMessage`, `reactToComment`, `claimComment`, `resolveComment` |
| `sync` | `importComponent`, `linkComponentUsage`, `confirmComponentSync` |

**Standalone:** `getWebScreenshot`, `exportCode`, `writeHtml`, `setText`,
`deleteDesign`, `resetInstance`, `exportDesign`, `stopSharing`, `replaceIcon`,
`uploadAsset`.

## Argument catalog

The live `tools/list` gives the callable schemas. Group schemas enumerate `op`
values, and group descriptions show operation signatures (`?` means optional).
The source `tools.json` and installed skill’s `references/mcp-tools.json` contain
the same 19 native definitions, with an `operations` metadata array under each
group listing its selectors and fields.

Tables list per-operation fields; add `op` for grouped calls as shown above.
Some operations require one of several optional fields: `claimComment` needs
`commentId` or `commentIds`, and `createComment` needs `anchor` or `nodeId`.

For fields described as generic objects, read
[transactions](web-schema.md), [prototype interactions](prototypes.md),
[assets](assets-and-exports.md), or [comment anchors and markup](tool-workflows.md#review-comments).

## Read and orient

| Operation | Required arguments | Optional arguments |
|---|---|---|
| `listDesigns` | — | `name`, `compact` |
| `getSelection` | — | `designId`, `strict`, `compact`, `limit`, `maxBytes`, `cursor` |
| `getTreeSummary` | `designId` | `rootId`, `depth`, `pageId`, `query`, `field`, `property`, `limit`, `maxBytes`, `cursor` |
| `getWebDocument` | `designId` | `rootId`, `fields`, `nodesOnly`, `nodeIds`, `ifChangedSince`, `limit`, `maxBytes`, `cursor` |
| `getWebHTML` | `designId` | `rootId`, `maxBytes` |
| `getWebCSS` | `designId` | `rootId`, `maxBytes` |
| `getComputedStyles` | `designId`, `nodeIds` | `includeSources`, `partial` |
| `checkFonts` | `families` | `weight`, `style`, `sample` |
| `listAgents` | `designId` | — |
| `getPlayState` | `designId` | — |
| `getPlayUrl` | `designId`, `rootId` | `device`, `compare` |
| `createHandOffLink` | `designId` | — |

`getPlayUrl` (top-level frame, 8 hours) and `createHandOffLink` (7 days, cannot be
revoked) return links that open only on this computer. Do not present them as web
share links, and create a hand-off link only when the person asks for one. `shareDesign`
and `stopSharing` publish and unpublish a view-only web link; use them only when the
person asks to share or stop sharing.

## Edit and author

| Operation | Required arguments | Optional arguments |
|---|---|---|
| `applyWebTransaction` | `designId`, `expectedRevision`, `transaction` | `dryRun`, `checkOverflowIn`, `verbose` |
| `writeHtml` | `designId`, `html` | `preset`, `name`, `statusBar`, `parentId`, `pageId`, `replaceId`, `label`, `expectedRevision`, `idempotencyKey`, `cssScope`, `preview` |
| `editLayer` | `designId`, `expectedRevision`, `nodeId`, `action` | `idempotencyKey`, `mapIds`, `targetId`, `position` |
| `setText` | `designId`, `nodeId`, `text` | `expectedRevision`, `idempotencyKey` |
| `styleTextRange` | `designId`, `nodeId`, `start`, `end`, `expectedRevision`, `idempotencyKey` | `color`, `fontWeight` |
| `setInteractions` | `designId`, `nodeId`, `interactions` | `expectedRevision` |
| `listVariables` | `designId` | — |
| `setVariables` | `designId` | `modes`, `deleteModes`, `variables`, `rename`, `changedOnly` |
| `listComponents` | `designId` | — |
| `getComponent` | `designId` | `componentId`, `instanceId`, `includeCode`, `format` |
| `importComponent` | `designId`, `symbol`, `code`, `expectedRevision` | `repository`, `path`, `componentId`, `baseRevision`, `css`, `dependencies`, `defaults`, `options`, `reviewedBaseline`, `confirmed` |
| `linkComponentUsage` | `designId`, `instanceId`, `expectedRevision` | `path`, `owner`, `code`, `tag`, `key`, `baseRevision`, `unlink`, `confirmed` |
| `previewComponentSync` | `designId`, `scope`, `code` | `instanceId`, `componentId`, `usageCode`, `variantName`, `variantValue`, `proposedDefinition`, `includeSlots` |
| `confirmComponentSync` | `designId`, `scope`, `code`, `previewId`, `expectedRevision`, `confirmed`, `appliedFiles` | `instanceId`, `componentId`, `usageCode`, `variantName`, `variantValue`, `proposedDefinition`, `includeSlots` |
| `resetInstance` | `designId`, `instanceId`, `expectedRevision` | `slot`, `dryRun`, `confirmed` |

The table lists unconditional schema requirements. Choose the other inputs by intent:

- `getComponent` needs `componentId` for a definition or `instanceId` for a placed use.
  Pass `format: "effect-ui"` to return the definition as Effect UI instead of TSX.
  With `includeCode:false`, check `instance.textBindings` without the code. A
  prop and its visible text may differ. Changing that prop clears its mapped
  text overrides. To reveal the existing value without resetting the slot or
  other props, use `instance.clearOverride` on that live `nodeId`.
- `resetInstance` previews with `dryRun:true`. Show the changes and get
  approval before passing `confirmed:true` at the same revision. Omit `slot`
  only for a whole-instance reset.
- `linkComponentUsage` needs `path`, `owner` and `code` to link, or `unlink:true` and `confirmed:true` to disconnect the use.
- Preview `instance` with `instanceId` and the usage file as `code`. Preview `component` with `componentId` (or `instanceId` to promote its overrides) and the definition file. For `variant`, pass `instanceId`, a new `variantValue`, the definition file as `code` and `usageCode` if the usage is in another file. `variantName` defaults to `variant`.
- After approval and applying the exact preview, repeat **all original preview inputs** with `previewId`, `expectedRevision`, `confirmed:true` and `appliedFiles` mapping each edited path to its complete updated contents.

## Designs and pages

| Operation | Required arguments | Optional arguments |
|---|---|---|
| `createDesign` | `name` | `project` (your working folder, when the user has it open in Sheet) |
| `renameDesign` | `designId`, `name` | — |
| `deleteDesign` | `designId`, `confirmed` | — |
| `listPages` | `designId` | — |
| `createPage` | `designId` | `name`, `width`, `height`, `background`, `open` |
| `listFramePresets` | — | `group` |
| `captureWebsite` | `designId`, `url` | `pageId`, `replaceId`, `expectedRevision`, `width`, `height`, `fullPage`, `waitMs` |
| `createFrame` | `designId` | `preset`, [`statusBar`](web-authoring.md#phone-mockups), `width`, `height`, `name`, `pageId`, `left`, `top` |
| `finishWork` | `designId` | — |

## Shaders and assets

| Operation | Required arguments | Optional arguments |
|---|---|---|
| `listIconLibraries` | — | — |
| `searchIcons` | — | `names`, `query`, `library`, `variant`, `limit` |
| `previewIcons` | `icons` (1–12 choices with library, name and optional variant) | `size` (12–64) |
| `replaceIcon` | `designId`, `nodeId`, `expectedRevision`, `confirmed`, `library`, `name` | `variant` |
| `insertIcon` | `designId`, `library`, `name` | `parentId`, `pageId`, `color`, `size`, `strokeWidth`, `variant` |
| `insertSvg` | `designId`, `svg` | `name`, `parentId`, `pageId`, `size`, `color`, `left`, `top` |
| `styleIcon` | `designId`, `nodeId` | `color`, `size`, `strokeWidth`, `variant` |
| `listUiKits` | — | `kit`, `component`, `find` |
| `addUiKit` | `registry` | — |
| `insertUiKit` | `designId` | `code`, `component`, `kit`, `props`, `example`, `open`, `parentId`, `pageId`, `left`, `top`, `width`, `expectedRevision`, `idempotencyKey`, `preview` |
| `listShaders` | — | `compact`, `shader` |
| `insertThree` | `designId`, `code` | `name`, `parentId`, `pageId`, `replaceId`, `width`, `height`, `left`, `top`, `expectedRevision`, `idempotencyKey` |
| `insertShader` | `designId`, `shader` | `parentId`, `pageId`, `width`, `height`, `left`, `top`, `params` |
| `styleShader` | `designId`, `nodeId` | `width`, `height`, `params` |
| `listAssets` | — | `designId` |
| `uploadAsset` | `designId`, `name`, `data` | `idempotencyKey` |

## Review and delivery

| Operation | Required arguments | Optional arguments |
|---|---|---|
| `listShares` | — | `designId` |
| `shareDesign` | `designId` | — |
| `stopSharing` | `designId`, `confirmed` | — |
| `listComments` | `designId` | `nodeId`, `pageId`, `author`, `status`, `agent`, `includeHtml` |
| `waitForComments` | `designId` | `nodeId`, `pageId`, `author`, `timeoutMs`, `agent`, `includeImage` |
| `getCommentContext` | `designId` | `commentId`, `threadId`, `includeImage`, `includeActivity`, `attachmentId` |
| `createComment` | `designId`, `body` | `nodeId`, `anchor`, `markup` |
| `replyToComment` | `designId`, `commentId`, `body` | — |
| `editCommentMessage` | `designId`, `commentId`, `messageId`, `body` | — |
| `reactToComment` | `designId`, `commentId`, `messageId` | `agree` |
| `claimComment` | `designId` | `commentId`, `commentIds` |
| `resolveComment` | `designId`, `commentId` | `resolved`, `transactionIds` |
| `getWebScreenshot` | `designId` | `rootId`, `width`, `pixelRatio`, `previewScale`, `maxPixels`, `region` |
| `exportDesign` | `designId`, `format` | `styling`, `path`, `confirmed`, `rootId`, `rootIds` (PDF decks only), `width`, `pixelRatio`, `embedFonts`, `fullCss` |
| `exportCode` | `designId` | `rootId`, `format`, `language`, `path`, `fullCss` |

## Read results before continuing

- `context` with `op:"listDesigns"` and `name` returns `designId`, `revision`
  and `outline` from one snapshot for a unique exact match. Zero or multiple
  matches, or omitting `name`, return the design list (entries have `id`,
  `name`, `revision` and agents). For IDs alone, `compact:true` always returns
  a list without reading documents, including only exact matches if you pass
  `name`. It retains project paths and active agents. Use it if the outline fails. See [nesting repair](tool-workflows.md#repair-a-deeply-nested-design).
  A full lookup can report `blank:true` for a verified empty canvas.
  Omission means unknown. A revision alone cannot establish emptiness.
  The macOS app bundle also returns a local `openUrl`
  for the design. You can always open a design by pasting its ID into Sheet’s
  search palette (⌘K on macOS, Ctrl+K elsewhere). `getWebDocument` returns `status: "ready"`,
  `designId`, `name`, `revision`, and `document`.
- A whole design is large. Name the parts you need with `getWebDocument` `fields`
  (`nodes`, `roots`, `stylesheets`, `components`, `instances`, `metadata`), or
  read one frame's rules with `getWebCSS` and `rootId`. Set `maxBytes` (about four
  per token) when you don't know the size. Over it, `getWebDocument`, `getWebHTML`
  and `getWebCSS` return `status: "tooLarge"` with `bytes` and the `layers` to scope to.
- `applyWebTransaction` returns `applied`, `revision`, and on success
  `changedNodeIds`. Read the full result when `applied` is false. A valid dry
  run, a stale revision, and a convenience tool no-op are distinct results.
  On a dry run check both `valid` (document) and `fresh` (revision).
- `searchIcons` with `names` checks 1–64 exact names against one library and
  variant (default Lucide regular). Only missing names return in `missing`.
  Use `query` and `limit` separately to search for alternatives.
- `writeHtml` takes **one** of `parentId`, `pageId`, `replaceId`, or none
  for Page 1. Add `preset` to make the frame and its content together on Page 1
  or `pageId`. Only preset writes take `name` and phone `statusBar`. Use
  `frameId` for the enclosing frame and `rootIds` for its content.
  It and `setText` accept an optional `expectedRevision` and
  `idempotencyKey`. A duplicate returns the original receipt, including
  `rootIds` for HTML, not a new change. Read `currentRevision` for the head.
  Use `preview:"frame"` for the enclosing frame PNG after the receipt.
  `preview:"final"` also ends presence when `preview.complete` is true.
  Inspect the image. If rendering failed after saving, retry the screenshot only.
- `getComputedStyles` separates authored `inline`, winning `styles`, and
  `effective` values including inherited type. Ask for `includeSources:true`
  to identify the declaring node, rule, shorthand, priority and active tokens.
  For direct text, `renderedFonts` reports selected families and weights.
  A substitution is reported even without `includeSources`; don't assume
  a CSS request means the corresponding font is available.
- Writers can return revision fields directly or inside `result`. Use the
  returned revision for that target or refresh it with `getWebDocument`.
- `listAssets` returns asset IDs, URLs, media types, names, and sizes. The
  optional `designId` narrows the library to that design’s uploads and shared
  assets. Asset uploads and comment writes do not advance canvas revisions.
- `exportDesign` returns inline SVG as UTF-8 and PDF as base64 in `data`. Pass an absolute `path` for file output and inspect `complete` before delivery. Use `pdf` for a single page.
- For a [PDF deck](assets-and-exports.md#pick-an-export), verify `pdf-deck` and `rootIds` in the current schema via `tools/list`. Use `format: "pdf-deck"` with `rootIds` and omit `rootId`. Never fall back to `pdf`. Before delivery, check `pageCount` and `pages[].rootId` against the requested count and order.
- `finishWork` accepts only `designId` and ends your presence for that design.
- `shareDesign` makes a design public at its hosted `https://web.usesheet.xyz/d/<device>/<id>` link; anyone with the link can view but not edit. `stopSharing` ends public access and needs `confirmed:true` after the person approves. Neither links to the loopback MCP port.

## Local protocol recipe

For an authorized client implementing MCP directly against Sheet:

1. POST JSON-RPC to the live `/mcp` endpoint with `Content-Type: application/json`
   and `Accept: application/json, text/event-stream`. Use a fresh request ID
   for every RPC, distinct from a canvas transaction ID.

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"design-client","version":"1.0"}}}
```

2. Check `result.serverInfo.name` is `sheet` and read `result.instructions`.
   Keep the returned `Mcp-Session-Id` header private and send it on subsequent
   requests together with `MCP-Protocol-Version` set to the negotiated version.
   Send `{"jsonrpc":"2.0","method":"notifications/initialized"}` (no `id`),
   then `{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}`.
   Verify the needed tools before writes.
3. Call tools with `params.name` and `params.arguments`. For example:

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"context","arguments":{"op":"getSelection"}}}
```

4. Check both RPC `error` and `result.isError`. Read **all** `result.content`
   blocks. JSON results are usually encoded in a text block. Images are
   separate base64 blocks with `mimeType`; decode to an image viewer rather
   than dumping bytes into context. Read trailing collaboration notes too.
   On an expired session, initialize again and recheck target, claims and
   prior writes. Never replay a whole batch blindly.
5. Call `design` with `{"op":"finishWork","designId":"…"}` unless a complete
   final preview ended work on that design.
   For HTTP, close the session
   with `DELETE /mcp` and its session header. For stdio, use the same RPC
   messages one per line in a single process, without HTTP headers.
