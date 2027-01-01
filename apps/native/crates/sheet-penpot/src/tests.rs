use std::io::{Cursor, Write};

use serde_json::{Value, json};
use sheet_model::{Document, NAME_ATTRIBUTE, Node, Transaction};

use super::*;

fn archive(manifest: Value, entries: &[(&str, Value)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("manifest.json", options).unwrap();
    zip.write_all(manifest.to_string().as_bytes()).unwrap();
    for (name, value) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(value.to_string().as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn manifest(version: u32) -> Value {
    json!({
        "type": "penpot/export-files",
        "version": version,
        "generatedBy": "penpot-library/1.3.0",
        "refer": "penpot",
        "files": [{ "id": "file", "name": "Test File", "features": [] }],
        "relations": []
    })
}

fn shape(id: &str, kind: &str, name: &str, x: f64, y: f64, width: f64, height: f64) -> Value {
    json!({
        "id": id,
        "name": name,
        "type": kind,
        "x": x,
        "y": y,
        "width": width,
        "height": height,
        "selrect": { "x": x, "y": y, "width": width, "height": height, "x1": x, "y1": y, "x2": x + width, "y2": y + height },
        "points": [],
        "transform": { "a": 1, "b": 0, "c": 0, "d": 1, "e": 0, "f": 0 },
        "transformInverse": { "a": 1, "b": 0, "c": 0, "d": 1, "e": 0, "f": 0 },
        "parentId": ROOT_ID,
        "frameId": ROOT_ID
    })
}

fn page_entry(id: &str, name: &str) -> (&'static str, Value) {
    let _ = id;
    (
        "files/file/pages/page.json",
        json!({ "id": "page", "name": name, "index": 0 }),
    )
}

fn apply(import: &PenpotImport) -> (Document, Vec<String>) {
    let doc = Document::empty("design", "Design", 1.0);
    let plan = import.plan(&doc, Placement::Pages).expect("plan");
    let warnings = plan.warnings.clone();
    let applied = doc
        .apply(&Transaction::new("Import Penpot", plan.operations))
        .expect("apply");
    (applied.document, warnings)
}

fn element<'a>(doc: &'a Document, name: &str) -> &'a sheet_model::ElementNode {
    doc.nodes
        .values()
        .filter_map(Node::as_element)
        .find(|node| node.attributes.get(NAME_ATTRIBUTE).map(String::as_str) == Some(name))
        .unwrap_or_else(|| panic!("layer {name} exists"))
}

#[test]
fn imports_penpot_library_sample_as_editable_layers() {
    let import = from_bytes(include_bytes!(
        "../tests/fixtures/penpot-library-card.penpot"
    ))
    .expect("Penpot fixture");
    assert_eq!(import.file_name(), Some("Sheet Sample"));
    assert_eq!(import.page_names(), vec!["Page 1"]);
    assert!(import.warnings().is_empty(), "{:?}", import.warnings());

    let doc = Document::empty("design", "Design", 1.0);
    let plan = import.plan(&doc, Placement::Pages).expect("plan");
    assert_eq!(plan.layer_count, 4, "Card, Accent, Dot and Title");
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    let applied = doc
        .apply(&Transaction::new("Import Penpot", plan.operations))
        .expect("apply");
    let doc = applied.document;
    assert_eq!(
        Document::parse(doc.to_json()).expect("reopen imported document"),
        doc
    );

    let pages = doc.pages();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].name, "Page 1");

    let card = element(&doc, "Card");
    assert_eq!(
        card.styles.get("position").map(String::as_str),
        Some("absolute")
    );
    assert_eq!(card.styles.get("left").map(String::as_str), Some("0px"));
    assert_eq!(card.styles.get("top").map(String::as_str), Some("0px"));
    assert_eq!(card.styles.get("width").map(String::as_str), Some("400px"));
    assert_eq!(card.styles.get("height").map(String::as_str), Some("300px"));
    assert_eq!(
        card.styles.get("background").map(String::as_str),
        Some("#FFFFFF")
    );
    assert_eq!(
        card.styles.get("overflow").map(String::as_str),
        Some("hidden")
    );

    let accent = element(&doc, "Accent");
    assert_eq!(accent.parent_id.as_deref(), Some(card.id.as_str()));
    assert_eq!(accent.styles.get("left").map(String::as_str), Some("20px"));
    assert_eq!(accent.styles.get("top").map(String::as_str), Some("20px"));
    assert_eq!(
        accent.styles.get("width").map(String::as_str),
        Some("120px")
    );
    assert_eq!(
        accent.styles.get("height").map(String::as_str),
        Some("60px")
    );
    assert_eq!(
        accent.styles.get("background").map(String::as_str),
        Some("#0D99FF")
    );
    assert_eq!(
        accent.styles.get("border-radius").map(String::as_str),
        Some("8px")
    );

    let dot = element(&doc, "Dot");
    assert_eq!(
        dot.styles.get("border-radius").map(String::as_str),
        Some("50%")
    );
    assert_eq!(
        dot.styles.get("background").map(String::as_str),
        Some("#FF5500")
    );

    let title = element(&doc, "Title");
    assert_eq!(
        title.styles.get("font-size").map(String::as_str),
        Some("24px")
    );
    assert_eq!(
        title.styles.get("font-weight").map(String::as_str),
        Some("700")
    );
    assert_eq!(
        title.styles.get("color").map(String::as_str),
        Some("#111111")
    );
    assert_eq!(
        title.styles.get("font-family").map(String::as_str),
        Some("\"sourcesanspro\", sans-serif")
    );
    let text = doc
        .nodes
        .values()
        .filter_map(|node| match node {
            Node::Text(text) if text.parent_id.as_deref() == Some(title.id.as_str()) => Some(text),
            _ => None,
        })
        .next()
        .expect("Title holds a text node");
    assert_eq!(text.text, "Hello Penpot");
}

#[test]
fn nested_layers_are_positioned_relative_to_their_parent() {
    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
    root["shapes"] = json!(["board"]);
    let mut board = shape("board", "frame", "Board", 100.0, 50.0, 300.0, 200.0);
    board["shapes"] = json!(["kid", ROOT_ID, "group"]);
    board["fills"] = json!([{ "fillColor": "#ffffff", "fillOpacity": 1 }]);
    let mut kid = shape("kid", "rect", "Kid", 120.0, 70.0, 30.0, 40.0);
    kid["parentId"] = json!("board");
    kid["frameId"] = json!("board");
    let mut group = shape("group", "group", "Group", 150.0, 90.0, 40.0, 40.0);
    group["parentId"] = json!("board");
    // Infer this group's children from parentId.
    let mut grandkid = shape("grandkid", "rect", "Grandkid", 170.0, 110.0, 20.0, 20.0);
    grandkid["parentId"] = json!("group");

    let bytes = archive(
        manifest(1),
        &[
            ("files/file.json", json!({ "id": "file", "name": "Nested" })),
            page_entry("page", "Page 1"),
            (
                "files/file/pages/page/00000000-0000-0000-0000-000000000000.json",
                root,
            ),
            ("files/file/pages/page/board.json", board),
            ("files/file/pages/page/kid.json", kid),
            ("files/file/pages/page/group.json", group),
            ("files/file/pages/page/grandkid.json", grandkid),
        ],
    );
    let import = from_bytes(&bytes).expect("nested archive");
    let (doc, warnings) = apply(&import);
    assert!(warnings.is_empty(), "{warnings:?}");

    let board = element(&doc, "Board");
    assert_eq!(board.styles.get("left").map(String::as_str), Some("0px"));
    assert_eq!(board.styles.get("top").map(String::as_str), Some("0px"));
    let kid = element(&doc, "Kid");
    assert_eq!(kid.parent_id.as_deref(), Some(board.id.as_str()));
    assert_eq!(kid.styles.get("left").map(String::as_str), Some("20px"));
    assert_eq!(kid.styles.get("top").map(String::as_str), Some("20px"));
    let group = element(&doc, "Group");
    assert!(kid.order < group.order);
    assert_eq!(group.styles.get("left").map(String::as_str), Some("50px"));
    assert_eq!(group.styles.get("top").map(String::as_str), Some("40px"));
    let grandkid = element(&doc, "Grandkid");
    assert_eq!(grandkid.parent_id.as_deref(), Some(group.id.as_str()));
    assert_eq!(
        grandkid.styles.get("left").map(String::as_str),
        Some("20px")
    );
    assert_eq!(grandkid.styles.get("top").map(String::as_str), Some("20px"));
}

#[test]
fn listed_roots_keep_their_order_and_unlisted_orphans_follow_them() {
    let bytes = archive(
        manifest(1),
        &[
            page_entry("page", "Page 1"),
            (
                "files/file/pages/page/00000000-0000-0000-0000-000000000000.json",
                json!({ "type": "frame", "shapes": ["z", ROOT_ID, "b"] }),
            ),
            (
                "files/file/pages/page/z.json",
                json!({ "type": "group", "name": "Z", "shapes": ["nested"] }),
            ),
            (
                "files/file/pages/page/b.json",
                json!({ "type": "group", "name": "B", "parentId": "missing" }),
            ),
            (
                "files/file/pages/page/a.json",
                json!({ "type": "group", "name": "A", "parentId": "missing" }),
            ),
            (
                "files/file/pages/page/nested.json",
                json!({ "type": "group", "name": "Nested" }),
            ),
        ],
    );
    let import = from_bytes(&bytes).expect("orphan archive");
    let (doc, warnings) = apply(&import);
    assert!(warnings.is_empty(), "{warnings:?}");
    let z = element(&doc, "Z");
    assert_eq!(
        doc.ordered_roots(),
        [
            z.id.clone(),
            element(&doc, "B").id.clone(),
            element(&doc, "A").id.clone()
        ]
    );
    assert_eq!(element(&doc, "Nested").parent_id.as_ref(), Some(&z.id));
}

#[test]
fn unsupported_penpot_features_are_dropped_with_warnings() {
    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
    root["shapes"] = json!(["board"]);
    let mut board = shape("board", "frame", "Board", 0.0, 0.0, 400.0, 300.0);
    board["shapes"] = json!([
        "path", "gradient", "rotated", "corners", "hidden", "stroked"
    ]);
    let mut path = shape("path", "path", "Icon", 0.0, 0.0, 10.0, 10.0);
    path["parentId"] = json!("board");
    let mut gradient = shape("gradient", "rect", "Wash", 0.0, 0.0, 10.0, 10.0);
    gradient["parentId"] = json!("board");
    gradient["fills"] = json!([{ "fillColorGradient": { "type": "linear" } }]);
    let mut rotated = shape("rotated", "rect", "Tilted", 0.0, 0.0, 10.0, 10.0);
    rotated["parentId"] = json!("board");
    rotated["rotation"] = json!(30);
    rotated["shadow"] = json!([{ "id": "s1", "hidden": false }]);
    rotated["fills"] = json!([
        { "fillColor": "#111111", "fillOpacity": 1 },
        { "fillColor": "#222222", "fillOpacity": 1 }
    ]);
    rotated["r1"] = json!(4);
    rotated["r2"] = json!(8);
    rotated["r3"] = json!(4);
    rotated["r4"] = json!(4);
    let mut hidden = shape("hidden", "rect", "Ghost", 0.0, 0.0, 10.0, 10.0);
    hidden["parentId"] = json!("board");
    hidden["hidden"] = json!(true);
    let mut stroked = shape("stroked", "rect", "Outline", 0.0, 0.0, 10.0, 10.0);
    stroked["parentId"] = json!("board");
    stroked["strokes"] = json!([
        { "strokeColor": "#000000", "strokeWidth": 2, "strokeOpacity": 0.5, "strokeStyle": "solid", "strokeAlignment": "center" },
        { "strokeColor": "#ffffff", "strokeWidth": 1 }
    ]);

    let bytes = archive(
        manifest(1),
        &[
            (
                "files/file.json",
                json!({ "id": "file", "name": "Features" }),
            ),
            page_entry("page", "Page 1"),
            (
                "files/file/pages/page/00000000-0000-0000-0000-000000000000.json",
                root,
            ),
            ("files/file/pages/page/board.json", board),
            ("files/file/pages/page/path.json", path),
            ("files/file/pages/page/gradient.json", gradient),
            ("files/file/pages/page/rotated.json", rotated),
            ("files/file/pages/page/hidden.json", hidden),
            ("files/file/pages/page/stroked.json", stroked),
        ],
    );
    let import = from_bytes(&bytes).expect("feature archive");
    let (doc, warnings) = apply(&import);
    assert!(!doc.nodes.values().any(|node| {
        node.as_element()
            .is_some_and(|e| e.attributes.get(NAME_ATTRIBUTE).map(String::as_str) == Some("Icon"))
    }));
    let has = |phrase: &str| warnings.iter().any(|warning| warning.contains(phrase));
    assert!(
        has("Icon: path layers are not imported yet."),
        "{warnings:?}"
    );
    assert!(
        has("Wash: gradient and image fills are not imported yet."),
        "{warnings:?}"
    );
    assert!(
        has("Tilted: rotation and skew are not imported yet"),
        "{warnings:?}"
    );
    assert!(has("Tilted: shadows are not imported yet."), "{warnings:?}");
    assert!(has("Tilted: additional fills were dropped"), "{warnings:?}");
    assert!(
        has("Tilted: per-corner radii are not imported yet"),
        "{warnings:?}"
    );
    assert!(
        has("Outline: additional strokes were dropped"),
        "{warnings:?}"
    );
    assert!(
        has("Outline: the Penpot stroke alignment was approximated"),
        "{warnings:?}"
    );
    assert_eq!(
        element(&doc, "Ghost")
            .styles
            .get("display")
            .map(String::as_str),
        Some("none")
    );
    assert_eq!(
        element(&doc, "Tilted")
            .styles
            .get("background")
            .map(String::as_str),
        Some("#111111")
    );
    assert_eq!(
        element(&doc, "Outline")
            .styles
            .get("border")
            .map(String::as_str),
        Some("2px solid rgba(0, 0, 0, 0.5)")
    );
}

#[test]
fn rejects_compact_layouts_with_an_actionable_message() {
    let bytes = archive(manifest(3), &[("files/file.json", json!({ "id": "file" }))]);
    let error = from_bytes(&bytes).err().expect("unsupported version");
    assert!(error.contains("compact layout"), "{error}");
    assert!(error.contains("manifest version 3"), "{error}");
}

#[test]
fn rejects_archives_that_are_not_penpot_exports() {
    assert!(
        from_bytes(b"not a zip")
            .err()
            .expect("garbage")
            .contains("Penpot .penpot")
    );
    let bytes = archive(json!({ "type": "other", "version": 1, "files": [] }), &[]);
    assert!(
        from_bytes(&bytes)
            .err()
            .expect("manifest type")
            .contains("Penpot export")
    );
    let bytes = archive(
        json!({ "type": "penpot/export-files", "version": 1, "files": [] }),
        &[],
    );
    assert!(
        from_bytes(&bytes)
            .err()
            .expect("no files")
            .contains("no files")
    );
}

#[test]
fn pastes_a_page_into_the_selected_sheet_page() {
    let bytes = archive(
        manifest(1),
        &[
            ("files/file.json", json!({ "id": "file", "name": "Paste" })),
            (
                "files/file/pages/page.json",
                json!({ "name": "Page 1", "background": "#fed" }),
            ),
            (
                "files/file/pages/page/00000000-0000-0000-0000-000000000000.json",
                {
                    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
                    root["shapes"] = json!(["empty", "dot"]);
                    root
                },
            ),
            (
                "files/file/pages/page/empty.json",
                shape("empty", "rect", "Empty", -50.0, -40.0, 0.0, 0.0),
            ),
            ("files/file/pages/page/dot.json", {
                let mut rect = shape("dot", "rect", "Dot", 15.0, 25.0, 40.0, 40.0);
                rect["fills"] = json!([{ "fillColor": "#ff0000", "fillOpacity": 1 }]);
                rect
            }),
        ],
    );
    let import = from_bytes(&bytes).expect("paste archive");
    let mut doc = Document::empty("design", "Design", 1.0);
    let page = sheet_model::frames::page_node(sheet_model::frames::PageSpec {
        name: "Board",
        order: 1024.0,
        width: 800.0,
        height: 600.0,
        background: None,
        open: true,
    });
    let page_id = page.id().to_owned();
    doc.nodes.insert(page_id.clone(), page);
    doc.roots.push(page_id.clone());
    let plan = import
        .plan(
            &doc,
            Placement::Selection {
                page: Some(&page_id),
                origin: [100.0, 200.0],
            },
        )
        .expect("plan");
    assert_eq!(plan.roots.len(), 1);
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.contains("Empty: a shape without a size"))
    );
    let applied = doc
        .apply(&Transaction::new("Paste Penpot", plan.operations))
        .expect("apply");
    let dot = element(&applied.document, "Dot");
    assert_eq!(applied.document.stage_color(&Some(page_id.clone())), None);
    assert_eq!(dot.parent_id.as_deref(), Some(page_id.as_str()));
    assert_eq!(dot.styles.get("left").map(String::as_str), Some("100px"));
    assert_eq!(dot.styles.get("top").map(String::as_str), Some("200px"));
}

#[test]
fn imports_character_text_runs_without_type_and_keeps_line_height_unitless() {
    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
    root["shapes"] = json!(["board"]);
    let mut board = shape("board", "frame", "Board", 0.0, 0.0, 300.0, 100.0);
    board["showContent"] = json!(true);
    board["shapes"] = json!(["text"]);
    let mut text = shape("text", "text", "Title", 10.0, 10.0, 200.0, 40.0);
    text["parentId"] = json!("board");
    text["content"] = json!({
        "type": "root",
        "children": [{
            "type": "paragraph-set",
            "children": [{
                "type": "paragraph",
                "textAlign": "center",
                "children": [{
                    "characters": "Hi there",
                    "fontSize": "16",
                    "lineHeight": 1.2,
                    "fills": []
                }]
            }]
        }]
    });
    let bytes = archive(
        manifest(1),
        &[
            (
                "files/file.json",
                json!({ "id": "file", "name": "Characters" }),
            ),
            page_entry("page", "Page 1"),
            (
                "files/file/pages/page/00000000-0000-0000-0000-000000000000.json",
                root,
            ),
            ("files/file/pages/page/board.json", board),
            ("files/file/pages/page/text.json", text),
        ],
    );
    let import = from_bytes(&bytes).expect("characters archive");
    let (doc, warnings) = apply(&import);
    assert!(warnings.is_empty(), "{warnings:?}");

    let board = element(&doc, "Board");
    assert_eq!(
        board.styles.get("overflow").map(String::as_str),
        Some("visible")
    );
    assert_eq!(
        board.styles.get("box-sizing").map(String::as_str),
        Some("border-box")
    );
    let title = element(&doc, "Title");
    assert_eq!(
        title.styles.get("line-height").map(String::as_str),
        Some("1.2")
    );
    assert_eq!(
        title.styles.get("font-size").map(String::as_str),
        Some("16px")
    );
    assert_eq!(
        title.styles.get("text-align").map(String::as_str),
        Some("center")
    );
    let text = doc
        .nodes
        .values()
        .filter_map(|node| match node {
            Node::Text(text) if text.parent_id.as_deref() == Some(title.id.as_str()) => Some(text),
            _ => None,
        })
        .next()
        .expect("Title holds a text node");
    assert_eq!(text.text, "Hi there");
}

fn import_paragraph(paragraph: Value) -> (Document, Vec<String>) {
    let mut title = shape("title", "text", "Title", 0.0, 0.0, 200.0, 40.0);
    title["content"] = paragraph;
    let bytes = archive(
        manifest(1),
        &[
            page_entry("page", "Page 1"),
            ("files/file/pages/page/title.json", title),
        ],
    );
    apply(&from_bytes(&bytes).expect("text archive"))
}

#[test]
fn untyped_text_keeps_its_style_and_reports_dropped_fills_across_runs() {
    let (doc, warnings) = import_paragraph(json!({
        "type": "paragraph",
        "children": [
            {"text": "Hello", "fontSize": "1.5em", "lineHeight": "125%", "letterSpacing": "-0.5",
             "fills": [{"fillColor": "#123", "fillOpacity": 0.5}, {"fillColor": "#456"}]},
            {"characters": " Penpot", "fills": [{"fillImage": {"id": "image"}}]}
        ]
    }));
    let title = element(&doc, "Title");
    assert_eq!(title.styles["font-size"], "1.5em");
    assert_eq!(title.styles["line-height"], "125%");
    assert_eq!(title.styles["letter-spacing"], "-0.5px");
    assert_eq!(title.styles["color"], "rgba(17, 34, 51, 0.5)");
    assert!(
        doc.nodes
            .values()
            .any(|node| matches!(node, Node::Text(text) if text.text == "Hello Penpot"))
    );
    for phrase in ["additional fills", "image fills", "rich text runs"] {
        assert!(
            warnings
                .iter()
                .any(|w| w.starts_with("Title: ") && w.contains(phrase)),
            "{warnings:?}"
        );
    }
}

#[test]
fn unsupported_text_fills_warn_even_on_a_single_run() {
    let (doc, warnings) = import_paragraph(json!({
        "characters": "Hello",
        "fills": [{"fillColorGradient": {"type": "linear"}}]
    }));
    assert!(!element(&doc, "Title").styles.contains_key("color"));
    assert!(
        warnings
            .iter()
            .any(|w| w.starts_with("Title: ") && w.contains("gradient")),
        "{warnings:?}"
    );

    let (doc, warnings) = import_paragraph(json!({
        "characters": "Hello",
        "fills": [{
            "fillColorGradient": {
                "type": "linear",
                "startX": 0.0, "startY": 0.0, "endX": 1.0, "endY": 0.0,
                "stops": [
                    { "color": "#ff0000", "opacity": 1, "offset": 0 },
                    { "color": "#0000ff", "opacity": 1, "offset": 1 }
                ]
            }
        }]
    }));
    assert!(!element(&doc, "Title").styles.contains_key("color"));
    assert!(
        warnings
            .iter()
            .any(|w| w.starts_with("Title: ") && w.contains("gradient")),
        "{warnings:?}"
    );
}

#[test]
fn rejects_text_formatting_that_is_not_a_single_supported_css_value() {
    let (doc, warnings) = import_paragraph(json!({
        "type": "paragraph", "textAlign": "left; display: none",
        "children": [{
            "type": "text", "text": "Kept", "fontSize": "16px; color: red",
            "fontWeight": "700; background: none", "fontStyle": "italic; opacity: 0",
            "fontFamily": "Wrong\"; color: red",
            "lineHeight": "1.2; visibility: hidden", "letterSpacing": "NaN"
        }]
    }));
    let title = element(&doc, "Title");
    for key in [
        "text-align",
        "font-size",
        "font-family",
        "font-weight",
        "font-style",
        "line-height",
        "letter-spacing",
    ] {
        assert!(!title.styles.contains_key(key), "{key} was imported");
    }
    assert!(
        doc.nodes
            .values()
            .any(|node| matches!(node, Node::Text(text) if text.text == "Kept"))
    );
    assert_eq!(warnings.len(), 7, "{warnings:?}");
    assert!(
        warnings.iter().all(|w| w.starts_with("Title: ")),
        "{warnings:?}"
    );
}

#[test]
fn rejects_invalid_color_bytes_without_slicing_through_utf8() {
    for color in ["#éa", "#aé123", "#aé12345", "#+a00ff", "#000000+1"] {
        assert_eq!(mapping::css_color(color, None), None, "{color}");
    }
}

#[test]
fn repeated_fill_warnings_do_not_repeat_an_unbounded_layer_name() {
    let mut rect = shape("rect", "rect", &"画".repeat(2000), 0.0, 0.0, 10.0, 10.0);
    rect["fills"] = Value::Array(vec![json!({"fillImage": {}}); 2_000]);
    let bytes = archive(
        manifest(1),
        &[
            page_entry("page", "Page 1"),
            ("files/file/pages/page/rect.json", rect),
        ],
    );
    let (_, warnings) = apply(&from_bytes(&bytes).expect("fills archive"));
    assert!(warnings[0].starts_with('画'));
    assert!(warnings.iter().map(String::len).sum::<usize>() < 1024 * 1024);
    assert!(warnings.len() < 2_000);
    assert!(warnings.last().is_some_and(|w| w.contains("omitted")));
}

#[test]
fn synthetic_root_is_never_imported_and_dropped_roots_do_not_shift_the_page() {
    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
    root["shapes"] = json!([]);
    let mut board = shape("board", "frame", "Board", 100.0, 50.0, 200.0, 100.0);
    board["fills"] = json!([{ "fillColor": "#ffffff", "fillOpacity": 1 }]);
    let mut path = shape("path", "path", "Far Icon", -500.0, -400.0, 10.0, 10.0);
    path["parentId"] = json!(ROOT_ID);
    let bytes = archive(
        manifest(1),
        &[
            ("files/file.json", json!({ "id": "file", "name": "Roots" })),
            page_entry("page", "Page 1"),
            (
                "files/file/pages/page/00000000-0000-0000-0000-000000000000.json",
                root,
            ),
            ("files/file/pages/page/board.json", board),
            ("files/file/pages/page/path.json", path),
        ],
    );
    let import = from_bytes(&bytes).expect("roots archive");
    let (doc, warnings) = apply(&import);
    assert!(
        !doc.nodes
            .values()
            .any(|node| node.as_element().is_some_and(|e| e
                .attributes
                .get(NAME_ATTRIBUTE)
                .map(String::as_str)
                == Some("Root Frame")))
    );
    let board = element(&doc, "Board");
    assert_eq!(board.styles.get("left").map(String::as_str), Some("0px"));
    assert_eq!(board.styles.get("top").map(String::as_str), Some("0px"));
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("Far Icon: path layers")),
        "{warnings:?}"
    );
}

#[test]
fn empty_pages_alone_do_not_count_as_editable_layers() {
    let bytes = archive(
        manifest(1),
        &[
            page_entry("page", "One"),
            (
                "files/file/pages/second.json",
                json!({ "name": "Two", "index": 1 }),
            ),
        ],
    );
    let import = from_bytes(&bytes).expect("two blank pages");
    let doc = Document::empty("design", "Design", 1.0);
    assert!(matches!(
        import.plan(&doc, Placement::Pages),
        Err(message) if message.contains("No editable Penpot layers")
    ));
}

#[test]
fn open_pages_keep_their_penpot_background() {
    let bytes = archive(
        manifest(1),
        &[
            ("files/file.json", json!({ "id": "file", "name": "Pages" })),
            (
                "files/file/pages/page.json",
                json!({ "id": "page", "name": "One", "index": 0, "background": "#abc" }),
            ),
            (
                "files/file/pages/page/00000000-0000-0000-0000-000000000000.json",
                {
                    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
                    root["shapes"] = json!(["a"]);
                    root
                },
            ),
            (
                "files/file/pages/page/a.json",
                shape("a", "rect", "A", 0.0, 0.0, 10.0, 10.0),
            ),
            (
                "files/file/pages/second.json",
                json!({ "id": "second", "name": "Two", "index": 1, "background": "#112233" }),
            ),
            (
                "files/file/pages/second/00000000-0000-0000-0000-000000000000.json",
                {
                    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
                    root["shapes"] = json!(["b"]);
                    root
                },
            ),
            (
                "files/file/pages/second/b.json",
                shape("b", "rect", "B", 0.0, 0.0, 10.0, 10.0),
            ),
        ],
    );
    let import = from_bytes(&bytes).expect("pages archive");
    let original = Document::empty("design", "Design", 1.0);
    let plan = import.plan(&original, Placement::Pages).expect("plan");
    assert_eq!(plan.layer_count, 2, "one shape on each page");
    let applied = original
        .apply(&Transaction::new("Import Penpot", plan.operations))
        .expect("apply");
    let doc = applied.document;
    let pages = doc.pages();
    assert_eq!(pages.len(), 2);
    assert_eq!(doc.stage_color(&None), Some("#AABBCC"));
    let second = pages
        .iter()
        .find(|page| page.name == "Two")
        .expect("second page");
    let second_id = second.id.as_deref().expect("page id");
    assert_eq!(doc.stage_color(&second.id), Some("#112233"));
    let node = doc.element(second_id).expect("page element");
    assert_eq!(
        node.styles.get("background").map(String::as_str),
        Some("transparent")
    );
    let undone = doc.apply(&applied.inverse).expect("undo").document;
    assert_eq!(undone.metadata.stage_colors, original.metadata.stage_colors);
}

#[test]
fn penpot_gradient_fills_become_css_gradients() {
    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
    root["shapes"] = json!(["linear", "radial"]);
    let mut linear = shape("linear", "rect", "Fade", 0.0, 0.0, 100.0, 50.0);
    linear["fills"] = json!([{
        "fillColorGradient": {
            "type": "linear",
            "startX": 0.0, "startY": 0.0, "endX": 1.0, "endY": 0.0,
            "stops": [
                { "color": "#ff0000", "opacity": 1, "offset": 0 },
                { "color": "#0000ff", "opacity": 1, "offset": 1 }
            ]
        }
    }]);
    let mut radial = shape("radial", "circle", "Glow", 0.0, 0.0, 100.0, 50.0);
    radial["fills"] = json!([{
        "fillColorGradient": {
            "type": "radial",
            "startX": 0.5, "startY": 0.5, "endX": 1.0, "endY": 1.0,
            "stops": [
                { "color": "#ffffff", "opacity": 1, "offset": 0 },
                { "color": "#000000", "opacity": 0.5, "offset": 1 }
            ]
        }
    }]);
    let bytes = archive(
        manifest(1),
        &[
            ("files/file.json", json!({ "id": "file", "name": "Gradients" })),
            page_entry("page", "Page 1"),
            ("files/file/pages/page/00000000-0000-0000-0000-000000000000.json", root),
            ("files/file/pages/page/linear.json", linear),
            ("files/file/pages/page/radial.json", radial),
        ],
    );
    let import = from_bytes(&bytes).expect("gradient archive");
    let (doc, warnings) = apply(&import);
    assert!(
        !warnings.iter().any(|warning| warning.contains("gradient")),
        "gradients should import without warnings: {warnings:?}"
    );
    assert_eq!(
        element(&doc, "Fade").styles.get("background-image").map(String::as_str),
        Some("linear-gradient(90deg, #FF0000 0%, #0000FF 100%)")
    );
    assert_eq!(
        element(&doc, "Glow").styles.get("background-image").map(String::as_str),
        Some("radial-gradient(ellipse 55.9% 223.61% at 50% 50%, #FFFFFF 0%, rgba(0, 0, 0, 0.5) 100%)")
    );
}

#[test]
fn penpot_gradients_keep_their_handles_and_stacking_order() {
    let mut root = shape(ROOT_ID, "frame", "Root Frame", 0.0, 0.0, 0.01, 0.01);
    root["shapes"] = json!(["default", "inset", "faded", "above", "below"]);
    let mut default = shape("default", "rect", "Default", 0.0, 0.0, 100.0, 100.0);
    default["fills"] = json!([{
        "fillColorGradient": {
            "type": "radial", "width": 1,
            "startX": 0.5, "startY": 0.5, "endX": 0.5, "endY": 1.0,
            "stops": [
                { "color": "#ff0000", "opacity": 1, "offset": 0 },
                { "color": "#0000ff", "opacity": 1, "offset": 1 }
            ]
        }
    }]);
    let mut inset = shape("inset", "rect", "Inset", 0.0, 0.0, 100.0, 50.0);
    inset["fills"] = json!([{
        "fillColorGradient": {
            "type": "linear",
            "startX": 0.25, "startY": 0.5, "endX": 0.75, "endY": 0.5,
            "stops": [
                { "color": "#ff0000", "opacity": 1, "offset": 0 },
                { "color": "#0000ff", "opacity": 1, "offset": 1 }
            ]
        }
    }]);
    inset["strokes"] = json!([{
        "strokeColor": "#000000", "strokeOpacity": 1, "strokeWidth": 20,
        "strokeStyle": "solid", "strokeAlignment": "center"
    }]);
    let mut faded = shape("faded", "rect", "Faded", 0.0, 0.0, 100.0, 50.0);
    faded["fills"] = json!([{
        "fillOpacity": 0.5,
        "fillColorGradient": {
            "type": "linear",
            "startX": 0.0, "startY": 0.0, "endX": 1.0, "endY": 0.0,
            "stops": [
                { "color": "#ff0000", "opacity": 1, "offset": 0 },
                { "color": "#0000ff", "opacity": 1, "offset": 1 }
            ]
        }
    }]);
    let mut above = shape("above", "rect", "Above", 0.0, 0.0, 100.0, 50.0);
    above["fills"] = json!([
        { "fillColor": "#ffff00", "fillOpacity": 1 },
        { "fillColorGradient": {
            "type": "linear",
            "startX": 0.0, "startY": 0.0, "endX": 1.0, "endY": 0.0,
            "stops": [
                { "color": "#ff0000", "opacity": 1, "offset": 0 },
                { "color": "#0000ff", "opacity": 1, "offset": 1 }
            ]
        } }
    ]);
    let mut below = shape("below", "rect", "Below", 0.0, 0.0, 100.0, 50.0);
    below["fills"] = json!([
        { "fillColorGradient": {
            "type": "linear",
            "startX": 0.0, "startY": 0.0, "endX": 1.0, "endY": 0.0,
            "stops": [
                { "color": "#ff0000", "opacity": 1, "offset": 0 },
                { "color": "#0000ff", "opacity": 1, "offset": 1 }
            ]
        } },
        { "fillColor": "#ffff00", "fillOpacity": 1 }
    ]);
    let bytes = archive(
        manifest(1),
        &[
            ("files/file.json", json!({ "id": "file", "name": "Gradients" })),
            page_entry("page", "Page 1"),
            ("files/file/pages/page/00000000-0000-0000-0000-000000000000.json", root),
            ("files/file/pages/page/default.json", default),
            ("files/file/pages/page/inset.json", inset),
            ("files/file/pages/page/faded.json", faded),
            ("files/file/pages/page/above.json", above),
            ("files/file/pages/page/below.json", below),
        ],
    );
    let import = from_bytes(&bytes).expect("gradient archive");
    let (doc, warnings) = apply(&import);
    assert!(
        !warnings.iter().any(|warning| warning.contains("gradient")),
        "gradients should import without warnings: {warnings:?}"
    );
    let background = |name| element(&doc, name).styles.get("background-image").cloned();
    assert_eq!(
        background("Default"),
        Some("radial-gradient(ellipse 50% 50% at 50% 50%, #FF0000 0%, #0000FF 100%)".into())
    );
    assert_eq!(
        background("Inset"),
        Some("linear-gradient(90deg, #FF0000 25%, #0000FF 75%)".into())
    );
    assert_eq!(
        element(&doc, "Inset").styles.get("background-origin").map(String::as_str),
        Some("border-box")
    );
    assert_eq!(
        background("Faded"),
        Some("linear-gradient(90deg, rgba(255, 0, 0, 0.5) 0%, rgba(0, 0, 255, 0.5) 100%)".into())
    );
    assert_eq!(
        background("Above"),
        Some("linear-gradient(#FFFF00, #FFFF00), linear-gradient(90deg, #FF0000 0%, #0000FF 100%)".into())
    );
    assert_eq!(
        background("Below"),
        Some("linear-gradient(90deg, #FF0000 0%, #0000FF 100%), linear-gradient(#FFFF00, #FFFF00)".into())
    );
}
