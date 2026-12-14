# Capture to Sheet

## Capture a tab

The Chrome Web Store listing is pending. To try the extension from source:

1. Open Sheet and locate `extensions/browser-capture` in your checkout.
2. In Chrome, open `chrome://extensions`, enable **Developer mode**, choose
   **Load unpacked**, and select that folder. Pin **Capture to Sheet** for quick access.
3. Open a website, scroll to the view you want and let it finish loading.
   Click **Capture to Sheet → Capture visible page**. Keep the popup open
   until the new design appears in Sheet Home.

After updating the extension files, reload the extension in Chrome.

The popup uses activeTab and scripting on demand. It sends measured layers
and, when needed, one viewport PNG to Sheet at `127.0.0.1:4100`. Sheet keeps
only the image crops. Visible personal information can appear in text and
pixels, including overlays on images. Check the tab before capturing it.
The extension has no background worker or permission to browse your history.

## Capture a URL with an agent

Ask your agent to call `captureWebsite` with a design ID and URL. For example,

```json
{"designId":"<design id>","url":"https://www.google.com/","width":1440,"height":900,"fullPage":false,"waitMs":800}
```

The tool launches a temporary signed-out Chromium profile. It works without
the extension. Set `SHEET_CHROME` to the browser executable if needed.
Use `pageId` for a named page or `draftId` for an active draft. Increase
`waitMs` up to 8000 for dynamic pages. Use `fullPage: true` to include
already-loaded content below the fold. The tool returns the new frame ID,
revision and layer counts. Check the frame with `getWebScreenshot`.

## Fidelity

Both paths measure rendered rectangles and wrapped text ranges in an isolated
world. Sheet freezes the geometry in CSS pixels and inserts a frame, nested
boxes, text runs and image assets in one transaction. Media, SVGs, iframes and
some generated content become cropped images. Crops can include overlapping
content. No page scripts, form values or external image references are imported
as model data.

Fonts must be available in Sheet. Complex transforms, filters, background
images behind text, generated content, stacking and clipping can differ.
Personalization, consent screens and lazy loading affect what Chrome renders.
Limits are 6,000 layers, 16 megapixels of page area, 32 megapixels of screenshot
pixels and 32 MiB per capture message.
