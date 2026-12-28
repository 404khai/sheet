# Prototypes and Play

Use Sheet's interaction records for navigation and state changes. Authored CSS
handles visual states and animation. Route operation names through the
[tool mapping](mcp-tools.md#tool-mapping).

## Wire a flow

1. Create one frame per screen. Give each a stable name and keep the returned
   `frameId`. A navigation destination must be a top-level frame on Page 1
   or a direct child of a named page. A page wrapper or a layer nested inside
   a frame is not a navigation destination.
2. Add real controls inside the frames. Use buttons for actions, links for
   navigation, and labeled form inputs. Keep the controls inside the device's
   safe area.
3. Read the source element with `getWebDocument` scoped by `rootId`. Existing
   bindings are encoded as JSON in `attributes["data-sheet-interactions"]`.
   Inspect them, but edit through interaction tools. Use `setInteractions`
   to replace the complete list on one element. Send `[]` to clear it. Use
   `interaction.add`, `interaction.update`, or `interaction.remove` in a
   transaction when another binding on the element must survive.
4. Include the revision you read when relying on
   compare-and-swap. A convenience call can return `applied: false` with no
   error when the requested list already matches.

Call `edit` with these arguments to open the details frame on click:

```json
{
  "op": "setInteractions",
  "designId": "design_demo",
  "nodeId": "button_start",
  "expectedRevision": 12,
  "interactions": [
    {
      "id": "open-details",
      "trigger": { "kind": "click" },
      "action": {
        "kind": "navigate",
        "frame": "frame_details",
        "transition": "slide"
      }
    }
  ]
}
```

Use the live button's **element** ID, not its text child. Read back the
binding and verify the destination frame exists in the same design. For a
round trip, put a `click` → `{"kind":"back"}` binding on the return control.
If someone can start directly on the detail screen, provide a destination
that doesn't depend on prior history.

## Interaction schema

Each binding is `{ id, trigger: { kind, ... }, action: { kind, ... } }`.
The trigger and action reject unknown fields. A source element can hold up to
64 bindings and 320,000 bytes of encoded JSON. IDs are unique on that element,
nonempty, and at most 160 bytes without whitespace or control characters.

| Trigger `kind` | Extra fields |
|---|---|
| `click`, `hoverIn`, `hoverOut`, `press`, `release` | None |
| `focus`, `blur`, `scrollInto` | None |
| `keyDown` | `key`, a nonempty key name up to 64 bytes, such as `Enter`, `Tab`, or `ArrowDown` |
| `afterDelay` | `ms`, integer from 0 to 3,600,000 |

| Action `kind` | Extra fields and constraints |
|---|---|
| `navigate` | `frame`, optional `transition` of `instant` (default), `dissolve`, `slide`, or `push` |
| `back` | None. Uses the current session's navigation history |
| `setAttribute` | `target`, `name`, `value`. Use a string up to 4,096 bytes or `null` to remove the attribute. Supports `data-*`, `aria-*`, `open`, `hidden`, `checked`, `disabled`, and `value`. `data-sheet-*` and event handlers are reserved |
| `setVariant` | `instance` is the live instance **root node ID**, `prop` is a declared variant, and `value` is an existing option |
| `toggleClass` | `target`, `class` (one class name) |
| `setVariableMode` | `mode`, a single mode name. Define its variables with `setVariables` |
| `playAnimation` | `target`, `name`. Author matching `@keyframes` so the animation can play |
| `openUrl` | `url` with `https://`, `http://`, or `mailto:`. Use a user gesture for reliable browser activation |
| `scrollTo` | `target`. Put overflow content in a scrollable container |

Node targets must exist in the same target document. Class, mode, and
animation names are single tokens. To style an expanded disclosure, set a
state attribute and author a matching selector. Put state styles and reduced
motion rules in the stylesheet. Interaction records are persisted with the
source element, while the changes they make in Play are temporary.

## Try the result

- In Sheet, use **Live** to try any playable frame directly on the canvas.
  Click a control or the frame label. Use the expand arrows above the active
  frame to focus it. In **Design**, select an interactive layer or frame to
  reveal the same arrows. Try pointer input, Tab traversal,
  focus, disabled states, timed actions, back navigation, and scroll triggers.
  Check the supplied frame size and relevant preview sizes. Phone uses the
  selected preset’s proportions at the frame width and scrolls vertically.
  Check that the first controls clear the status bar and the last action is
  reachable. For a phone-sized frame without a preset, Play uses iPhone
  proportions. Tablet is 820 × 1180 and Desktop is 1440 × 900.
  Press Escape to return from a maximized frame. Switch to Design to end
  the session and resume editing.
- In a maximized frame, open **Browser previews** for **Open in browser** or
  **Compare**. Compare puts a native capture next to the browser rendering.
  Browser Play uses a signed loopback URL and refreshes as the design is saved.
  Don't publish that URL. Share the design ID or `openUrl` when returned.
- Use `getPlayState { designId }` to observe native Play in the focused Sheet
  editor. It returns `{ playing, state }`; when playing, the state identifies
  the design, current frame, hovered node, and focused node. It cannot
  start Play, drive input, or inspect a browser tab.
- `getWebScreenshot` captures the authored default state. It does not prove a
  click, navigation, delayed trigger, focus order, browser renderer, or CSS
  animation. If you only used MCP, report which paths you inspected structurally.
- Check generated HTML or React in the actual delivery format. The browser and
  native renderer can differ. Recheck component interactions in the exported
  code, especially nested interactive instances.
