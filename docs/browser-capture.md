# Browser Capture (Capture to Sheet)

Sheet can import rendered web pages as editable frames, boxes, text runs, and cropped image assets in two ways: the **Capture to Sheet** Chrome extension (from source) or the `captureWebsite` MCP tool.

## Capture a browser tab (Chrome extension)

The Chrome Web Store listing is pending, and the Chrome extension row in **Settings → General** is currently hidden on `main`. To use the extension from a source checkout:

1. On macOS, Windows or Linux, install Node.js 22.18 or newer. From the repository root, run:

   ```sh
   cd extensions/browser-capture
   npm ci
   npm run build
   ```

2. Start Sheet. In Chrome, open `chrome://extensions`, enable **Developer mode**, click **Load unpacked**, and select **`extensions/browser-capture/dist`**, not the source folder. Pin **Capture to Sheet** for quick access.
3. Open a webpage, scroll to the view you want, and let it finish loading. Click **Capture to Sheet → Capture visible page**. Keep the popup open until the new design appears in Sheet Home.

After updating the source, run `npm run build` again and reload the extension on `chrome://extensions`.

### Privacy and permissions

The popup uses `activeTab` and `scripting` on demand. It checks `/ready` on `127.0.0.1:4100` (release), then `127.0.0.1:4101` (development) if needed. Clicking capture sends measured layers and, only when needed, one viewport PNG to `/api/capture` on the connected local server. Sheet keeps only the cropped images used by imported layers.

The extension briefly hides editable text that overlaps image crops while taking the PNG. This keeps a second copy of the words out of the background without erasing icons drawn with CSS. It restores the text after the screenshot, with a fallback timer if the popup closes.

Visible personal information on the tab can appear in captured text and pixels (including overlays on images) — check the tab before capturing it. The extension has no background worker and no permission to browse your history.

## Capture a URL with an AI agent (`captureWebsite`)

Ask a connected MCP agent to call `captureWebsite` with a design ID and URL — no browser extension required:

```json
{
  "designId": "<design id>",
  "url": "https://www.google.com/",
  "width": 1440,
  "height": 900,
  "fullPage": false,
  "waitMs": 800
}
```

- The tool launches a temporary signed-out Chromium profile. Set `SHEET_CHROME` to your Chromium/Chrome executable path if auto-detection fails. On Linux, Chromium Snap uses a temporary profile under `~/snap/chromium/common` because Snap has a private `/tmp`. If AppArmor still blocks startup, [use a non-Snap browser](./troubleshooting.md#imports-and-browser-capture).
- Pass `pageId` for a named page or `draftId` for an active draft.
- The temporary browser requests reduced motion to avoid capturing entrance animations midway. For sites still loading or animating, increase `waitMs` up to `8000`.
- Set `fullPage: true` to capture already-loaded content below the fold.
- The tool returns the new frame ID, revision, and layer counts. Inspect the result visually with `getWebScreenshot`.

## Fidelity and limits

Both capture paths measure rendered rectangles and wrapped text ranges in an isolated world. Sheet freezes geometry in CSS pixels and inserts a frame, nested boxes, text runs, and image assets in one transaction.

- **Editable:** Visible text becomes separate text runs, including wrapped lines and text in open shadow roots. Boxes, borders, solid fills and supported gradients remain styled layers. Layout is fixed, not responsive.
- **Converted to cropped images:** Media elements, canvas, SVGs, iframes, image sprites and some generated content become cropped raster images (crops can include overlapping content). A canvas-only site has no underlying DOM text to extract. Chrome blocks injection on internal pages and the Chrome Web Store.
- **Not imported:** Page scripts, form values, and external image references are not imported as model data.
- **Differences to expect:** Fonts must be installed or bundled in Sheet. Complex transforms, filters, background images behind text, generated content, stacking contexts, and clipping can differ from Chrome. Personalization, consent banners, and lazy loading also affect what Chrome renders.
- **Hard limits:** 6,000 layers, 16 megapixels of page area, 32 megapixels of screenshot pixels, and 32 MiB per capture message.
