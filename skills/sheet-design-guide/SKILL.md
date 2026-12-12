---
name: sheet-design-guide
description: Builds, edits, reviews, prototypes, imports, and exports editable web-native designs through Sheet and its MCP server. Use when a user mentions a Sheet design, selected layer, canvas review or draft, Figma import, Play or browser preview, shaders, React or Tailwind handoff, or Sheet MCP tool and transaction schemas.
---

# Sheet Design Guide

Sheet stores editable HTML and SVG nodes, authored CSS, components, and
instances. Use MCP to read and edit that document. Use the native app for
actions such as importing a Figma file, starting Play, and setting layer export
presets.

## Choose the tools and references

Inspect the callable Sheet tools before working. Confirm the specific readers,
writers, and verification tools your task needs. For canvas authoring, confirm
`applyWebTransaction` and the relevant convenience writers before creating a
design. If a required capability is absent, report the missing tool. When the
client displays payload items as `unknown`, consult the reference for that type.

| Task | Read |
|---|---|
| Find a tool, its exact argument names, or its advertised schema | [MCP tool catalog](references/mcp-tools.md) |
| Select the target, manage branches and versions, review comments, verify | [Tool workflows](references/tool-workflows.md) |
| Write typed transactions, patch rules, or edit components | [Web schema](references/web-schema.md) |
| Author layouts, responsive CSS, themes, motion, icons, or shaders | [Web authoring](references/web-authoring.md) and [design craft](references/design-craft.md) |
| Wire navigation, state, triggers, or Play | [Prototypes](references/prototypes.md) |
| Use scoped assets or export formats | [Assets and exports](references/assets-and-exports.md) |
| Import Figma, manage pages, or guide someone through the desktop | [Native workflows](references/native-workflows.md) |
| Start from a known payload | [Worked examples](references/worked-examples.md) |

## Edit and verify

1. For “this”, “here”, or “the selected”, call `getSelection` first. Otherwise
   identify the design with `listDesigns`. Carry the `designId` and, if editing a
   draft, its `draftId` on every tool that accepts it. Read the relevant nodes with
   `getTreeSummary`, `getComputedStyles`, or a scoped `getWebDocument`.
2. For new screens, inspect `listVariables` and establish missing theme tokens
   with `setVariables`. Use `var(--name)` for values covered by tokens. Check
   `listComponents` before rebuilding a reusable component.
3. Place one top-level frame per screen with `createFrame`, then author sections
   inside it with `writeHtml`. Use the `iPhone 18 Pro` preset for
   mobile work unless the brief specifies another device. It returns a
   402 × 874 logical-pixel frame and safe-area insets. Omit coordinates for
   automatic placement. Use separate pages when the user wants distinct pages.
4. Edit existing layers surgically with `setText`, `node.patch`, or
   `rule.patch`. Edit the template for shared component changes. Use props or
   `instance.setOverride` for a single instance. Check rules for effects on
   other elements before editing them.
5. Pass the current revision to `applyWebTransaction` and use a fresh
   transaction ID for each logical edit. Reuse that ID only for an identical
   retry. On a stale revision, re-read and replan against the current document.
   Re-read after convenience writes if you lack the new revision.
6. Capture the affected frame with `getWebScreenshot { rootId: frameId }`.
   Test responsive widths where relevant. Use native or browser Play for
   interactive states and verify any export the user will receive. When you
   cannot inspect pixels, report structural or render-only verification.
7. On a draft, compare before proposal or authorized application. For claimed
   feedback, submit `proposeFix` with every thread in the batch. After the task,
   call `finishWork { designId }` once, and report the target, revision,
   verification, and any limitations.

## Preserve other work

- Read collaboration notes on tool results. Stay off the nodes another agent
  is touching, including through shared styles and component templates. If the
  work overlaps, ask the user how to divide it. Re-read before editing nearby.
- Prefer a branch when the user wants a proposal, an alternative, or review
  before Main changes. Proposed branches are read-only. A version records a
  checkpoint on the current target, while applying a branch changes Main.
- For comments, use `getCommentContext` to read the discussion and inspect the
  canvas crop and attached reference pictures. For any missing picture, pass
  its `attachmentId` from `messages[].attachments` with the thread ID.
  Claim the full batch and work on one draft. Direct resolution requires reviewer
  permission, a live claim, and Main transaction IDs.
- `deleteDesign` archives. `deleteDesign` and `closeBranch` require explicit
  authorization and `confirmed: true`. Re-read before destructive layer or page
  edits.
