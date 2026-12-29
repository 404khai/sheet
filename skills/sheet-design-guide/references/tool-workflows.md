# Working safely in a live Sheet design

Route operation names through the [tool mapping](mcp-tools.md#tool-mapping).
See [web schema](web-schema.md) for transaction shapes and
[worked examples](worked-examples.md) for a complete build.
This page covers targeting, edits, review, verification and recovery.

## Target model

Carry these values forward from results. They are not interchangeable.

| Need | Read it from | Use it as |
|---|---|---|
| Design | Named lookup via `context` (`designId` for the outline, `id` in a list), `getSelection.designId` or `createDesign.id` | `designId` |
| Page | `listPages.pages[]` → `pageId`, `name`, `bounded` | `pageId` for placing a new frame. Page 1 has no node; omit the field there. |
| Frame | `writeHtml.frameId` with a preset, `createFrame.frameId`, `captureWebsite.frameId` or the outline | `parentId` to add content, `rootId` for inspection and export |
| Section | `writeHtml.rootIds[]` or `getTreeSummary.outline` | `parentId` to append inside it. `#` in the outline is a marker, not part of the ID. |
| Revision | Latest read or write on **this design** | `expectedRevision` for a transaction. Look under `result` for icon and shader writes. |

`getSelection` reflects the focused editor. An optional `designId` doesn't
force a match. Check `open`, `note`, `secondsAgo` and selection IDs. If focus
is missing, stale or disagrees with the request, resolve with a scoped read or
ask which layer. Never substitute the most recently updated design. An empty
selection can still identify the right canvas for “add a screen here”.

Read other agents' presence notes on every result. `listAgents` shows recent
activity, not a lock. A crossing warning means two committed edits touched
the same nodes within 30 seconds. If an edit
could collide, ask how to divide work. On a reported overlap after a write,
inspect what actually changed before doing anything else. Never undo someone
else's work to recover your own.

## Create a new design

1. Confirm the required tools are callable. `createDesign` starts empty on
   Page 1. Don't create a second design when the request is for another screen.
2. On a confirmed blank canvas, send one sized root and shared `<style>`
   with [`writeHtml`](web-authoring.md#write-html-into-a-design). On a phone,
   pass `preset` with that write if supported and size the content to the
   frame. For custom placement or an unfamiliar safe area, use `design`
   with `op:"createFrame"` first, then write inside `parentId:frameId`.
   Split long pages into cohesive sections as needed. Carry forward
   `namedIds` for later writes. Pass `preview:"final"` on the last write
   and inspect the frame PNG. In existing work, reuse variables, components
   and relevant assets.
3. For a requested website copy, call `insert` with `op:"captureWebsite"`,
   `designId` and `url` instead of creating an empty frame. It loads a signed-out Chrome profile. Choose `width`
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
| What is authored across the design? | `getWebCSS` for selectors and conditions, `getWebHTML` for serialized markup. Both take `rootId`; scoped CSS leaves out rules and variables that subtree can't use. Scope reads on a large canvas. |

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
A preset in `writeHtml` shares the write's key and revision guard.
The separate `createFrame` operation, page creation, icon and shader insertion
and variable updates lack these guards. Check live signatures before relying
on protection.

Use `applyWebTransaction` to preserve IDs, group related edits, require a
revision check or keep a known transaction ID. `node.patch` merges inline
styles or attributes; `rule.patch` changes all matches. A `null` key value
removes a declaration, exposing the cascade. For an instance, prefer
`instance.setProps`, then `instance.setOverride`. For a shared component edit,
read its `templateRootId` from `listComponents` and scope a document read there.

Use one labeled transaction per coherent change. `dryRun: true` checks against
the **current stored document** without saving. It isn't a lock or a visual
preview. For an overflow check, confirm that the connected server advertises
`checkOverflowIn` in the `applyWebTransaction` signature in the `edit`
description returned by `tools/list`. Pass the ID of a frame that stays top-level and has a layout box
before and after the edit. Deleting the frame,
nesting it under another element or hiding it with `display:none` fails the check.

If you requested a check, require a `frameOverflow` report for that frame. A
missing report means no check was confirmed, even when `valid` and `fresh` are
true. Review `warnings` for new edge crossings. If `incomplete` is true, image
sizes may be missing. Only the first 20 warnings are listed. If `total` exceeds
the list length, review the remaining crossings with smaller previews or a
separate layout inspection. Resolve any gaps before relying on the check.

Check `valid` and `fresh`, then remove both `dryRun` and `checkOverflowIn` to commit.
Inspect success and warnings before continuing. Writes already save.

## Version designs with Git

Git is the only version history. Sheet has no versions, drafts or branches,
and rejects `draftId`. The `listDesigns` list (omit `name`) includes each
project design’s `files` folder, such as `designs/checkout`. Sheet writes it shortly after
each edit and loads changes made to it, so use your own Git tools there:

1. To try something risky, check out a branch or commit first. The canvas
   follows the files after a switch.
2. Run `sheet project sync` before staging if the app may still be writing.
   Review the diff and commit the design folder with the code it belongs to.
   Commit and push only when asked.
3. Resolve merge conflicts in the files. Sheet leaves unreadable files alone
   and resumes syncing when they parse. Never edit IDs by hand.
4. Compare committed designs with `sheet git diff <base> <head> <report.html>`.

Files win. Canvas edits that had not reached the files are kept as a separate
design named “… (unsaved edits)”. Mention it if you caused one.

## Review comments

For a read-only review don't claim work. For assigned fixes, keep the same
initialized MCP session throughout:

1. `listComments {designId}` for unresolved threads. Filter by `status`,
   `pageId` (`null` for Page 1), `author`, `agent` or `nodeId`. `status: "all"`
   includes closed work. Inspect `status.kind`: `open`, `assigned`, `working`,
   `resolved` or `dismissed`. `html` is null unless you pass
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
4. Fix the design with `applyWebTransaction` so you know the transaction IDs.
   Address each thread and verify each crop and the surrounding frame.
5. `resolveComment {designId, commentId, transactionIds}` for each thread you
   fixed. It needs a live claim. Don't substitute revision numbers or changed
   node IDs. If the reviewer should decide, reply and leave the thread open.
   Use `resolved: false` to reopen when requested.

### Anchor and markup payloads

`createComment` takes `designId`, `body`, and either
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

Example arguments for `comment`:

```json
{
  "op":"createComment",
  "designId":"design_demo",
  "body":"Align the button with the text above it.",
  "anchor":{"kind":"region","pageId":null,"rect":[24,132,200,90]},
  "markup":[{"kind":"arrow","from":[24,132],"to":[24,208]}]
}
```

`replyToComment` adds replies, `editCommentMessage` edits your message and
`reactToComment` changes agreement.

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
sizes and matching container rules, or resize a copy. A successful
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
| Blank frame or missing layer | Check design, page, `parentId`, returned roots, import warnings, element box, visibility and clipping ancestors. Don't append a second copy to cover the first. |
| Styling didn't change | Inspect `inline`, winning declarations, `var()` values, actual container width and selector matches. Patch the winning source rather than stacking overrides. |
| Missing ID or bound-node rejection | Refresh the outline and bindings. Use an instance prop, override or slot, or edit the template when a shared change is intended. |
| Too large / no drawn area | Narrow `rootId`, use a drawn ancestor or lower `pixelRatio` (8192 px per side limit). If rendering still fails, keep valid work and report what remains unchecked. |

### Repair a deeply nested design

If an older design exceeds 128 nested elements, back up the library and assets
before repair. With the ID from `context` (`{"op":"listDesigns"}`), call `inspect`
with `op:"getWebDocument"`, `designId` and `fields:["roots","nodes"]` to read
the revision and `parentId` links without rendering.

Call `edit` with `op:"applyWebTransaction"`, `designId`, the revision you read
as `expectedRevision`, `dryRun:true` and a `transaction` containing only
`node.move` operations. Bring every branch within the limit in one transaction.
Omit `checkOverflowIn` because it requires layout.
When both `valid` and `fresh` are true, apply the same transaction without
`dryRun` and check the layout.
