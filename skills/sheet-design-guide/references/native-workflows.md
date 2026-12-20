# Native editor workflows

Use this reference when a user asks about importing a Figma design, managing
pages, or operating a Sheet feature outside the available MCP tools.

## Figma import

The shipped importer is a desktop feature. It accepts a saved Figma Design
`.fig` file, Figma's clipboard format, or an HTTPS Figma Design link. The
Sheet MCP catalog has no Figma import or token tool.

- **Saved file.** Choose **Import Figma File…** in Home or the editor's File
  menu, or drop the file on the editor. Import several files if they belong
  in one design. The importer continues after individual failures and the
  batch report identifies skipped files. From Home, a successful import
  opens a design named for the source file. In an editor, imported pages
  go into the design and branch that were open when the picker launched.
- **Clipboard.** Copy layers in the Figma Design editor and paste in Sheet
  with a design open. Use this for a selection on the current page. Keep
  the rich clipboard intact so Sheet receives Figma's payload.
- **Design link.** Choose **Import Figma Link…** and paste the link in the
  native dialog. A `node-id` link selects a subtree. Have the designer enter
  a Figma personal access token with `file_content:read` directly in Sheet's
  secure field when prompted, never in chat. Image fills and variable
  collections depend on what the API returns and the token can access.

After import, read the report in Export and inspect the imported pages. Check
the layer tree, auto layout, components that could remain linked, text,
variable modes, and saved image URLs. Where Figma data or unsupported effects
cannot be represented, Sheet can keep editable layers and report omissions.
Always capture a representative frame before promising fidelity. The design
still uses Sheet's HTML/SVG and CSS model, so continue with ordinary
`getWebDocument` and Sheet edit tools.

## Pages, frames, and the canvas

- **Page 1** has no page node. Its content is the set of non-page roots. Its
  name and stage color live in metadata. Use `page.setName {name}` and
  `page.setStage {pageId: null, color}` inside a transaction.
- Pages added through the native **Add page** control are open. The MCP
  `createPage` tool makes a bounded, painted page by default. Pass
  `open: true` for an infinite canvas. A bounded page must have enough
  room for the entire frame. Pass its `pageId` to
  `createFrame`, or use it as `parentId` for content directly on the page.
  Place separate frames on one page for adjacent screens. Give each
  requested separate page its own wrapper and size.
- Use the page menu to delete Page 1 in Sheet. Its current content is removed
  and the next page is promoted, keeping the layout container of a bounded
  page. Undo and redo are available. The last page is protected. MCP has no
  Page 1 deletion operation. An existing named page node can be deleted with
  an authorized `node.delete`, which removes its subtree.
- Use **Frame Selection** to wrap and clip a selected layer. Rulers and the
  pixel grid are view aids. They do not add authored layers. A camera is
  remembered per page, independent of where Play positions the screen.
- Components are under **Layers**. **Assets** holds the design's uploaded
  media and shared entries. Select a layer to show its inspector. For variables
  and page settings, use their native controls or the corresponding MCP
  tools when you need an exact document edit.

## Local settings

**Settings → General** controls appearance, accent color, interface size,
vibrancy and shared assets. **Shared assets** shows the full library in
each design's Assets tab without changing ownership. Use `listAssets` with
an explicit `designId` for a scoped view over MCP. **Settings → Agents**
shows the local MCP address, connection controls and **Install skill**.
Installing the guide and connecting the server are separate steps.

## History and review

The titlebar **Commit** records a named version on Main or the currently
open branch, equivalent to `commitVersion`. Active edits already save as
transactions. Use **History** to inspect saved checkpoints.

Press **C** or use a layer's **Comment** action to start a thread. A click
pins a layer or point, a drag creates a region, and Shift-drag can anchor a
text range. Select Arrow, Box, Highlight, or Freehand under **Markup** for
a drawing that travels with the comment. Use **Select for batch**, then
**Send … to agent**, for threads that belong to one review. An `@agent`
mention can assign an individual thread. In a proposed thread, **Compare**
opens the crops and the reply field remains available. **Apply fix** merges
the branch and resolves its linked threads. **Discard** closes the proposal.
Use **Return to Main** to leave a draft after reviewing a conflict.

In Home’s grid or list, choose **Delete forever…** from the design menu.
Check the name before confirming. Deletion permanently removes the design,
its versions, drafts and comments. There is no Undo.
