# Penpot fixture

`penpot-library-card.penpot` was produced by Penpot's official
[`@penpot/library`](https://www.npmjs.com/package/@penpot/library) 1.3.0 builder, which
writes Penpot's open `.penpot` archive (manifest version 1) for import into Penpot.
It is a small, Penpot-authored sample used by `crates/sheet-penpot` tests; it contains
one file/page with a board, a rounded rectangle, a circle and a text layer.

Generated on 2026-12-25 with:

```js
import * as penpot from "@penpot/library";
import { writeFile } from "fs/promises";

const context = penpot.createBuildContext({ referer: "sheet-fixture" });
context.addFile({ name: "Sheet Sample" });
context.addPage({ name: "Page 1" });
context.addBoard({ name: "Card", x: 0, y: 0, width: 400, height: 300, fills: [{ fillColor: "#ffffff", fillOpacity: 1 }] });
context.addRect({ name: "Accent", x: 20, y: 20, width: 120, height: 60, fills: [{ fillColor: "#0d99ff", fillOpacity: 1 }], r1: 8, r2: 8, r3: 8, r4: 8 });
context.addCircle({ name: "Dot", x: 180, y: 30, width: 40, height: 40, fills: [{ fillColor: "#ff5500", fillOpacity: 1 }] });
context.addText({
  name: "Title", x: 20, y: 110, width: 300, height: 32,
  content: {
    type: "root",
    children: [{ type: "paragraph-set", children: [{ type: "paragraph", textAlign: "left", children: [{
      type: "text", text: "Hello Penpot", fontSize: "24", fontFamily: "sourcesanspro",
      fontWeight: "700", fontStyle: "normal", fills: [{ fillColor: "#111111", fillOpacity: 1 }],
    }] }] }],
  },
});
context.closeBoard();
context.closeFile();
await writeFile(
  "crates/sheet-penpot/tests/fixtures/penpot-library-card.penpot",
  await penpot.exportAsBytes(context, { version: 1 }),
);
```
