# Figma Import Acceptance Checks

Sheet's default workspace test suite (`cargo test --workspace` from `apps/native`) covers binary clipboard and `.fig` file envelopes, editable layout and text, linked components, variable modes, the Figma link request flow (with a simulated REST API response), and rollback on failed asset saves using local test data.

The optional `#[ignore]` reference checks below validate Sheet's importer against external Figma fixtures published in [Grida's test corpus](https://github.com/gridaco/grida/tree/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig). These fixtures stay outside the repository. Run all commands from `apps/native`.

## 1. Large file and Auto Layout geometry check

Uses [Figma's Auto Layout Playground](https://www.figma.com/community/file/784448220678228461) (`.fig` archive plus matching Figma REST JSON from [Grida community fixtures](https://github.com/gridaco/grida/tree/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/community)). It times decoding, planning, writing to an on-disk Sheet database, and opening the imported page, and compares editable horizontal auto layouts with positive and negative spacing against the REST bounding boxes.

```sh
figma_reference_dir=$(mktemp -d)
figma_reference_rev=10a4962da038357e6639a278ad182a7129dcfa4c
figma_reference_name=784448220678228461-figma-auto-layout-playground

curl -fsSL "https://media.githubusercontent.com/media/gridaco/grida/$figma_reference_rev/fixtures/test-fig/community/$figma_reference_name.fig" \
  -o "$figma_reference_dir/playground.fig"
curl -fsSL "https://raw.githubusercontent.com/gridaco/grida/$figma_reference_rev/fixtures/test-figma/community/$figma_reference_name.zip" \
  -o "$figma_reference_dir/reference.zip"
unzip -p "$figma_reference_dir/reference.zip" "$figma_reference_name/document.json" \
  > "$figma_reference_dir/document.json"

SHEET_TEST_FIGMA_LARGE_FILE="$figma_reference_dir/playground.fig" \
SHEET_TEST_FIGMA_REST_FILE="$figma_reference_dir/document.json" \
  cargo test --workspace --locked figma_reference -- --ignored --nocapture --test-threads=1
```

### Acceptance criteria and recorded baseline

- The binary archive is 22,917,482 bytes with 222 image entries; the matching REST response lists 1,947 frames and 1,663 auto-layout layers.
- The benchmark requires at least 50 editable flex layers, image fills backed by saved asset rows, and completion in under 10 seconds. The geometry check allows up to 1 CSS pixel of error in tested frame widths and child `x`, `y`, and `width` measurements.
- **Recorded macOS arm64 result:** Imported 8,681 Figma layers in 3.25 s (331 ms decoding) into 17,571 nodes, 1,729 flex elements, 225 layers with image fills, and 221 decoded assets totaling 21,862,800 bytes in SQLite. The negative-spacing card deck measured 496 × 240 px and the positive-spacing card set measured 704 × 208 px (largest child `x`/`y`/`width` error rounded to 0.00 px), retaining 70 component definitions and 303 linked instances.

## 2. Clipboard compatibility check

Tests pasting a frame and a component instance copied from Figma's clipboard HTML envelope:

```sh
figma_fixture_dir=$(mktemp -d)
curl -fsSL https://raw.githubusercontent.com/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/clipboard/frame-with-r-g-b-rect.clipboard.html \
  -o "$figma_fixture_dir/frame.html"
curl -fsSL https://raw.githubusercontent.com/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/clipboard/component-component-instance-blue.clipboard.html \
  -o "$figma_fixture_dir/component.html"

SHEET_TEST_FIGMA_CLIPBOARD="$figma_fixture_dir/frame.html" \
SHEET_TEST_FIGMA_COMPONENT="$figma_fixture_dir/component.html" \
  cargo test -p sheet-figma figma_clipboard -- --ignored
```

## 3. Rendered PNG vs. Figma thumbnail check

Compares Sheet's GPU PNG export of a Figma-authored `.fig` file against its embedded 400 × 125 `thumbnail.png` (requires a GPU). The test composites the reference on white to match Sheet's export, counts pixels where any channel differs by more than 8 levels, and allows up to 1% pixel difference (recorded result: 250 of 50,000 pixels, or 0.5%).

```sh
figma_fixture_dir=$(mktemp -d)
curl -fsSL https://media.githubusercontent.com/media/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/L0/frame.fig \
  -o "$figma_fixture_dir/frame.fig"
unzip -p "$figma_fixture_dir/frame.fig" thumbnail.png > "$figma_fixture_dir/thumbnail.png"

SHEET_TEST_FIGMA_FILE="$figma_fixture_dir/frame.fig" \
SHEET_TEST_FIGMA_THUMBNAIL="$figma_fixture_dir/thumbnail.png" \
  cargo test -p sheet figma_frame_matches_its_saved_thumbnail -- --ignored --nocapture
```
