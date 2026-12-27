#[test]
fn failed_web_icon_requests_stay_distinct_from_the_initial_search_until_retry() {
    use crate::{FILES, Library, Variant, late};
    let status = || (late::loading(), late::arrived(), late::failed(None, Variant::Regular));
    late::on_missing(|_| {});
    assert_eq!(status(), (false, 0, false));
    late::want_all();
    assert_eq!(status(), (true, 0, false));
    for file in FILES { late::supply(file, None); }
    late::want_all();
    assert_eq!(status(), (false, 0, true));
    late::retry();
    assert_eq!(status(), (true, 0, false));
    for file in FILES { late::supply(file, (file != "lucide.json.z").then(Vec::new)); }
    assert!(late::failed(Some(Library::Lucide), Variant::Regular));
    assert!(!late::failed(Some(Library::Hugeicons), Variant::Regular));
    late::retry();
    late::supply("lucide.json.z", Some(Vec::new()));
    assert_eq!(status(), (false, FILES.len(), false));
}

#[test]
fn library_index_searches_and_decodes_on_demand() {
    for lib in crate::Library::ALL {
        assert!(crate::count(lib) > 1_000, "{} should have >1000 icons", lib.id());
        let hits = crate::search("arrow", Some(lib), 10);
        assert_eq!(hits.len(), 10);
        let first = crate::icon(lib, &hits[0].name, crate::Variant::Regular).expect("matched icon must decode");
        assert_eq!(first.name, hits[0].name);
        assert!(!first.shapes.is_empty(), "decoded icon must have shapes");
        let built = crate::nodes(lib, &hits[0].name, &crate::Options::default()).expect("nodes must build");
        assert_eq!(built.len(), first.shapes.len() + 1);
    }
}

#[test]
fn phosphor_draws_every_icon_in_every_variant() {
    use crate::{Library::{Lucide, Phosphor}, Variant};
    let names = crate::search("", Some(Phosphor), usize::MAX);
    assert_eq!(names.len(), 1512);
    for variant in Variant::ALL {
        assert_eq!(crate::search_variant("", Some(Phosphor), variant, usize::MAX), names, "{}", variant.id());
        assert!(crate::icon(Phosphor, "heart", variant).is_some_and(|i| !i.shapes.is_empty()));
    }
    assert!(crate::search_variant("heart", None, Variant::Fill, 50).iter().all(|m| m.library == Phosphor));
    assert!(crate::icon(Lucide, "heart", Variant::Fill).is_none());
    assert!(crate::unavailable(Lucide, "heart", Variant::Fill).contains("Lucide has no fill variant"));
}

#[test]
fn a_placed_icon_changes_variant_in_place_and_undoes() {
    use crate::{Library::Phosphor, Options, Variant};
    use sheet_model::{Document, Node, Operation, Transaction};
    let nodes = crate::nodes(Phosphor, "heart", &Options { size: Some(40.0), color: Some("red".into()), ..Default::default() }).expect("heart");
    let id = nodes[0].id().to_owned();
    let doc = Document::empty("d", "D", 0.0)
        .apply(&Transaction::new("Insert", nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect())).expect("insert").document;
    let ops = crate::variant_operations(&doc, &id, Variant::Duotone).expect("operations");
    let applied = doc.apply(&Transaction::new("Variant", ops)).expect("apply");
    let node = applied.document.nodes.get(&id);
    assert_eq!((crate::variant(doc.nodes.get(&id)), crate::variant(node)), (Variant::Regular, Variant::Duotone));
    let (Some(Node::Element(before)), Some(Node::Element(after))) = (doc.nodes.get(&id), node) else { panic!("svg") };
    assert_eq!((&before.styles, before.attributes.get("viewBox")), (&after.styles, after.attributes.get("viewBox")));
    let kids = applied.document.index().children(&id).to_vec();
    assert_eq!(kids.len(), 2);
    assert!(kids.iter().any(|k| matches!(applied.document.nodes.get(k), Some(Node::Element(e)) if e.attributes.get("opacity").is_some_and(|o| o == "0.2"))));
    let undone = applied.document.apply(&applied.inverse).expect("undo").document;
    assert_eq!(undone.nodes, doc.nodes);
}

#[test]
fn phosphor_variant_edits_leave_custom_artwork_intact() {
    use crate::{Library::Phosphor, Options, Variant};
    use sheet_model::{Document, Node, Operation, Transaction};
    let mut nodes = crate::nodes(Phosphor, "heart", &Options::default()).expect("heart");
    let id = nodes[0].id().to_owned();
    let Node::Element(path) = &mut nodes[1] else { panic!("path") };
    path.attributes.insert("d".into(), "M0 0L10 10".into());
    let doc = Document::empty("d", "D", 0.0)
        .apply(&Transaction::new("Insert", nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect())).expect("insert").document;
    assert!(crate::variant_operations(&doc, &id, Variant::Regular).expect("unchanged").is_empty());
    assert!(crate::variant_operations(&doc, &id, Variant::Fill).is_err());
}

#[test]
fn replacing_the_same_glyph_refuses_custom_path_opacity() {
    use crate::{Library::Phosphor, Options, Variant};
    use sheet_model::{Document, Node, Operation, Transaction};
    let mut nodes = crate::nodes(Phosphor, "heart", &Options::default()).expect("heart");
    let id = nodes[0].id().to_owned();
    let Node::Element(path) = &mut nodes[1] else { panic!("path") };
    path.attributes.insert("opacity".into(), "0.8".into());
    let doc = Document::empty("d", "D", 0.0)
        .apply(&Transaction::new("Insert", nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect())).expect("insert").document;
    let result = crate::replace_operations(&doc, &id, Phosphor, "Heart", Variant::Duotone);
    assert!(result.expect_err("edited path").contains("customized shapes"));
}

#[test]
fn replacing_an_icon_preserves_its_explicit_paint_and_undo() {
    use crate::{Library::{Hugeicons, Lucide, Phosphor}, Options, Variant};
    use sheet_model::{Document, Node, Operation, Transaction};
    let mut nodes = crate::nodes(Lucide, "heart", &Options::default()).expect("heart");
    let id = nodes[0].id().to_owned();
    let Node::Element(svg) = &mut nodes[0] else { panic!("svg") };
    svg.attributes.insert("stroke".into(), "#ff0000".into());
    let mut doc = Document::empty("d", "D", 0.0)
        .apply(&Transaction::new("Insert", nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect())).expect("insert").document;
    for (lib, paint) in [(Lucide, "stroke"), (Phosphor, "fill"), (Hugeicons, "stroke")] {
        let ops = crate::replace_operations(&doc, &id, lib, "star", Variant::Regular).expect("replace");
        let applied = doc.apply(&Transaction::new("Replace", ops)).expect("apply");
        assert_eq!(applied.document.element(&id).expect("same root").attributes[paint], "#ff0000");
        let undone = applied.document.apply(&applied.inverse).expect("undo").document;
        assert_eq!(undone.nodes.len(), doc.nodes.len());
        for (id, node) in doc.nodes.iter() {
            match (node, undone.nodes.get(id).expect("same layer")) {
                (Node::Element(before), Node::Element(after)) => {
                    assert_eq!(before.attributes.len(), after.attributes.len());
                    for (key, value) in before.attributes.iter() {
                        assert_eq!(after.attributes.get(key.as_str()), Some(value));
                    }
                    assert_eq!(before.styles, after.styles);
                }
                (before, after) => assert_eq!(before, after),
            }
        }
        doc = applied.document;
    }
}

mod custom_svg {
    use crate::svg::{SvgError, custom_nodes, looks_like_svg, parse, preview};
    use crate::Options;
    use sheet_model::{Document, Node, Operation, Transaction};

    const HEART: &str = r##"<?xml version="1.0"?>
<!-- from a designer -->
<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" onload="alert(1)">
  <title>Heart</title>
  <g style="stroke-width: 2; fill: none">
    <path d="M12 21 3 12a5 5 0 0 1 9-6 5 5 0 0 1 9 6z" stroke-linecap="round"/>
    <circle cx="12" cy="9" r="1" fill="url(#g)"/>
  </g>
  <defs><linearGradient id="g"><stop offset="0" stop-color="#f0f"/></linearGradient></defs>
</svg>"##;

    #[test]
    fn markup_becomes_an_icon_tree() {
        assert!(looks_like_svg(HEART) && looks_like_svg("<svg viewBox='0 0 1 1'/>"));
        assert!(!looks_like_svg("svg is great") && !looks_like_svg("<svgx>"));
        let root = match parse(HEART) {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        };
        assert!(!root.attributes.contains_key("onload") && !root.attributes.contains_key("xmlns"));
        assert_eq!(root.children.iter().map(|c| c.tag.as_str()).collect::<Vec<_>>(), vec!["g", "defs"], "title is dropped");
        assert_eq!(root.children[0].styles.get("stroke-width").map(String::as_str), Some("2"));

        let nodes = custom_nodes(&root, " Heart ", &Options { size: Some(48.0), ..Default::default() });
        let Some(Node::Element(svg)) = nodes.first().cloned() else { panic!("svg first") };
        assert_eq!((svg.attributes.get("data-icon-library").map(String::as_str), svg.attributes.get("data-icon-name").map(String::as_str)), (Some("svg"), Some("Heart")));
        assert_eq!((svg.styles.get("width").map(String::as_str), svg.styles.get("height").map(String::as_str)), (Some("48px"), Some("48px")));
        assert!(!svg.attributes.contains_key("width"), "size moves to styles");
        assert_eq!(nodes.len(), 7, "svg, g, path, circle, defs, linearGradient, stop");

        // It inserts into a document and previews with inherited paint.
        let mut doc = Document::empty("d", "D", 0.0);
        doc = match doc.apply(&Transaction::new("Insert", nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect())) {
            Ok(r) => r.document,
            Err(e) => panic!("{e}"),
        };
        let (shapes, vb) = preview(&doc, &svg.id);
        assert_eq!(vb, (24.0, 24.0));
        assert_eq!(shapes.len(), 2);
        assert_eq!(shapes[0].1.get("stroke-width").map(String::as_str), Some("2"));
    }

    #[test]
    fn unsafe_or_broken_markup_is_refused() {
        assert_eq!(parse("  "), Err(SvgError::Empty));
        assert_eq!(parse("<div></div>"), Err(SvgError::NotSvg));
        assert_eq!(parse("<svg><script>alert(1)</script></svg>"), Err(SvgError::Unsupported { tag: "script".into() }));
        assert_eq!(parse("<svg><foreignObject/></svg>"), Err(SvgError::Unsupported { tag: "foreignObject".into() }));
        assert!(matches!(parse("<svg><path d='M0 0'></svg>"), Err(SvgError::Malformed { .. })));
        assert!(matches!(parse("<svg></svg><svg></svg>"), Err(SvgError::Malformed { .. })));
        let linked = match parse("<svg><path d='M0 0' fill='url(https://x.test/a.svg#p)' href='https://x.test'/></svg>") {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        };
        assert!(linked.children[0].attributes.get("fill").is_none() && linked.children[0].attributes.get("href").is_none());
    }
}
