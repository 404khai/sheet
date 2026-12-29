# Two builds and a targeted edit

Borrow the **method**, not the art direction. These are independent fictional
briefs. Use real content for the task. Route operation names through the
[tool mapping](mcp-tools.md#tool-mapping). Each JSON block is one call's
arguments, not a batch. Substitute the IDs from your own results. For HTML blocks, send
the entire block as the `html` string in `writeHtml`; use your client's JSON
encoder rather than escaping the CSS by hand. Check `warnings` after each call.

## A print-led event page

**Brief:** Sell tickets for a sound installation. The work is about two signals
slipping out of sync. Split the composition in two and offset two halves of a
wave. Let the title and the print dominate; save the details for the bottom.
No photography, stock icons or external fonts needed.

1. Call `design` to create the design. Use `id` as `D`.

```json
{"op":"createDesign","name":"Phase Shift · Opening night"}
```

2. Call `edit` to set tokens. They are editable in Sheet’s Variables panel.

```json
{
  "op":"setVariables","designId":"D",
  "variables":{
    "paper":"#F5F2E9","ink":"#191916","signal":"#FF562D",
    "sans":"Arial, sans-serif","mono":"Menlo, monospace","bold":"700",
    "gutter":"48px","gap":"16px","radius":"4px"
  }
}
```

3. Call `design` to create the frame. Use `frameId` as `F`. This is an event page, not a phone.

```json
{"op":"createFrame","designId":"D","name":"Opening night","width":1120,"height":680}
```

4. `writeHtml` with `designId: D`, `parentId: F` and this `html`. Keep the
   single returned `rootIds[0]` as `S` for the second half. The frame already
   has dimensions; the composition fills them. The title has two intentional
   lines, not a line break that happens to work at this width.

```html
<style>
.ps{display:flex;width:100%;height:100%;background:var(--paper);color:var(--ink);font-family:var(--sans)}
.ps-info{width:50%;box-sizing:border-box;padding:var(--gutter);display:flex;flex-direction:column;justify-content:space-between}
.ps-line{display:flex;justify-content:space-between;align-items:center;font:14px var(--mono)}
.ps h1{font-size:148px;letter-spacing:-5px;line-height:.88;font-weight:var(--bold);margin:0}
.ps h1 span,.ps-foot span{display:block}
.ps-foot{border-top:2px solid var(--ink);padding-top:var(--gap);display:flex;align-items:center;justify-content:space-between;gap:var(--gap)}
.ps-foot p{margin:0;flex:1;font-size:17px;line-height:1.4}
.ps-buy{background:var(--ink);color:var(--paper);border:0;border-radius:var(--radius);padding:17px 22px;font:var(--bold) 16px var(--sans)}
.ps-buy:hover{background:var(--signal);color:var(--ink)}
.ps-buy:focus-visible{outline:3px solid var(--ink);outline-offset:4px}
</style>
<main class="ps" data-name="Opening night spread">
  <section class="ps-info" data-name="Event and booking">
    <header class="ps-line"><strong>FORM / 07</strong><span>SOUND + LIGHT</span></header>
    <h1>Phase <span>Shift</span></h1>
    <div class="ps-foot">
      <p>Fri 18 Jun · 20:00 <span>Hall B, Rotterdam</span></p>
      <button class="ps-buy">Get tickets · €18</button>
    </div>
  </section>
</main>
```

5. `writeHtml` with `designId: D`, **`parentId: S`**, not `F`. The drawing
   is a sibling of the information column. The paths are editable artwork;
   `currentColor` takes the ink token from CSS.

```html
<style>
.ps-print{width:50%;background:var(--signal);display:flex;align-items:center;justify-content:center}
.ps-print svg{display:block;width:480px;height:480px}
</style>
<div class="ps-print" data-name="Offset waves" aria-hidden="true">
  <svg viewBox="0 0 480 480" fill="none" stroke="currentColor" stroke-width="14">
    <path d="M8 234a176 176 0 0 1 352 0M36 234a148 148 0 0 1 296 0M64 234a120 120 0 0 1 240 0M92 234a92 92 0 0 1 184 0M120 234a64 64 0 0 1 128 0M148 234a36 36 0 0 1 72 0"/>
    <path d="M120 246a176 176 0 0 0 352 0M148 246a148 148 0 0 0 296 0M176 246a120 120 0 0 0 240 0M204 246a92 92 0 0 0 184 0M232 246a64 64 0 0 0 128 0M260 246a36 36 0 0 0 72 0"/>
  </svg>
</div>
```

6. `getWebScreenshot` → inspect the title's right edge, the join between the
   two wave halves and the booking row. This is a static composition; to make
   booking navigate, add a real destination and [wire the button](prototypes.md).

```json
{"designId":"D","rootId":"F"}
```

## Edit the event without rebuilding it

**Brief:** Change just the price to €22 and give the booking row more room.
For a current selection, start with `context` and `{"op":"getSelection"}`.
For the frame above, call `inspect` to identify the button by its text and
`.ps-buy` class:

```json
{"op":"getTreeSummary","designId":"D","rootId":"F","depth":6}
```

`setText` can take the button's Sheet ID `B` because its only child is text.
If the button also held an icon, use the **text node** ID instead.

```json
{"designId":"D","nodeId":"B","text":"Get tickets · €22"}
```

For a one-off change, patch only the booking row. For a change to **every**
`.ps-foot`, use `getWebDocument` with `rootId: F` to find its stylesheet ID
`CSS`, rule ID `RULE` and current revision. Check other uses first.
`applyWebTransaction` below illustrates the shared edit. Replace `5` with the
actual numeric revision, and use a fresh transaction ID.

```json
{
  "op":"applyWebTransaction","designId":"D","expectedRevision":5,"dryRun":true,
  "transaction":{
    "id":"opening-booking-gap-01","label":"Separate booking details from the rule",
    "operations":[
      {"type":"rule.patch","stylesheetId":"CSS","id":"RULE",
       "patch":{"declarations":{"padding-top":"24px"}}}
    ]
  }
}
```

After `valid: true` and a matching revision, remove `dryRun` and send once.
Check `applied`, then capture the same frame again. If only the price was
requested, skip the spacing change entirely.

## A mobile departure board

**Brief:** A rider at Pier 11 needs to know how long until the next ferry,
where to board, and what happens if they miss it. Use one prominent number,
a small ferry illustration and a quiet list of later boats. These are sample times, not a
live feed. Call `design` to create a new design. Use `id` as `D`:

```json
{"op":"createDesign","name":"East River · Departures"}
```

Call `edit` to set tokens:

```json
{
  "op":"setVariables","designId":"D",
  "variables":{
    "water":"#093C40","foam":"#F5FAF7","wake":"#ABF3CD","line":"#C6DAD3",
    "muted":"#476664","sans":"Arial, sans-serif","bold":"700",
    "edge":"24px","gap":"12px","radius":"12px"
  }
}
```

If `writeHtml` supports `preset`, pass `designId:D`, the latest `expectedRevision`,
`preset:"iPhone 18 Pro"`, `name:"Pier 11 · Northbound"` and the HTML below.
Keep the returned `frameId` as `F`.

On older servers, first call `design` with
`{"op":"createFrame","designId":"D","preset":"iPhone 18 Pro","name":"Pier 11 · Northbound"}`.
Keep its `frameId` as `F`. Then call `writeHtml` with `designId:D`, `parentId:F`,
the frame call's `revision` as `expectedRevision` and the HTML below. Omit
`preset` and `name` from that write.

In both cases, keep `writeHtml`'s `namedIds.Sailings` as `L` and its `revision`
for the next step. Reserve 62 px inside the header and 34 px below the last
control for the device. Check the built-in status bar in the preview.

```html
<style>
.er{height:100%;display:flex;flex-direction:column;color:var(--water);background:var(--foam);font-family:var(--sans)}
.er-top{padding:78px var(--edge) 32px;background:var(--water);color:var(--foam)}
.er-pair{display:flex;justify-content:space-between;align-items:center;gap:var(--gap);font-size:16px}
.er h1{font-size:28px;line-height:1.15;letter-spacing:-.9px;margin:36px 0 0}
.er-time{display:flex;align-items:flex-end;gap:var(--gap);color:var(--wake);margin:6px 0 32px}
.er-time strong{font-size:112px;letter-spacing:-6px;line-height:1}
.er-time span{font-size:32px;line-height:1;padding-bottom:14px}
.er-time svg{width:128px;height:80px;margin-left:auto;margin-bottom:12px}
.er-bottom{padding:var(--edge) var(--edge) 42px;display:flex;flex-direction:column;flex:1}
.er h2{font-size:19px;letter-spacing:-.4px;margin:0 0 var(--gap)}
.er-later{display:flex;flex-direction:column}
.er-alert{margin-top:auto;width:100%;height:56px;border:0;background:var(--water);color:var(--foam);border-radius:var(--radius);font:var(--bold) 17px var(--sans)}
.er-alert:focus-visible{outline:3px solid var(--water);outline-offset:3px}
</style>
<main class="er" data-name="East River ferry">
  <section class="er-top" data-name="Next sailing">
    <div class="er-pair"><strong>East River</strong><span>Pier 11</span></div>
    <h1>To Greenpoint</h1>
    <div class="er-time">
      <strong>8</strong><span>min</span>
      <svg viewBox="0 0 128 80" aria-hidden="true" data-name="Ferry at dawn" fill="currentColor">
        <circle cx="98" cy="17" r="13"/>
        <path d="M22 45H116L99 59H35ZM37 40V28H78L90 40ZM48 23V16H63V23Z"/>
        <path d="M4 57H23M16 65H118M38 73H81" fill="none" stroke="currentColor" stroke-width="3"/>
      </svg>
    </div>
    <div class="er-pair"><span>Departs 9:20 AM</span><strong>Slip 3</strong></div>
  </section>
  <section class="er-bottom" data-name="Alternatives and alert">
    <h2>Later departures</h2>
    <div class="er-later" data-name="Sailings"></div>
    <button class="er-alert">Set boarding reminder</button>
  </section>
</main>
```

### Define once, place with HTML

Check `listComponents` before defining a new one. Here each sailing has two
editable text props. This `applyWebTransaction` assumes a fresh design with
no matching IDs. Substitute the revision returned by `writeHtml` (2 for the
combined write or 3 for the two-step fallback). Template IDs are chosen by
you; `parentId: null` belongs on the template root.

```json
{
  "op":"applyWebTransaction","designId":"D","expectedRevision":2,
  "transaction":{
    "id":"sailing-template-01","label":"Define a departure row",
    "operations":[
      {"type":"component.define",
       "component":{"id":"sailing","name":"Sailing","templateRootIds":["row"],"stylesheetId":null},
       "template":[
         {"id":"row","kind":"element","namespace":"html","tag":"div","parentId":null,"order":1,
          "attributes":{"class":"er-pair"},"styles":{"padding":"20px 0","border-bottom":"1px solid var(--line)"}},
         {"id":"when","kind":"element","namespace":"html","tag":"strong","parentId":"row","order":1,
          "attributes":{},"styles":{"font-size":"21px"}},
         {"id":"time","kind":"text","parentId":"when","order":1,"text":"9:40 AM"},
         {"id":"where","kind":"element","namespace":"html","tag":"span","parentId":"row","order":2,
          "attributes":{},"styles":{"color":"var(--muted)"}},
         {"id":"pier","kind":"text","parentId":"where","order":1,"text":"Slip 3"}
       ]},
      {"type":"component.setProps","id":"sailing","props":[
        {"name":"departure","kind":"text","target":"time"},
        {"name":"slip","kind":"text","target":"pier"}
      ]}
    ]
  }
}
```

Confirm `listComponents` returns `tag: "Sailing"`. `writeHtml` places **live
instances** in `L`. Read `warnings`: an unknown component can become a plain
element. Do not resend an append that already succeeded.

```json
{
  "designId":"D","parentId":"L",
  "html":"<Sailing departure='9:40 AM' slip='Slip 3'></Sailing><Sailing departure='10:00 AM' slip='Slip 2'></Sailing><Sailing departure='10:20 AM' slip='Slip 3'></Sailing>"
}
```

`getTreeSummary` should show three instances. For a single changed boarding
slip use `instance.setProps` with the **instance record ID**, not the row
element ID. For a shared change patch the template. `getWebScreenshot` with
`rootId: F` should show all rows and the button above the bottom inset.
Check that the next ferry reads first, not the alert. If asked for another
screen, repeat `createFrame` without coordinates and reuse the styles and
components, not a copy of their definitions.

For either example, finish all checks and requested exports, then call
`design` with `{"op":"finishWork","designId":"D"}` once. Report the real design ID, frame,
revision and any untested interaction.
