# Assets and exports

## Assets

1. Use `listAssets { designId }` for this design's uploads plus shared assets.
   Omitting `designId` lists the whole library; only do that when requested.
   Use the returned `url` (`/api/asset/<id>`) rather than guessing a filename.
2. Call `uploadAsset` with the target `designId`, a display `name`
   and raw standard base64 `data` from an authorised image. Use a still PNG,
   JPEG or WebP up to 5 MiB, 8192px per side and 16 million pixels. Never send
   a path or URL. Uploading leaves the canvas revision unchanged.
   Check the live `uploadAsset` schema for `idempotencyKey` before using
   retries and after reconnecting. Never retry a keyed call without its key.
   Choose a fresh `idempotencyKey` on the first call. If the reply is lost,
   repeat the same key, design, name and bytes in the same library to recover
   the original asset. Stop on a conflict, missing asset or unsupported key.
   If a deleted design was restored, reconcile the upload before starting
   a new one. Sheet keeps a local fingerprint of used keys to block stale
   retries when a restored project reuses a design ID.
   Without a key, save the IDs from `listAssets { designId }` first.
   If the reply is lost, list the same design again.
   Only new IDs matching the trimmed name, media type and byte size are
   candidates. Even a single match could be another caller’s upload. If
   authorised, verify the bytes at the returned Sheet URL before reuse.
   Matching bytes prove content only. If ownership matters or you cannot
   verify a match, ask the user before choosing or retrying. Never retry
   automatically, even with no matches.
   Use the returned `url` in `writeHtml`. For larger files use the Assets tab.
3. For an `img`, set `alt`, reserve dimensions and choose `object-fit:cover`
   for an intentional crop or `contain` when the whole object must survive.
   Check the actual pixels. A valid box doesn't mean the intended image loaded.

Large library files live alongside the database, so backups need both
`sheet.db` and its adjacent `assets` directory.

## Pick an export

| Output | Route and behavior |
|---|---|
| PNG / JPG / WebP | `getWebScreenshot` for a PNG check, or `exportDesign` with `format: "png"`, `"jpg"` or `"webp"`. WebP keeps transparency like PNG. Use `rootId` for a frame crop. Set `pixelRatio` between 1 and 3 |
| HTML | `exportDesign` with `format: "html"`. Defaults to Page 1. Pass `rootId` for a page, frame or layer. Local images are embedded. The optional Tailwind browser script needs network access |
| React / Tailwind | `exportCode` with `format: "react"` or `"tailwind"`, `language: "tsx"` or `"jsx"`, and optional `rootId`. Or use `exportDesign` with `format: "tsx"` or `"jsx"` and optional `styling` |
| Effect UI | `exportCode` with `format: "effect-ui"` (or `format: "tailwind"`, `language: "effect-ui"`), or `exportDesign` with `format: "effect-ui"` and optional `styling: "css"` or `"tailwind"`. Outputs TypeScript for `effect/ui` and `effect/ui/html` |
| JSON | `exportDesign` with `format: "json"` for the **whole document** including other pages, regardless of `rootId`. Local assets stay references. Don't send it for a frame-only request. |
| SVG / PDF | Use `exportDesign` with `format: "svg"` or `"pdf"` and optional `rootId`. SVG retains supported vectors. PDF captures the region as a flattened image on one page, including overlapping artwork. A device frame is captured alone, without artwork that overlaps it |

An absolute `path` in an existing folder on **Sheet's machine** lets file
exports return metadata instead of embedding content in the MCP response.

For a **PDF deck**, check the current connection’s `exportDesign` schema
with `tools/list` or Code mode’s `search`. If the `format` enum lacks
`pdf-deck` or the schema lacks `rootIds`, report the missing support.
Never fall back to `pdf`. Older servers can silently export only Page 1.

Pass `format: "pdf-deck"` and `rootIds` without `rootId`. Use a `.pdf`
extension. Supply 1 to 32 entries in presentation order, including repeats.
Use `null` for Page 1. Before delivery, match `pageCount` to the list length
and `pages[].rootId` to the ordered list. Check dimensions and missing images.

If a page exceeds 8,192 raster pixels per side, lower `pixelRatio` to 1.
If it still exceeds the limit, choose a smaller root or get permission
to resize the layer.
`width` affects only Page 1 layout. Split decks above 64 million pixels
total, counting repeats. The PDF limit is 8 MiB inline before base64
encoding or 64 MiB with a path.

Use a new filename. To replace a file with `exportDesign`, get the user's
approval first, then pass `confirmed: true`. Check the returned path, bytes
and revision. Deliver the file, not a path the recipient can't access.
With no `path`, raster exports arrive as image blocks. SVG and PDF return
`data` as UTF-8 text and base64 respectively. Use a path for large files.
Check `complete` and `skippedImages` for both. Inspect SVG `warnings` for
omitted markup and effects, and PDF `limitation` for rendering differences.

Check `complete` on PNG, JPG and WebP exports, even when the file was saved.
`skippedImages` lists affected node IDs and reasons. Host paths and `file:`
URLs are blocked. Use Sheet assets, data URLs or accessible web images instead.
If `limitation` reports missing effects, retry on a machine with a usable GPU
rather than changing the design.

React exports also embed local images. A missing local image stops the export.
Restore or replace the asset before retrying.

Before handoff, open the raster and check its crop, dimensions and transparency
(prefer PNG for transparency); render HTML at the requested viewport; compile
or inspect React in its target project; parse JSON and check scope. Report
what you actually tested. Exports are one-way, not a synchronized editing path.

Use the Design inspector's **Export** section for per-layer presets. Add one
or more 1×, 2×, or 3× outputs in PNG, JPG, SVG, or PDF. The filename uses the
layer name and preset suffix. Keep names distinct and suffixes free of path
characters. The image in the Export tab is a **Canvas preview**. Inspect the
actual SVG, PDF, or browser output for format-specific differences.

Use `rootId: frameId` for a mobile screen without device chrome. At 3× the
default 402 × 874 screen exports at 1206 × 2622 pixels. Paper shaders render
a still in PNG/JPG/WebP, so author a fallback background when delivering HTML.
