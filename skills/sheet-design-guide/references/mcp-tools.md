# Sheet MCP tools

## Connect from any client

1. Use the Sheet tools exposed by your client. They may appear as
   `sheet.writeHtml`, `mcp__sheet__writeHtml` or a searchable catalog. Match
   the final tool name exactly, including case. Send **one arguments object**
   per call. Don't send an MCP envelope through an already-wrapped tool.
2. If the server isn't connected, open Sheet on the same machine. Use
   **Settings → Agents** to connect the client or copy the live MCP address.
   Default: Streamable HTTP `http://127.0.0.1:4100/mcp`. Refresh the client's
   tools after setup. `GET /ready` on that origin checks the service, not
   access to a specific design. A remote runner's `127.0.0.1` is not the
   designer's computer. Don't expose the local server publicly.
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
| `setText` but no transaction tool | Edit a single unambiguous text value. Not a way to resolve feedback that requires a known transaction ID. |
| Typed transactions but no `writeHtml` | Use `node.insert` and `rule.insert` with the [web schema](web-schema.md); insert parents first. |
| No `getSelection` | For an explicit design and frame use scoped reads. For an ambiguous “this” ask for the target; don't guess from list order. |
| No visible image blocks | Use [file or geometry checks](tool-workflows.md#without-image-vision). Report the level of verification. |

## Argument catalog

The table lists argument names for the available tools. The callable server’s
`tools/list` response gives exact JSON Schema, including types, defaults,
enums, and bounds. Sheet’s installed skill also includes `mcp-tools.json`, a
snapshot embedded directly from `apps/native/crates/sheet-server/src/tools.json`.

The convention below marks fields required by the advertised schema. Some
tools require one of several optional fields at runtime. For instance,
`claimComment` needs `commentId` or `commentIds`, and `createComment` needs
`anchor` or `nodeId`. Tool calls take the objects below as their arguments.

For payloads that the advertised schema describes as generic objects, read
[transactions](web-schema.md), [prototype interactions](prototypes.md),
[assets](assets-and-exports.md), or [comment anchors and markup](tool-workflows.md#review-comments).

## Read and orient

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `listDesigns` | — | — |
| `getSelection` | — | `designId`, `draftId`, `strict`, `compact`, `limit`, `maxBytes`, `cursor` |
| `getTreeSummary` | `designId` | `draftId`, `rootId`, `depth`, `pageId`, `query`, `field`, `property`, `limit`, `maxBytes`, `cursor` |
| `getWebDocument` | `designId` | `draftId`, `rootId`, `nodesOnly`, `nodeIds`, `ifChangedSince`, `limit`, `maxBytes`, `cursor` |
| `getWebHTML` | `designId` | `draftId`, `rootId` |
| `getWebCSS` | `designId` | `draftId` |
| `getComputedStyles` | `designId`, `nodeIds` | `draftId`, `includeSources`, `partial` |
| `checkFonts` | `families` | `weight`, `style`, `sample` |
| `listAgents` | `designId` | — |
| `getPlayState` | `designId` | — |
| `getPlayUrl` | `designId`, `rootId` | `draftId`, `device`, `compare` |
| `createHandOffLink` | `designId` | `draftId` |

`getPlayUrl` (top-level frame, 8 hours) and `createHandOffLink` (7 days, cannot be
revoked) return links that open only on this computer. Do not present them as web
share links, and create a hand-off link only when the person asks for one.

## Edit and author

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `applyWebTransaction` | `designId`, `expectedRevision`, `transaction` | `draftId`, `dryRun`, `verbose` |
| `writeHtml` | `designId`, `html` | `draftId`, `parentId`, `pageId`, `replaceId`, `label`, `expectedRevision`, `idempotencyKey`, `cssScope`, `preview` |
| `editLayer` | `designId`, `expectedRevision`, `nodeId`, `action` | `draftId`, `idempotencyKey`, `mapIds`, `targetId`, `position` |
| `setText` | `designId`, `nodeId`, `text` | `draftId`, `expectedRevision`, `idempotencyKey` |
| `styleTextRange` | `designId`, `nodeId`, `start`, `end`, `expectedRevision`, `idempotencyKey` | `draftId`, `color`, `fontWeight` |
| `setInteractions` | `designId`, `nodeId`, `interactions` | `draftId`, `expectedRevision` |
| `listVariables` | `designId` | `draftId` |
| `setVariables` | `designId` | `modes`, `deleteModes`, `draftId`, `variables`, `rename`, `changedOnly` |
| `listComponents` | `designId` | `draftId` |
| `getComponent` | `designId` | `draftId`, `componentId`, `instanceId`, `includeCode` |
| `importComponent` | `designId`, `symbol`, `code`, `expectedRevision` | `draftId`, `repository`, `path`, `componentId`, `baseRevision`, `css`, `dependencies`, `defaults`, `options`, `reviewedBaseline`, `confirmed` |
| `linkComponentUsage` | `designId`, `instanceId`, `expectedRevision` | `draftId`, `path`, `owner`, `code`, `tag`, `key`, `baseRevision`, `unlink`, `confirmed` |
| `previewComponentSync` | `designId`, `scope`, `code` | `draftId`, `instanceId`, `componentId`, `usageCode`, `variantName`, `variantValue`, `proposedDefinition`, `includeSlots` |
| `confirmComponentSync` | `designId`, `scope`, `code`, `previewId`, `expectedRevision`, `confirmed`, `appliedFiles` | `draftId`, `instanceId`, `componentId`, `usageCode`, `variantName`, `variantValue`, `proposedDefinition`, `includeSlots` |
| `resetInstance` | `designId`, `instanceId`, `expectedRevision` | `draftId`, `slot`, `dryRun`, `confirmed` |

The table lists unconditional schema requirements. Choose the other inputs by intent:

- `getComponent` needs `componentId` for a definition or `instanceId` for a placed use.
  With `includeCode:false`, check `instance.textBindings` without the TSX. A
  prop and its visible text may differ. Changing that prop clears its mapped
  text overrides. To reveal the existing value without resetting the slot or
  other props, use `instance.clearOverride` on that live `nodeId`.
- `resetInstance` previews with `dryRun:true`. Show the changes and get
  approval before passing `confirmed:true` at the same revision. Omit `slot`
  only for a whole-instance reset.
- `linkComponentUsage` needs `path`, `owner` and `code` to link, or `unlink:true` and `confirmed:true` to disconnect the use.
- Preview `instance` with `instanceId` and the usage file as `code`. Preview `component` with `componentId` (or `instanceId` to promote its overrides) and the definition file. For `variant`, pass `instanceId`, a new `variantValue`, the definition file as `code` and `usageCode` if the usage is in another file. `variantName` defaults to `variant`.
- After approval and applying the exact preview, repeat **all original preview inputs** with `previewId`, `expectedRevision`, `confirmed:true` and `appliedFiles` mapping each edited path to its complete updated contents.

## Designs, pages, versions, and branches

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `createDesign` | `name` | — |
| `renameDesign` | `designId`, `name` | — |
| `deleteDesign` | `designId`, `confirmed` | — |
| `listPages` | `designId` | `draftId` |
| `createPage` | `designId` | `draftId`, `name`, `width`, `height`, `background`, `open` |
| `listFramePresets` | — | `group` |
| `captureWebsite` | `designId`, `url` | `draftId`, `pageId`, `replaceId`, `expectedRevision`, `width`, `height`, `fullPage`, `waitMs` |
| `createFrame` | `designId` | `draftId`, `preset`, `width`, `height`, `name`, `pageId`, `left`, `top` |
| `listVersions` | `designId` | `draftId`, `limit` |
| `commitVersion` | `designId`, `message` | `draftId` |
| `gitStatus` | `designId` | `draftId` |
| `openGitChanges` | `designId`, `expectedTarget`, `expectedBranch`, `confirmed` | `draftId` |
| `writeGitVersion` | `designId`, `expectedTarget`, `expectedBranch`, `versionId`, `confirmed` | `draftId` |
| `commitGitVersion` | `designId`, `expectedTarget`, `expectedBranch`, `versionId`, `confirmed` | `draftId` |
| `pushGitBranch` | `designId`, `expectedTarget`, `expectedBranch`, `expectedHead`, `remote`, `confirmed` | `draftId` |
| `createGitPullRequest` | `designId`, `expectedTarget`, `expectedBranch`, `expectedHead`, `remote`, `base`, `title`, `confirmed` | `draftId`, `body` |
| `listBranches` | `designId` | — |
| `createBranch` | `designId`, `name` | — |
| `compareBranch` | `designId`, `draftId` | — |
| `proposeBranch` | `designId`, `draftId` | `description` |
| `reopenBranch` | `designId`, `draftId` | — |
| `applyBranch` | `designId`, `draftId`, `expectedMainRevision`, `expectedDraftRevision` | `expectedMainName`, `resolutions` |
| `closeBranch` | `designId`, `draftId`, `confirmed` | — |
| `finishWork` | `designId` | — |

## Shaders and assets

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `searchIcons` | — | `query`, `library`, `limit` |
| `insertIcon` | `designId`, `library`, `name` | `draftId`, `parentId`, `pageId`, `color`, `size`, `strokeWidth` |
| `insertSvg` | `designId`, `svg` | `draftId`, `name`, `parentId`, `pageId`, `size`, `color`, `left`, `top` |
| `styleIcon` | `designId`, `nodeId` | `draftId`, `color`, `size`, `strokeWidth` |
| `listShaders` | — | `compact`, `shader` |
| `insertShader` | `designId`, `shader` | `draftId`, `parentId`, `pageId`, `width`, `height`, `left`, `top`, `params` |
| `styleShader` | `designId`, `nodeId` | `draftId`, `width`, `height`, `params` |
| `listAssets` | — | `designId` |

## Review and delivery

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `listComments` | `designId` | `draftId`, `nodeId`, `pageId`, `author`, `status`, `agent`, `includeHtml` |
| `waitForComments` | `designId` | `draftId`, `nodeId`, `pageId`, `author`, `timeoutMs`, `agent`, `includeImage` |
| `getCommentContext` | `designId` | `commentId`, `threadId`, `draftId`, `includeImage`, `includeActivity`, `attachmentId` |
| `createComment` | `designId`, `body` | `nodeId`, `draftId`, `anchor`, `markup` |
| `replyToComment` | `designId`, `commentId`, `body` | — |
| `editCommentMessage` | `designId`, `commentId`, `messageId`, `body` | — |
| `reactToComment` | `designId`, `commentId`, `messageId` | `agree` |
| `claimComment` | `designId` | `commentId`, `commentIds` |
| `proposeFix` | `designId`, `draftId` | `commentId`, `commentIds` |
| `resolveComment` | `designId`, `commentId` | `resolved`, `transactionIds` |
| `getWebScreenshot` | `designId` | `draftId`, `rootId`, `width`, `pixelRatio`, `previewScale`, `maxPixels`, `region` |
| `exportDesign` | `designId`, `format` | `draftId`, `styling`, `path`, `confirmed`, `rootId`, `width`, `pixelRatio`, `embedFonts`, `fullCss` |
| `exportCode` | `designId` | `draftId`, `rootId`, `format`, `language`, `path`, `fullCss` |

## Read results before continuing

- `listDesigns` returns an array with each design’s `id`, `name`, `revision`,
  and agents. `blank: true` marks an empty Main canvas; revision 0
  alone doesn't, since a design opened from Git starts there with its layers.
  The macOS app bundle also returns a local `openUrl`
  for the design. You can always open a design by pasting its ID into Sheet’s
  search palette (⌘K on macOS, Ctrl+K elsewhere). `getWebDocument` returns `status: "ready"`,
  `designId`, `name`, `revision`, and `document`. Read a branch’s revision
  from a branch-scoped result.
- `applyWebTransaction` returns `applied`, `revision`, and on success
  `changedNodeIds`. Read the full result when `applied` is false. A valid dry
  run, a stale revision, and a convenience tool no-op are distinct results.
  On a dry run check both `valid` (document) and `fresh` (revision).
- `writeHtml` takes **one** of `parentId`, `pageId`, `replaceId`, or none
  for Page 1. It and `setText` accept an optional `expectedRevision` and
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
- `finishWork` accepts only `designId` and ends your presence for that design.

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
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"getSelection","arguments":{}}}
```

4. Check both RPC `error` and `result.isError`. Read **all** `result.content`
   blocks. JSON results are usually encoded in a text block. Images are
   separate base64 blocks with `mimeType`; decode to an image viewer rather
   than dumping bytes into context. Read trailing collaboration notes too.
   On an expired session, initialize again and recheck target, claims and
   prior writes. Never replay a whole batch blindly.
5. Send `finishWork` unless a complete final preview ended work on that design.
   For HTTP, close the session
   with `DELETE /mcp` and its session header. For stdio, use the same RPC
   messages one per line in a single process, without HTTP headers.
