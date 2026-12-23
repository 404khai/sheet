# Sheet Web Capture

Pick any part of a webpage, or take the viewport or the full page, and save it to Sheet as editable layers.

From `extensions/browser-capture` on macOS, Windows or Linux, with Node 22.18+:

```sh
npm ci
npm run build
```

In Chrome, open `chrome://extensions`, turn on **Developer mode**, choose **Load unpacked** and select **`dist`**. Open Sheet and a webpage, click **Sheet Web Capture**, then click the part to save. Rebuild and reload the extension after edits.

Load only `dist`. If Chrome reports **Cannot load extension with file or directory name `_metadata`**, see [Troubleshooting](../../docs/troubleshooting.md#chrome-cannot-load-the-extension-because-of-_metadata).

## Development

- `npm test` builds, launches a temporary Chrome profile, loads `dist`, and tests measurement, the picker and a loopback receiver. Close Sheet first so the test can bind `127.0.0.1:4100`.
- `npm run bench` reports median and p95 measurement and transfer times for four local fixtures. It does not include PNG capture, saving or rendering in Sheet.
- Tests use the installed Chrome. Set `SHEET_CHROME` to override its executable.

Keep `key` in `manifest.json` unchanged. It fixes the source build's extension ID, and Sheet accepts captures only from that ID and the Chrome Web Store ID.

Edit `capture.ts` (reads the page), `picker.ts` (the panel on the page) and `background.ts` (screenshots and saving), not the generated scripts. `capture.ts` and `picker.ts` may be injected into the same page more than once, so keep their top level to function declarations. Sheet runs the same `measurePage` in its temporary profile. Commit the `generated/` outputs after building so Cargo still builds the server and debug app without Node. Only `dist/` is the complete extension.

See [Browser Capture](../../docs/browser-capture.md) for permissions, the `captureWebsite` MCP tool, and fidelity limits.
