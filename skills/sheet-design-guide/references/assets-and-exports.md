# Assets and exports

## Assets

1. Use `listAssets { designId }` for this design's uploads plus shared assets.
   Omit `designId` to inspect the whole library. Use `/api/asset/<id>` for
   local image references.
2. Drop an image onto the canvas or add it through the app's Assets tab.
   Uploads are library entries until placed, and ownership is at the design
   level.

Large library files live alongside the database, so backups need both
`sheet.db` and its adjacent `assets` directory.

## Pick an export

| Output | Route and behavior |
|---|---|
| PNG / JPG | `getWebScreenshot` for a PNG check, or `exportDesign` with `format: "png"` or `"jpg"`. Use `rootId` for a frame crop. Set `pixelRatio` between 1 and 3 |
| HTML | `exportDesign` with `format: "html"`. Defaults to Page 1. Pass `rootId` for a page, frame or layer. Local images are embedded. The optional Tailwind browser script needs network access |
| React / Tailwind | `exportCode` with `format: "react"` or `"tailwind"`, `language: "tsx"` or `"jsx"`, and optional `rootId`. Or use `exportDesign` with `format: "tsx"` or `"jsx"` and optional `styling` |
| JSON | `exportDesign` with `format: "json"` for the authored model |
| SVG / PDF | Use the native Export inspector. SVG retains supported vector shapes, gradients, images and text; shaders and blur need a raster capture. PDF is one page with a flattened raster image |

An absolute `path` in an existing folder lets file exports return metadata
instead of embedding the content in the MCP response.

React exports also embed local images. A missing local image stops the export.
Restore or replace the asset before retrying.

Use the Design inspector's **Export** section for per-layer presets. Add one
or more 1×, 2×, or 3× outputs in PNG, JPG, SVG, or PDF. The filename uses the
layer name and preset suffix. Keep names distinct and suffixes free of path
characters. The image in the Export tab is a **Canvas preview**. Inspect the
actual SVG, PDF, or browser output for format-specific differences.

Use `rootId: frameId` for a mobile screen without device chrome. At 3× the
default 402 × 874 screen exports at 1206 × 2622 pixels. Paper shaders render
a still in PNG/JPG, so author a fallback background when delivering HTML.
