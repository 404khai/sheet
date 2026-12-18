# Browser Capture (Capture to Sheet)

Sheet can import rendered web pages as editable frames, boxes, text runs, and cropped image assets in two ways: the **Capture to Sheet** Chrome extension (from source) or the `captureWebsite` MCP tool.

## Capture a browser tab (Chrome extension)

The Chrome Web Store listing is pending, and the Chrome extension row in **Settings → General** is currently hidden on `main`. To use the extension from a source checkout:

1. Start Sheet (so the local server is listening at `127.0.0.1:4100`) and locate `extensions/browser-capture` in your repository checkout.
2. In Chrome, open `chrome://extensions`, enable **Developer mode**, click **Load unpacked**, and select the `extensions/browser-capture` folder. Pin **Capture to Sheet** for quick access.
3. Open a webpage, scroll to the view you want, and let it finish loading. Click **Capture to Sheet → Capture visible page**. Keep the popup open until the new design appears in Sheet Home.

After updating files in `extensions/browser-capture`, reload the extension on `chrome://extensions`.

### Privacy and permissions

The popup uses `activeTab` and `scripting` on demand. It sends measured layers and, when needed, one viewport PNG to Sheet at `127.0.0.1:4100/api/capture`. Sheet keeps only the cropped images used by imported layers.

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

- The tool launches a temporary signed-out Chromium profile. Set `SHEET_CHROME` to your Chromium/Chrome executable path if auto-detection fails.
- Pass `pageId` for a named page or `draftId` for an active draft.
- Increase `waitMs` up to `8000` for dynamic pages.
- Set `fullPage: true` to capture already-loaded content below the fold.
- The tool returns the new frame ID, revision, and layer counts. Inspect the result visually with `getWebScreenshot`.

## Fidelity and limits

Both capture paths measure rendered rectangles and wrapped text ranges in an isolated world. Sheet freezes geometry in CSS pixels and inserts a frame, nested boxes, text runs, and image assets in one transaction.

- **Converted to cropped images:** Media elements, SVGs, iframes, and some generated content become cropped raster images (crops can include overlapping content).
- **Not imported:** Page scripts, form values, and external image references are not imported as model data.
- **Differences to expect:** Fonts must be installed or bundled in Sheet. Complex transforms, filters, background images behind text, generated content, stacking contexts, and clipping can differ from Chrome. Personalization, consent banners, and lazy loading also affect what Chrome renders.
- **Hard limits:** 6,000 layers, 16 megapixels of page area, 32 megapixels of screenshot pixels, and 32 MiB per capture message.
