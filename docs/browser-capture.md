# Browser Capture (Sheet Web Capture)

Use the **Sheet Web Capture** Chrome extension or the MCP `insert` tool with `op:"captureWebsite"` to turn rendered web pages into editable frames, boxes, text runs, and cropped image assets.

## Capture a browser tab (Chrome extension)

1. In Sheet, click **Install** on Home or in **Settings → About**. This opens [Sheet Web Capture in the Chrome Web Store](https://chromewebstore.google.com/detail/sheet-web-capture/icmnokbonindkmpchfhdepkjoeahejjh). In Chrome, choose **Add to Chrome** and confirm.
2. Keep Sheet running. Open a webpage in Chrome and click **Sheet Web Capture**, or press `⌘⇧P` (`Ctrl+Shift+P` on Windows and Linux). Change the shortcut at `chrome://extensions/shortcuts`.
3. Point at part of the page and click it. `↑` selects what is around it, `↓` goes back in, and `Enter` saves the outlined part. It is added to the design open in Sheet, or becomes a new design if none is open.
   - **Full page** (`⌘Enter` or `Ctrl+Enter`) saves everything from top to bottom as a new design, wherever you are scrolled. The extension scrolls through the page once to load lazy content and, if the page has images, again to photograph them. It then returns to where you were.
   - **Viewport** saves only what is on screen as a new design.

   Stay on the tab until the panel says it is saved. `Esc` closes the panel, and stops a save that is still running. If the capture had already reached Sheet, the panel says how that save ended the next time you open it on that page.

**Not now** hides the reminder for three days, even if you restart Sheet. Once you open the store from Sheet, the reminder stops. The link in **Settings → About** stays available if you need it again.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./images/web-capture-about-dark.png" />
  <img src="./images/web-capture-about-light.png" alt="Settings on the About tab with Install beside Sheet Web Capture for Chrome" />
</picture>

To build and load the extension from source, see the [extension README](../extensions/browser-capture/README.md).

### Privacy and permissions

The extension uses `activeTab` and `scripting` only on a tab where you open it. It checks `/ready` on `127.0.0.1:4100` (release), then `127.0.0.1:4101` (development) if needed. Saving sends measured layers and, only when needed, one PNG of the captured area to `/api/capture` on the connected local server. Sheet keeps only the cropped images used by imported layers.

The extension briefly hides editable text that overlaps image crops while taking screenshots. This keeps a second copy of the words out of the background without erasing icons drawn with CSS. During a full-page capture it also stops sticky elements from sticking and hides fixed elements after the first screen, so they are not repeated in image crops, and keeps the page’s scroll listeners from resizing it between screenshots. It restores the page afterwards, with a fallback timer if the extension stops midway.

Visible personal information on the tab can appear in captured text and pixels (including overlays on images) — check the tab before capturing it. The extension's worker runs only while you use it. It has no permission to browse your history.

## Capture a URL with an AI agent (`captureWebsite`)

Ask a connected MCP agent to call `insert` with these arguments — no browser extension required:

```json
{
  "op": "captureWebsite",
  "designId": "<design id>",
  "url": "https://www.google.com/",
  "width": 1440,
  "height": 900,
  "fullPage": false,
  "waitMs": 800
}
```

- The tool launches a temporary signed-out Chromium profile. Set `SHEET_CHROME` to your Chromium/Chrome executable path if auto-detection fails. On Linux, Chromium Snap uses a temporary profile under `~/snap/chromium/common` because Snap has a private `/tmp`. If AppArmor still blocks startup, [use a non-Snap browser](./troubleshooting.md#imports-and-browser-capture).
- Pass `pageId` for a named page.
- Pass `replaceId` to capture into an existing top-level frame. The frame keeps its ID, name and position, so Compare shows it as modified. Its layers get new IDs, and `detachedComments` counts the open comments that pointed at the old ones. If the design changes during the capture, nothing is replaced. Pass `expectedRevision` to also refuse any change since your last read.
- The temporary browser requests reduced motion to avoid capturing entrance animations midway. For sites still loading or animating, increase `waitMs` up to `8000`.
- Set `fullPage: true` to capture already-loaded content below the fold.
- The tool returns the new frame ID, revision, and layer counts. Inspect the result visually with `getWebScreenshot`.

## Fidelity and limits

Both capture paths measure rendered rectangles and wrapped text ranges in an isolated world. Sheet freezes geometry in CSS pixels and inserts a frame, nested boxes, text runs, and image assets in one transaction.

- **Editable:** Visible text becomes separate text runs, including wrapped lines and text in open shadow roots. Boxes, borders, solid fills, gradients, gradient text, shadows, masks and turned elements remain styled layers. Layers are ordered the way Chrome paints them. Layout is fixed, not responsive.
- **Converted to cropped images:** Media elements, canvas, SVGs, iframes, background images, list markers, checkboxes and generated text become cropped raster images (crops can include overlapping content). So do text set twice to blend with a picture and elements tilted in 3D. Text under a see-through picture shows in that picture, with its text layer below. A canvas-only site has no underlying DOM text to extract. Chrome blocks injection on internal pages and the Chrome Web Store.
- **Not imported:** Page scripts, form values, and external image references are not imported as model data.
- **Differences to expect:** Fonts must be installed or bundled in Sheet, which picks the first family in the page's list it can draw. Sheet spaces the letters of a substitute, then shrinks its size if needed, so each line keeps its measured width and baseline. Blend modes, filters over pictures and complex clip shapes can differ from Chrome. Personalization, consent banners, and lazy loading also affect what Chrome renders.
- **Full page in the extension:** Fixed headers and banners are saved once, where they sit on the first screen. Endless feeds stop after about ten extra screens. Pages that scroll inside an inner panel instead of the window save only what that panel shows. Very long or image-heavy pages save images below Retina resolution to stay within the limits.
- **Fixed backgrounds in `captureWebsite`:** A `background-attachment: fixed` image below the first screen is drawn as it looks with its element in the middle of the screen. Ones using several layers, or a size other than `cover` or `contain`, are sized to the element instead.
- **Hard limits:** 6,000 layers, 32 megapixels of screenshot pixels, and 32 MiB per capture message. Page area is limited to 64 megapixels and 32,000px tall in the extension, or 16 megapixels and 16,000px tall in `captureWebsite`.
