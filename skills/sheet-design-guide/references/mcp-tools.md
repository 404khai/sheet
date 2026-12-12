# Sheet MCP tools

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
| `getSelection` | — | `designId` |
| `getTreeSummary` | `designId` | `draftId`, `rootId`, `depth` |
| `getWebDocument` | `designId` | `draftId`, `rootId` |
| `getWebHTML` | `designId` | `draftId` |
| `getWebCSS` | `designId` | `draftId` |
| `getComputedStyles` | `designId`, `nodeIds` | `draftId` |
| `listAgents` | `designId` | — |
| `getPlayState` | `designId` | — |

## Edit and author

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `applyWebTransaction` | `designId`, `expectedRevision`, `transaction` | `draftId`, `dryRun`, `verbose` |
| `writeHtml` | `designId`, `html` | `draftId`, `parentId`, `pageId`, `replaceId`, `label` |
| `setText` | `designId`, `nodeId`, `text` | `draftId` |
| `setInteractions` | `designId`, `nodeId`, `interactions` | `draftId`, `expectedRevision` |
| `listVariables` | `designId` | `draftId` |
| `setVariables` | `designId` | `modes`, `deleteModes`, `draftId`, `variables`, `rename` |
| `listComponents` | `designId` | `draftId` |

## Designs, pages, versions, and branches

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `createDesign` | `name` | — |
| `renameDesign` | `designId`, `name` | — |
| `deleteDesign` | `designId`, `confirmed` | — |
| `listPages` | `designId` | `draftId` |
| `createPage` | `designId` | `draftId`, `name`, `width`, `height`, `background`, `open` |
| `listFramePresets` | — | — |
| `captureWebsite` | `designId`, `url` | `draftId`, `pageId`, `width`, `height`, `fullPage`, `waitMs` |
| `createFrame` | `designId` | `draftId`, `preset`, `width`, `height`, `name`, `pageId`, `left`, `top` |
| `listVersions` | `designId` | `draftId`, `limit` |
| `commitVersion` | `designId`, `message` | `draftId` |
| `listBranches` | `designId` | — |
| `createBranch` | `designId`, `name` | — |
| `compareBranch` | `designId`, `draftId` | — |
| `proposeBranch` | `designId`, `draftId` | `description` |
| `reopenBranch` | `designId`, `draftId` | — |
| `applyBranch` | `designId`, `draftId`, `expectedMainRevision`, `expectedDraftRevision` | `resolutions` |
| `closeBranch` | `designId`, `draftId`, `confirmed` | — |
| `finishWork` | `designId` | — |

## Shaders and assets

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `searchIcons` | — | `query`, `library`, `limit` |
| `insertIcon` | `designId`, `library`, `name` | `draftId`, `parentId`, `pageId`, `color`, `size`, `strokeWidth` |
| `insertSvg` | `designId`, `svg` | `draftId`, `name`, `parentId`, `pageId`, `size`, `color`, `left`, `top` |
| `styleIcon` | `designId`, `nodeId` | `draftId`, `color`, `size`, `strokeWidth` |
| `listShaders` | — | — |
| `insertShader` | `designId`, `shader` | `draftId`, `parentId`, `pageId`, `width`, `height`, `left`, `top`, `params` |
| `styleShader` | `designId`, `nodeId` | `draftId`, `width`, `height`, `params` |
| `listAssets` | — | `designId` |

## Review and delivery

| Tool | Required arguments | Optional arguments |
|---|---|---|
| `listComments` | `designId` | `draftId`, `nodeId`, `pageId`, `author`, `status`, `agent` |
| `waitForComments` | `designId` | `draftId`, `nodeId`, `pageId`, `author`, `timeoutMs`, `agent`, `includeImage` |
| `getCommentContext` | `designId` | `commentId`, `threadId`, `draftId`, `includeImage`, `includeActivity`, `attachmentId` |
| `createComment` | `designId`, `body` | `nodeId`, `draftId`, `anchor`, `markup` |
| `replyToComment` | `designId`, `commentId`, `body` | — |
| `editCommentMessage` | `designId`, `commentId`, `messageId`, `body` | — |
| `reactToComment` | `designId`, `commentId`, `messageId` | `agree` |
| `claimComment` | `designId` | `commentId`, `commentIds` |
| `proposeFix` | `designId`, `draftId` | `commentId`, `commentIds` |
| `resolveComment` | `designId`, `commentId` | `resolved`, `transactionIds` |
| `getWebScreenshot` | `designId` | `draftId`, `rootId`, `width`, `pixelRatio` |
| `exportDesign` | `designId`, `format` | `draftId`, `styling`, `path`, `rootId`, `width`, `pixelRatio` |
| `exportCode` | `designId` | `draftId`, `rootId`, `format`, `language`, `path` |

## Read results before continuing

- `listDesigns` returns an array with each design’s `id`, `name`, `revision`,
  `openHint`, and agents. The macOS app bundle also returns a local `openUrl`
  for the design. You can always open a design by pasting its ID into Sheet’s
  search palette (⌘K on macOS, Ctrl+K elsewhere). `getWebDocument` returns `status: "ready"`,
  `designId`, `name`, `revision`, and `document`. Read a branch’s revision
  from a branch-scoped result.
- `applyWebTransaction` returns `applied`, `revision`, and on success
  `changedNodeIds`. Read the full result when `applied` is false. A valid dry
  run, a stale revision, and a convenience tool no-op are distinct results.
- Writers can return revision fields directly or inside `result`. Use the
  returned revision for that target or refresh it with `getWebDocument`.
- `listAssets` returns asset IDs, URLs, media types, names, and sizes. The
  optional `designId` narrows the library to that design’s uploads and shared
  assets. Asset uploads and comment writes do not advance canvas revisions.
- `finishWork` accepts only `designId` and ends your presence for that design.
