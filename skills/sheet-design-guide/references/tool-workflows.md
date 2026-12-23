# Working safely in a live Sheet design

Use the [tool catalog](mcp-tools.md) for arguments, [web schema](web-schema.md)
for operations and [worked examples](worked-examples.md) for a complete build.
This page covers targeting, edits, review, verification and recovery.

## Target model

Carry these values forward from results. They are not interchangeable.

| Need | Read it from | Use it as |
|---|---|---|
| Design | `getSelection.designId`, `createDesign.id` or a matching `listDesigns` item | `designId` |
| Draft | `getSelection.draftId`, `createBranch.id` or a matching `listBranches` item | `draftId` on supported reads, writes, screenshots and exports. Omit on Main. |
| Page | `listPages.pages[]` → `pageId`, `name`, `bounded` | `pageId` for placing a new frame. Page 1 has no node; omit the field there. |
| Frame | `createFrame.frameId`, `captureWebsite.frameId` or the outline | `parentId` to add content, `rootId` for inspection and export |
| Section | `writeHtml.rootIds[]` or `getTreeSummary.outline` | `parentId` to append inside it. `#` in the outline is a marker, not part of the ID. |
| Revision | Latest read or write on **this design and draft** | `expectedRevision` for a transaction. Look under `result` for icon and shader writes. |

`getSelection` reflects the focused editor. An optional `designId` doesn't
force a match. Check `open`, `note`, `secondsAgo` and selection IDs. If focus
is missing, stale or disagrees with the request, resolve with a scoped read or
ask which layer. Never substitute the most recently updated design. An empty
selection can still identify the right canvas for “add a screen here”.

Read other agents' presence notes on every result. `listAgents` shows recent
activity, not a lock. A crossing warning means two committed edits touched
the same nodes on the same target within 30 seconds. If an edit
could collide, ask how to divide work. On a reported overlap after a write,
inspect what actually changed before doing anything else. Never undo someone
else's work to recover your own.

## Create a new design

1. Confirm the required tools are callable. `createDesign` starts empty on
   Page 1. Don't create a second design when the request is for another screen.
2. Stream new screens onto the canvas step by step: call `createFrame` first
   (desktop size or mobile preset; omit `left`/`top` for free space), then
   [`writeHtml`](web-authoring.md#write-html-into-a-design) with
   `parentId: frameId` for the shell, shared `<style>` (with `:root` variables)
   and first section, then one `writeHtml` per remaining section inside the
   returned shell ID. Pass `preview:"frame"` on the last section to inspect the
   rendered frame PNG. Never pack an entire multi-section screen into a single
   `writeHtml` call. When adding to an existing design, read its variables,
   components and relevant assets first.
3. For a requested website copy, use `captureWebsite {designId, url}` instead
   of an empty frame. It loads a signed-out Chrome profile. Choose `width`
   and `height` for the viewport, `fullPage` for loaded content up to 16 MP,
   and `waitMs` if needed. Media can be crops; check missing assets, overlays,
   text and layout. A capture doesn't reproduce site behavior or sign-in.
4. Inspect the resulting frame before extending the composition. If writing
   multiple screens, reuse styles and components, not repeated `<style>` blocks.

## Edit an existing design

| Question | Smallest useful read |
|---|---|
| Where is it? | `getTreeSummary` with `depth: 3` or `4`. Without `rootId` it shows Page 1. For another page, pass its ID as `rootId`, then zoom into a frame or group. If `truncated` or `(+… children)`, narrow the root or increase depth. |
| Why does it look this way? | `getComputedStyles` for **1–20 element IDs**. Compare `effective`, `styles` (matched CSS), `inline` and `box`. Use `includeSources:true` for bindings and rendered fonts. Text takes its parent's styles. |
| Which rule or binding do I edit? | `getWebDocument {designId, rootId}` → `document.nodes`, `stylesheets`, `components`, `instances`. A subtree can omit ancestors and other users of the same rule. Inspect other frames before a global change. |
| What is authored across the design? | `getWebCSS` for selectors and conditions, `getWebHTML` for serialized markup. `getWebHTML` takes `rootId`; `getWebCSS` doesn't. Scope reads on a large canvas. |

Use `setText` for one copy change. For mixed content, find the exact text
node rather than removing its sibling icon or span. Use `writeHtml` to **add**,
not update. It allocates new IDs. `replaceId` rewrites a subtree. A single plain element in its place keeps its
ID by default, unless it reuses a descendant's `data-sheet-node` or wraps the
target; multiple roots have no automatic root-ID retention (explicit eligible
`data-sheet-node` IDs are still honored), and component layers always get new
IDs, so use the returned `rootIds` for follow-up calls. Repeat `data-sheet-node`
on the descendants that stay, so they keep their IDs, comments, locks and
visibility; any other layer is new. Rules from `cssScope:"local"`
leave with the last layer they could match; global rules stay. A
`data-scope_…` attribute in `getWebHTML` ties a root to those rules: repeat it
to keep them, or leave it out when you send the section's full `<style>` again.
Check interactions and bindings before a requested replacement. Choose just
one of `parentId`, `replaceId`, `pageId`, or omit them all for Page 1. Pass
`expectedRevision` and a new `idempotencyKey` for each `writeHtml` or `setText`
intent.
Frame, page, icon, shader and variable creation have no caller retry key or
revision guard. Don't rely on an unadvertised argument for protection.

Use `applyWebTransaction` to preserve IDs, group related edits, require a
revision check or keep a known transaction ID. `node.patch` merges inline
styles or attributes; `rule.patch` changes all matches. A `null` key value
removes a declaration, exposing the cascade. For an instance, prefer
`instance.setProps`, then `instance.setOverride`. For a shared component edit,
read its `templateRootId` from `listComponents` and scope a document read there.

Use one labeled transaction per coherent change. `dryRun: true` checks against
the **current stored document** without saving. It isn't a lock or a visual
preview. Check `valid` and `fresh`, then remove `dryRun` to commit.
Inspect success and warnings before continuing. Writes already save;
`commitVersion` adds a named history checkpoint, not a branch or a merge.

## Publish with Git

Use `gitStatus` on the intended design and draft. Connect locally in History
or through `sheet git connect` first. Only use `confirmed: true` for actions
the user has authorized. Pass `gitStatus.targetId` as `expectedTarget` for every
Git change. Preserve the same design, draft and initialized MCP session.

Each push and draft PR first stops for one-time approval. Ask the user to
review the exact action in Sheet or run `sheet git approve` themselves.
Never approve your own request. Only after approval, repeat the identical
call in the same session within five minutes. Stop on denial or expiry.

1. Pass `branch` as `expectedBranch`. Use `version.id` from `commitVersion`.
   If `committed: false`, find the intended checkpoint with `listVersions`.
   Stop if you cannot identify it. Check `gitStatus` against that `versionId`.
   If it matches and the state is `committed`, go to step 3. If it matches
   and is `written`, review the diff and go to step 2. Otherwise, resolve
   incoming changes or index issues first, then use `writeGitVersion` with
   that ID. Inspect the diff and check `gitStatus` again.
2. Only use `commitGitVersion` for the same `versionId` in the `written` state.
   To combine design and code changes, commit them together in the checkout instead.
3. Review all outgoing commits. Use `pushGitBranch` with a configured `remote`
   and the reviewed full `head` as `expectedHead`. The whole branch is shared.
4. Use `createGitPullRequest` with the same remote and SHA, `base`, `title`
   and optional `body` for a same-repository GitHub.com draft PR. It uses local
   GitHub CLI authentication. GitHub resolves the live source branch. If it
   moved, report the returned link and check the draft before retrying.
5. For incoming files, use `checkedOutBranch` as `expectedBranch` for
   `openGitChanges`. Review the returned draft, including any design rename,
   with `compareBranch`. Resolve staged changes and Git conflicts in the checkout.

Stop on an error. Report the reason and preserve local work. If a network call
times out, verify the remote branch or existing PR before retrying. Never force
a push, change the destination or bypass branch protection to make it work.

## Use branches safely

1. For a proposal, `createBranch {designId, name}` forks Main. For an existing
   branch, match its ID and `status` with `listBranches`. Only `active` is
   writable. Don't create a new branch from Main assuming it contains changes
   from another draft.
2. Read, build and verify **on the draft**. `compareBranch {designId, draftId}`
   returns `mainRevision`, `draft.revision`, `summary`, `conflicts` and
   `unresolved`. Check for unintended changes as well as conflicts.
3. Leave it editable for continued work. `proposeBranch` freezes it for review;
   for claimed feedback use `proposeFix` instead. `reopenBranch` can restore a
   proposed or closed branch to active when authorized.
4. Only when authorized to merge, pass `mainRevision` as `expectedMainRevision`
   and **`draft.revision`** as `expectedDraftRevision` to `applyBranch`. If the
   comparison includes `expectedMainName`, pass it back unchanged. Map each
   conflict ID to `"main"` or `"draft"` in `resolutions` using agreed choices.
   Don't choose a winner for disputed work. If either side moved, compare again.
   Check `applied`, verify Main after success, and report its new revision.

## Review comments

For a read-only review don't claim work. For assigned fixes, keep the same
initialized MCP session throughout:

1. `listComments {designId}` for unresolved threads. Filter by `status`,
   `pageId` (`null` for Page 1), `author`, `agent` or `nodeId`. `status: "all"`
   includes closed work. Inspect `status.kind`: `open`, `assigned`, `working`,
   `proposed`, `resolved` or `dismissed`. `html` is null unless you pass
   `includeHtml: true`, which repeats the whole subtree of each thread's first
   anchored node, if present; prefer `getCommentContext` for one thread. When
   asked to wait, `waitForComments`
   checks assignments for this session (100–20,000 ms, default 15,000).
2. `claimComment {designId, commentId}` for one thread. For a shared
   `status.batchId`, claim **every** ID together using `commentIds` (up to 100).
   Claims last 30 seconds. Renew from the same session before expiry; if lost,
   recheck ownership before proceeding.
3. `getCommentContext {designId, commentId}` for the anchor, replies, markup,
   crop, HTML, styles and component details. Check `thread.messages[].attachments`
   against all returned pictures. For a missing one, pass `attachmentId` with
   `commentId` (or `threadId`). `includeImage: false` is text-only;
   `includeActivity: true` includes activity. Reply if the anchor is obsolete.
4. Make **one draft per batch**, address each thread and verify each crop and
   surrounding frame. Compare, then `proposeFix {designId, draftId, commentIds}`
   with the full set. This freezes the draft and links the review. Leave it
   for the reviewer. Applying the draft resolves the threads whose fix reached
   Main. A thread whose fix lost a conflict reopens, so list comments again
   after applying with a `"main"` resolution.
5. Direct fixes require reviewer permission (`allowDirectFix: true`) and a
   live claim. Use `applyWebTransaction` on Main so you know the transaction
   IDs. Verify, then `resolveComment {designId, commentId, transactionIds}`.
   Don't substitute revision numbers or changed node IDs. Use `resolved: false`
   to reopen when requested. A proposed thread follows the branch workflow.

### Anchor and markup payloads

`createComment` takes `designId`, `body`, optional `draftId`, and either
`nodeId` or `anchor`. An optional `markup` array stores drawing data. Anchor
and markup objects use `kind`.

| Anchor kind | Fields |
|---|---|
| `node` | `nodeId`, optional normalized `at: [x,y]` in 0–1, optional `fallback` |
| `text` | Authored text `nodeId`, `start` and exclusive `end` on UTF-8 byte boundaries, optional `fallback` |
| `region` | `pageId`, `rect: [x,y,width,height]` with positive size, optional `nodeIds` (up to 100) |
| `canvas` | `pageId`, `at: [x,y]` |

`pageId: null` means Page 1. A fallback is `{pageId, at: [x,y]}`. Regions,
fallbacks and drawings use page coordinates, not screenshot pixels. Coordinates
must be finite and within ±1,000,000. A comment can hold up to 64 shapes:
`arrow` with `from` and `to`, `box` or `highlight` with a positive `rect`, or
`freehand` with `points` (2–512 coordinate pairs).

```json
{
  "designId":"design_demo",
  "body":"Align the button with the text above it.",
  "anchor":{"kind":"region","pageId":null,"rect":[24,132,200,90]},
  "markup":[{"kind":"arrow","from":[24,132],"to":[24,208]}]
}
```

`replyToComment` adds replies, `editCommentMessage` edits your message and
`reactToComment` changes agreement. Threads belong to the design; `draftId`
scopes the document used for context where supported.

## Validate the visual result

Use the PNG after the `writeHtml` receipt when available. `preview:"frame"`
keeps your presence. `preview:"final"` ends it after a complete capture.
Check `preview.rootId`, `preview.complete`, `preview.skippedImages` and the
image. If the edit succeeded but the preview failed, inspect the current
revision with `getWebScreenshot`. Repeating an unkeyed write adds more layers.

`getWebScreenshot` returns a native PNG and metadata including `target`,
`revision`, `width` and `height`. Check them against the intended edit.
Capture the first complete composition, relevant refinements and final state.
Compare at the same size with the [visual review guide](design-craft.md).
Use `rootId` for an actual frame or drawn group. Omitting it captures Page 1,
which can span many screens.

`width` (200–3840, default 1440) changes the **Page 1 viewport**, not a fixed
frame's authored width. Named pages use their own viewport. `pixelRatio` (1–3)
changes output resolution, not layout. For responsive checks use real frame
sizes and matching container rules, or resize in a draft/preview. A successful
second PNG of a fixed frame doesn't prove mobile support.

### Without image vision

If the client drops image blocks but can read local images, `exportDesign`
with `format: "png"`, `rootId` and a new absolute `path` on the Sheet machine
can bridge the gap. Otherwise:

1. Request a render when possible. Confirm dimensions, target and revision.
2. Check the outline for missing or duplicate sections, order, sizes and
   instance props. Inspect the actual text and bindings with a scoped read.
3. Compare `getComputedStyles` boxes `[x,y,w,h]` in the same page layout.
   For example, for a 402 px frame at x=80, the right edge is 482. A button
   at x=352 with width 148 ends at 500: 18 px outside. Check the bottom edge
   of the last row against the frame, safe area and any fixed footer. Account
   for intentional overlaps, rounded measurements and scroll containers.
4. Check matched vs inline styles, token values, media/container conditions,
   relevant alt text and interaction records. Boxes can't establish glyph
   fit, actual image content, visual hierarchy or interaction behavior.
5. Report **structural** or **render-only** verification, what you couldn't
   inspect and how to open the result. Don't present these checks as visual QA.

## Export

Use the [format guide](assets-and-exports.md#pick-an-export) and test the
actual artifact. Test interactive paths in [Play](prototypes.md#try-the-result).
Return `openUrl` only when provided. Otherwise use the design ID and `openHint`;
don't fabricate editor links. End presence with `finishWork {designId}`
unless the last call already returned a complete final preview.

## Failure guide

| Signal | Next action |
|---|---|
| MCP `isError`, RPC error or failed connection | Read the message, verify the server and target. A transport failure doesn't establish whether a write landed. |
| Timed-out unkeyed append, capture, frame or design creation | Check `listDesigns`, `listPages` or the scoped tree for the intended result before retrying. These requests aren't idempotent. |
| Keyed write result lost | Retry only the identical request with its original transaction ID or `idempotencyKey`. `duplicate: true` means it already landed. Read `currentRevision` and check for intervening edits. |
| `applied: false` | Distinguish dry-run success from a no-op and `reason: "stale"`. For stale, re-read affected nodes, replan, retry once with a fresh ID. If contention persists, coordinate. |
| Blank frame or missing layer | Check design, draft, page, `parentId`, returned roots, import warnings, element box, visibility and clipping ancestors. Don't append a second copy to cover the first. |
| Styling didn't change | Inspect `inline`, winning declarations, `var()` values, actual container width and selector matches. Patch the winning source rather than stacking overrides. |
| Missing ID or bound-node rejection | Refresh the outline and bindings. Use an instance prop, override or slot, or edit the template when a shared change is intended. |
| Too large / no drawn area | Narrow `rootId`, use a drawn ancestor or lower `pixelRatio` (8192 px per side limit). If rendering still fails, keep valid work and report what remains unchecked. |
