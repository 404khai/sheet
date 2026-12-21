# Art direction and visual review

Start with the brief, not a house style. A beautiful departures board gets
someone to the right platform at a glance. A beautiful record sleeve makes
them want to hear the record. Do not give them the same composition.

## Decide what to preserve

- **Existing product:** capture the target and a good neighboring frame.
  Sample a heading, body, control, repeated row and container with
  `getComputedStyles`. Note the real gutters, line heights, density, icon
  size, surfaces and interaction vocabulary. Check `listVariables` and
  `listComponents`. Extend that system, including its deliberate quirks.
- **Match a reference:** match its viewport and crop. Locate the main vertical
  edges, first baseline, dominant shape, image focal point and section breaks
  as fractions of the frame. Match these masses first, then type metrics and
  line endings, then color and texture. Compare at the same size after each
  pass. Rebuild real text and controls; never hide a screenshot under them.
  For an exact site capture use `captureWebsite`; for a `.fig` file use the
  [native importer](native-workflows.md#figma-import).
- **Original work:** form a one-sentence direction: **who, what to notice,
  what to do, what makes this particular**. Example: “A commuter glancing
  down in sunlight needs the next sailing and slip, so put the countdown on
  a dark harbor-colored field and align later times like a pier timetable.”
  Keep this reasoning out of the UI. Don't add a rationale panel to the canvas.
- **Alternatives:** vary the organizing idea, not just the accent. For a
  ceramics shop, one option could open on the glaze in extreme close-up;
  another could show the collection to scale on a common baseline. Keep
  content and viewport comparable. Only build multiple options when requested.

## Compose with the actual material

Sketch the reading order in three beats: **first glance → supporting evidence
→ action or takeaway**. Decide what to leave out. These are starting points,
not templates:

| Brief | Let this do the work | A detail worth designing |
|---|---|---|
| Product or landing page | Show the product doing the promised thing alongside a concrete headline. Put the next action near the evidence. | A legible example of the actual output, cropped so the important part survives on mobile. |
| Dashboard or operator tool | Start with the decision: what changed, over what period, and which rows need attention. Keep filters next to the data they affect. | Align units and decimals. Put an exception label next to the affected value; don't scatter totals into unrelated tiles. |
| Commerce or catalog | Use consistent subject scale, lighting and image ratios. Make name, price and variant easy to compare. | One larger editorial crop can break the rhythm; keep the buying path and unavailable states clear. |
| Editorial, cultural, event or poster | Give one image, graphic or phrase enough area to carry the identity. Compose the quieter date, venue or byline against its edge. | Echo a shape from the subject in the typography or grid. Don't add product navigation to a poster. |
| Mobile task or form | Keep the current task, value and next step together. Put the frequent action within reach and recovery near the error. | Show what happens to the longest field, validation message and bottom action when space shrinks. |

Use supplied copy, brand assets, language and units. If the brief needs sample
data, make it plausible and internally consistent: totals add up, graphs agree
with labels, a selected date matches its detail screen. Say when data is
illustrative. Don't invent customer logos, testimonials, awards or performance
claims. Replace “Unlock possibilities” with what someone gets; replace
“Continue” with “Review order” when that is the actual next step.

**Try subtraction first.** If every section is boxed, remove the boxes and
regroup with alignment, nested radii, 1 px low-alpha hairlines, and space.
Add a surface back only when it signals containment, elevation or selection.
Skip decorative pills/badges, eyebrow clutter, routine arrows, card trios,
preset purple/neon, heavy glow, and pure-white cards on cream grounds. Use
one-color icons and let one subject or typographic idea dominate in three
seconds. Give drawn artwork and covers multi-tone depth (light, mid, dark
tones and fine marks) rather than flat fills. A generous blank area can be
the composition's strongest edge.

## Give the frame a rhythm

Use these measurements only when the brief and existing system leave them open.

- **Space:** choose a few repeatable distances. For example, 4–8 px from
  label to value, 12–16 within a group, 24–32 between groups, 48–96 between
  editorial sections. A dense tool will use smaller intervals. The gap
  *between* groups should usually exceed the gap *inside* them. Align text
  optically, not just the outlines of SVGs or transparent images.
- **Width:** budget it before adding columns. At 1280 with two 64 px gutters
  and a 32 px gap, there are 1120 px left: a 448 px explanation and a 672 px
  demonstration. If the demonstration needs 600 px to make sense, stack or
  recompose before it becomes unreadable. Don't scale the whole frame down.
- **Height:** at 402 × 874 with 62/34 insets there are 778 usable pixels.
  A 56 px header, 56 px action and two 16 px gaps leave 634 px. Budget for
  wrapped lines. For a full page, size the frame to the actual ending; for
  a viewport, make the content intentionally scrollable and test in Play.
  Don't hide an unfinished bottom behind frame clipping.
- **Type:** start with one family and a few roles. For reading, try 16–18 px
  with 1.4–1.6 line height and roughly 45–75 characters per line. Dense UI
  can use 14–16 px; keep supporting text legible. A display title can be
  much larger and tighter; inspect ascenders, accents and descenders. Try
  smaller size or a different measure before aggressive negative tracking.
  Use a second face only for a different job, such as aligned numeric data.
- **Text shape:** read the rendered lines. Repair a stranded final word by
  adjusting measure or wording if allowed. Don't hard-break prose to fake
  responsiveness. Keep user-supplied copy intact. Verify the font that
  actually renders; a fallback can change every wrap.

## Use color and imagery with intent

1. Establish background, primary ink, quieter ink and the important action.
   Squint at the frame: can value contrast alone explain the hierarchy?
   Choose accent roles from brand, content or imagery. Keep intentional
   whitespace rather than painting every gap. Dark mode may need lighter
   surfaces and different accent values, not an inversion.
2. Check contrast on the **actual** background. For WCAG AA target at least
   4.5:1 for normal text, 3:1 for large text (24 CSS px regular or about
   19 px bold) and 3:1 for essential control boundaries and graphics.
   Include muted copy and focus indicators. Pair status colors with text or
   shape. Don't claim measured contrast from a visual impression.
3. Give imagery a job: show scale, evidence, place or character. Inspect
   `listAssets {designId}` and use the real asset URL. Match light, crop
   and perspective across a set. Keep eyes, product edges and key details
   away from overlay text and the narrow crop. If the defining asset is
   missing, request it or choose an intentional typographic, diagrammatic
   or editable SVG direction. Never ship a broken URL or a gray “image here”.
4. Use one icon family, stroke weight and optical size per context.
   A 20 px icon can live in a 44 px touch target. Name icon-only actions.
   Use a shader or shadow only if it contributes depth, meaning or atmosphere;
   ensure the still frame and fallback background stand on their own.

## Inspect the actual result

Use `getWebScreenshot` with the **frame** ID. Inspect the composition small,
then at reading size; crop a problem group by its element ID if needed. For
each material problem, identify the visible symptom, check the owning box or
rule, change one cause and recapture at the same size.

| What you see | What to test and change |
|---|---|
| Nothing wins, or the wrong thing wins | Look away and back. Quiet the competing surface, accent or heading before making the primary one larger. |
| A polished but interchangeable template | Hide the logo mentally. Replace a generic illustration or metrics row with a product-specific detail, a meaningful crop or a composition drawn from the subject. |
| Crowded in one corner, dead elsewhere | Compare actual group bounds to the intended alignment lines. Rebalance column widths or spacing instead of centering everything. |
| A button wraps, a row clips, or a footer disappears | Inspect parent and child boxes, padding, `gap`, flex shrink, line breaks and frame height. Give flexible text `min-width:0`, protect controls, or change the layout. Check the last item again. |
| Mobile feels like a miniature desktop | Preserve the most important content and action. Reorder or stack related groups, recrop artwork, simplify secondary navigation and respect insets. Keep touch targets around 44–48 px where practical. |
| Looks right once, breaks on edit | Test a long name, a larger amount, a different image ratio or an empty state where relevant. Use a draft for experiments, not throwaway content in Main. Check repeated instances after a shared edit. |

For **critique only**, lead with the most consequential observation. Name the
frame and layer, explain the effect on the person using it, then recommend a
specific change. “At 402 px the fare wraps under the icon and pushes Pay below
the visible area; put the fare on its own line above Pay” beats “improve spacing.”
Distinguish observed defects from optional art direction.

For **delivery**, confirm the brief still reads first, every intended screen
works at its actual size, no placeholders or accidental clipping remain, and
the layer tree is useful to the next designer. Check focus, motion and the
primary path in [Play](prototypes.md#try-the-result) when interactive. Without
image access, use the [geometry checks](tool-workflows.md#without-image-vision)
instead of claiming a visual review.
