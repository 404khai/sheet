use super::*;
use crate::ops::NodePatch;

#[test]
fn clipboard_html_collects_nested_responsive_sheets_once_in_cascade_order() {
    let mut doc = Document::empty("nested", "Nested", 0.);
    let mut outer = String::new();
    for (symbol, markup, class) in [
        ("Inner", "<article><b className='label'>Copy</b></article>", "label"),
        ("Outer", "<section className='panel'><Inner /></section>", "panel"),
        ("Private", "<div className='secret'>Hidden</div>", "secret"),
    ] {
        let plan = doc.import_component(&jsx::Import {
            symbol: symbol.into(), code: format!("function {symbol}() {{return {markup}}}"),
            css: Some(format!("@container (max-width: 250px){{.{class}{{display:none}}}}")), ..Default::default()
        }).expect("import");
        doc = doc.apply(&Transaction::new("Define", plan.operations)).expect("component").document;
        if symbol == "Outer" { outer = plan.component_id; }
    }
    let plan = doc.import_html("<main><Outer/><Outer/><aside><Private/></aside></main>", html::Target::Append { parent: None }).unwrap();
    doc = doc.apply(&Transaction::new("Place", plan.operations)).unwrap().document;
    let group = &plan.roots[0];
    let hidden = doc.index().children(group)[2].clone();
    let doc = doc.apply(&Transaction::new("Hide", vec![Operation::LayerSetState {
        id: hidden, state: LayerState { hidden: true, locked: false },
    }])).unwrap().document;
    for ids in [&plan.roots, &doc.components[&outer].template_root_ids] {
        let copied = doc.clipboard_html(ids);
        assert_eq!(copied.matches(".label{").count(), 1, "{copied}");
        assert_eq!(copied.matches(".panel{").count(), 1, "{copied}");
        assert_eq!(copied.matches("<style>").count(), 1, "{copied}");
        assert!(!copied.contains("secret") && !copied.contains("Hidden"), "{copied}");
        let subset = doc.ordered_stylesheets().into_iter().filter(|s| !s.name.contains("Private"))
            .flat_map(|s| s.ordered_rules()).map(|r| r.selector.as_str()).collect::<Vec<_>>();
        assert!(copied.find(subset[0]) < copied.find(subset[1]), "{copied}");
    }
}

#[test]
fn responsive_component_clipboards_keep_css_and_import_it_as_rules() {
    let doc = Document::empty("d", "Components", 0.);
    let source = r#"function Banner({title = "Now"}) { return <article style={{width:350, containerType:"inline-size"}}><b className="title">{title}</b></article>; }"#;
    let css = "@container (max-width: 260px){.title{display:none !important}}";
    let plan = doc.import_component(&jsx::Import { symbol: "Banner".into(), code: source.into(), css: Some(css.into()), ..Default::default() }).expect("import");
    let id = plan.component_id;
    let doc = doc.apply(&Transaction::new("Banner", plan.operations)).expect("component").document;
    assert!(doc.responsive_component(&id));
    let css = doc.component_css(&id);
    let html = doc.clipboard_html(&doc.components[&id].template_root_ids);
    assert!(html.starts_with(&format!("<style>{css}</style><article")), "{html}");
    for code in [doc.component_jsx(&id, code::Lang::Tsx).unwrap(), doc.component_jsx(&id, code::Lang::Jsx).unwrap(), doc.component_effect_ui(&id).unwrap()] {
        assert!(code.contains("@container (max-width: 260px)"), "{code}");
        let next = Document::empty("other", "Other", 0.);
        let plan = next.import_component(&jsx::Import { symbol: "Banner".into(), code: code.clone(), ..Default::default() })
            .unwrap_or_else(|e| panic!("{e}\n{code}"));
        let next = next.apply(&Transaction::new("Paste", plan.operations)).expect("paste").document;
        assert_eq!(next.component_css(&plan.component_id), css, "{code}");
        assert_eq!(next.nodes.len(), doc.nodes.len(), "no style or fragment layers");
        assert_eq!(next.element(&next.components[&plan.component_id].template_root_ids[0]).expect("root").tag, "article");
    }
    for code in [
        r#"function Unsafe({css = ""}) { return <><style data-component-css="">{css}</style><article/></> }"#,
        r#"function Unsafe() { return <div><style data-component-css="">{"p{color:red}"}</style></div> }"#,
    ] {
        assert!(doc.import_component(&jsx::Import { symbol: "Unsafe".into(), code: code.into(), ..Default::default() }).is_err());
    }
}

thread_local! {
    static IDS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Makes the ids `new_id` gives on this thread follow from `seed`, so that a random case which fails
/// is the same one when it runs again.
fn seed_ids(seed: u64) {
    IDS.set(Some(seed));
}

/// The next of those, in no order, as those with a time in them.
pub(crate) fn seeded() -> Option<u64> {
    let next = IDS.get()?.wrapping_add(0x9E37_79B9_7F4A_7C15);
    IDS.set(Some(next));
    let mixed = (next ^ next >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    Some(mixed ^ mixed >> 31)
}

#[test]
fn react_keeps_static_checked_controls_interactive() {
    let doc = Document::empty("d", "Controls", 0.);
    let plan = doc.import_html("<div><input type='checkbox' checked><input type='radio' checked><input type='checkbox'></div>",
        html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&Transaction::new("Controls", plan.operations)).expect("apply").document;
    for lang in [code::Lang::Jsx, code::Lang::Tsx] {
        let out = doc.to_react(None, code::Styling::Inline, lang).expect("React");
        assert_eq!(out.matches(" defaultChecked").count(), 2, "{out}");
        assert!(!out.contains(" checked"));
    }
    assert_eq!(doc.to_html().matches(" checked").count(), 2);
    let plan = doc.import_component(&jsx::Import {
        symbol: "Toggle".into(), code: "function Toggle() { return <input type='checkbox' defaultChecked />; }".into(),
        ..Default::default()
    }).expect("import React initial state");
    let doc = doc.apply(&Transaction::new("Toggle", plan.operations)).expect("component").document;
    let template = &doc.components[&plan.component_id].template_root_ids[0];
    assert!(doc.element(template).expect("input").attributes.contains_key("checked"));
}

#[test]
fn design_materials_round_trip_and_default_to_light() {
    use crate::material::{Kind, Material};
    for kind in Kind::ALL {
        let light = Material { kind, dark: false };
        let dark = Material { kind, dark: true };
        assert_eq!(Material::parse(kind.name()), Some(light));
        assert_eq!(Material::parse(&format!("  {}  LIGHT ", kind.name().to_ascii_uppercase())), Some(light));
        assert_eq!(light.css(), kind.name());
        assert_eq!(Material::parse(&dark.css()), Some(dark));
        assert_ne!(light.tint(), dark.tint());
    }
    for invalid in ["", "none", "glass", "liquid-glass black", "vibrancy light dark", "none dark"] {
        assert!(Material::parse(invalid).is_none());
    }
}

#[test]
fn native_input_kinds_and_range_ticks_are_stable_across_renderers() {
    use crate::controls::{Input, RangeInput};
    let attrs = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| ((*k).into(), (*v).to_owned())).collect::<crate::Props>();
    let switch = attrs(&[("type", "checkbox"), ("role", "switch")]);
    assert_eq!(Input::of("input", &switch), Some(Input::Switch));
    assert_eq!(Input::of("button", &switch), None);
    let parse = |pairs| RangeInput::from_attributes(&attrs(pairs));
    let range = parse(&[("min", "-2"), ("max", "3"), ("step", "2"), ("value", "1")]);
    assert_eq!(range.value, 2.);
    assert_eq!((range.at(0.), range.at(1.)), (-2., 2.));
    assert_eq!(parse(&[("max", "NaN"), ("value", "inf")]).value, 50.);
    assert_eq!(parse(&[("min", "4"), ("max", "-5")]).fraction(), 0.);
    assert_eq!(parse(&[("step", "any")]).at(0.125), 12.5);
    assert!((parse(&[("min", "0.1"), ("max", "0.3"), ("step", "0.1")]).at(1.) - 0.3).abs() < 1e-8);
}

#[test]
fn operation_progress_counts_successes_without_exposing_partial_failures() {
    let doc = sample();
    let patch = |id: &str| Operation::NodePatch { id: id.into(), patch: NodePatch::Text { text: "changed".into() } };
    let mut seen = Vec::new();
    let tx = Transaction::new("Two edits", vec![patch("t"), patch("missing")]);
    let failed = doc.clone().apply_indexed_with_progress(&tx, &mut |done, total| seen.push((done, total)));
    assert!(matches!(failed, Err((Some(1), ApplyError::MissingNode { .. }))));
    assert_eq!(seen, vec![(0, 2), (1, 2)]);
    assert_eq!(doc.nodes["t"], sample().nodes["t"]);
    seen.clear();
    let tx = Transaction::new("Edit text", vec![patch("t")]);
    let done = doc.clone().apply_indexed_with_progress(&tx, &mut |done, total| seen.push((done, total))).expect("apply");
    assert_eq!(seen, vec![(0, 1), (1, 1)]);
    assert_eq!(done.document.apply(&done.inverse).expect("undo").document, doc);
}

#[test]
fn large_documents_round_trip_and_keep_the_node_ceiling_atomic() {
    assert_eq!(MAX_NODES, 1_000_000);
    let mut doc = Document::empty("large", "Large", 1.0);
    let node = |index: usize| Node::Text(TextNode {
        id: format!("text-{index}"), parent_id: None, order: index as f64, text: "x".into(),
    });
    for index in 0..MAX_NODES - 1 {
        let node = node(index);
        doc.roots.push(node.id().into());
        doc.nodes.insert(node.id().into(), node);
    }
    let tx = Transaction::new("Last node", vec![Operation::NodeInsert { node: node(MAX_NODES - 1) }]);
    let applied = doc.apply(&tx).expect("insert at the raised ceiling");
    assert_eq!(applied.document.nodes.len(), MAX_NODES);
    let reopened = Document::parse(applied.document.to_json()).expect("reopen large document");
    assert_eq!(reopened, applied.document);
    let too_many = Transaction::new("Over limit", vec![Operation::NodeInsert { node: node(MAX_NODES) }]);
    assert!(matches!(reopened.apply(&too_many), Err(ApplyError::TooManyNodes)));
    assert_eq!(reopened.nodes.len(), MAX_NODES);
    assert_eq!(reopened.apply(&applied.inverse).expect("undo").document, doc);
    let mut over = reopened;
    let extra = node(MAX_NODES);
    over.nodes.insert(extra.id().into(), extra);
    assert!(matches!(Document::parse(over.to_json()), Err(ParseError::TooManyNodes { count }) if count == MAX_NODES + 1));
}

fn sample() -> Document {
    let json = r#"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{
        "a":{"kind":"element","id":"a","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"10px"}},
        "b":{"kind":"element","id":"b","parentId":"a","order":2,"namespace":"html","tag":"span","attributes":{},"styles":{}},
        "t":{"kind":"text","id":"t","parentId":"b","order":1,"text":"hi"}
      },
      "roots":["a"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},
      "metadata":{"createdAt":1,"updatedAt":2}
    }"#;
    match Document::parse(json) {
        Ok(d) => d,
        Err(e) => panic!("sample parses: {e}"),
    }
}

#[test]
fn page_only_edits_are_versionable() {
    let doc = sample();
    let mut next = doc.clone();
    next.metadata.page_one_name = Some("Shipping".into());
    assert!(doc.differs(&next));
    assert_eq!(doc.diff(&next).changed, 1);
    next.metadata.page = Some(PageSize { width: 320., height: 480. });
    assert_eq!(doc.diff(&next).changed, 2);
}

#[test]
fn node_storage_identity_changes_even_for_nonstructural_edits() {
    let doc = sample();
    assert!(doc.nodes.shares_storage(&doc.clone().nodes));
    let edit = Transaction::new("Text", vec![Operation::NodePatch {
        id: "t".into(), patch: NodePatch::Text { text: "after".into() },
    }]);
    let changed = doc.apply(&edit).expect("patch").document;
    assert!(!doc.nodes.shares_storage(&changed.nodes));
}

#[test]
fn layer_visibility_and_locks_survive_undo_and_never_modify_authored_styles() {
    let doc = sample();
    let state = |locked, hidden| Transaction::new("Layer", vec![Operation::LayerSetState {
        id: "b".into(), state: LayerState { locked, hidden },
    }]);
    let lock = doc.apply(&state(true, false)).expect("lock");
    let locked = &lock.document;
    assert_eq!(locked.locked_by("t"), Some("b"));
    assert_eq!(locked.nodes, doc.nodes);
    assert_eq!(locked.portable_html(), doc.portable_html());
    assert_eq!(locked.to_css(), doc.to_css());
    assert_eq!(locked.diff(&doc).changed, 1);
    assert!(locked.differs(&doc));
    let edit = Transaction::new("Overwrite", vec![Operation::NodePatch { id: "t".into(), patch: NodePatch::Text { text: "Changed".into() } }]);
    let delete = Transaction::new("Delete", vec![Operation::NodeDelete { id: "a".into() }]);
    let insert = Transaction::new("Insert", vec![Operation::NodeInsert { node: Node::Text(TextNode { id: "n".into(), text: "Added".into(), parent_id: Some("b".into()), order: 2. }) }]);
    for tx in [&edit, &delete, &insert] {
        assert!(matches!(locked.apply(tx), Err(ApplyError::Locked { .. })));
        let draft = doc.apply(tx).expect("branch edit").document;
        assert!(locked.check_merge_locks(&draft).is_err());
    }
    assert_eq!(locked.apply(&lock.inverse).expect("unlock").document, doc);
    let hide = doc.apply(&state(false, true)).expect("hide");
    let hidden = &hide.document;
    assert_eq!(hidden.hidden_by("t"), Some("b"));
    assert_eq!(hidden.nodes, doc.nodes);
    assert!(hidden.node_html("a").contains("hi"));
    assert!(!hidden.portable_html().contains("hi"));
    let jsx = |d: &Document| d.to_react(None, code::Styling::Inline, code::Lang::Jsx).expect("JSX");
    assert!(jsx(&doc).contains("<span"));
    assert!(!jsx(hidden).contains("<span"));
    assert_eq!(Document::parse(hidden.to_json()).expect("round trip"), *hidden);
    let removed = hidden.apply(&delete).expect("delete hidden");
    assert!(removed.document.metadata.layer_states.is_empty());
    assert_eq!(removed.document.apply(&removed.inverse).expect("restore").document, *hidden);
    assert_eq!(hidden.apply(&hide.inverse).expect("show").document, doc);
    assert_eq!(merge::merge(&doc, &doc, hidden, &BTreeMap::new()).expect("merge").document, *hidden);
    let hide_then_delete = Transaction::new("Hide and delete", vec![
        Operation::LayerSetState { id: "b".into(), state: LayerState { locked: false, hidden: true } },
        Operation::NodeDelete { id: "a".into() },
    ]);
    let gone = doc.apply(&hide_then_delete).expect("hide and delete");
    assert!(gone.document.metadata.layer_states.is_empty());
    let undone = gone.document.apply(&gone.inverse).expect("undo");
    assert_eq!(undone.document, doc);
    assert_eq!(undone.document.apply(&undone.inverse).expect("redo").document, gone.document);
}

#[test]
fn layer_state_merges_treat_an_absent_map_as_empty() {
    let set = |d: &Document, id: &str, hidden| d.apply(&Transaction::new("Layer", vec![Operation::LayerSetState {
        id: id.into(), state: LayerState { locked: false, hidden },
    }])).expect("layer").document;
    let base = set(&sample(), "b", true);
    let main = set(&base, "b", false);
    assert!(!main.to_json().contains("layerStates"));
    let branch = set(&base, "t", true);
    let merged = merge::merge(&base, &main, &branch, &BTreeMap::new()).expect("merge");
    assert!(merged.unresolved.is_empty(), "{:?}", merged.conflicts);
    assert!(!merged.document.layer_state("b").hidden);
    assert!(merged.document.layer_state("t").hidden);
}

#[test]
fn a_board_copy_keeps_child_visibility_and_locks_in_one_reversible_edit() {
    let state = LayerState { locked: true, hidden: true };
    let doc = sample().apply(&Transaction::new("Hide", vec![Operation::LayerSetState { id: "b".into(), state }])).expect("hide").document;
    let clip = clipboard::Layers::capture(&doc, &["a".into()]);
    let copy = clip.plan_copy(&doc, None).expect("copy");
    let next = doc.apply(&Transaction::new("Duplicate", copy.operations)).expect("duplicate");
    assert_eq!(next.document.layer_state(&copy.mapping["b"]), state);
    let undo = next.document.apply(&next.inverse).expect("undo");
    assert_eq!(undo.document, doc);
    assert_eq!(undo.document.apply(&undo.inverse).expect("redo").document, next.document);
}

#[test]
fn rejects_a_missing_parent() {
    let json = r#"{"model":"web","schemaVersion":3,"id":"d","name":"D","nodes":{
      "x":{"kind":"text","id":"x","parentId":"nope","order":1,"text":""}},"roots":[]}"#;
    assert!(matches!(Document::parse(json), Err(ParseError::BrokenTree { .. })));
}

#[test]
fn undo_restores_the_original_subtree_after_a_patch_and_delete() {
    let doc = sample();
    let tx = Transaction::new("Patch and delete", vec![
        Operation::NodePatch {
            id: "a".into(),
            patch: NodePatch::Element {
                tag: None,
                attributes: BTreeMap::new(),
                styles: [("width".into(), None), ("color".into(), Some("red".into()))].into(),
            },
        },
        Operation::NodeDelete { id: "a".into() },
    ]);
    let Ok(res) = doc.apply(&tx) else { panic!("delete applies") };
    assert!(res.document.nodes.is_empty());
    assert!(res.document.roots.is_empty());
    let Ok(back) = res.document.apply(&res.inverse) else { panic!("inverse applies") };
    assert_eq!(back.document.nodes, doc.nodes);
    assert_eq!(back.document.roots, doc.roots);
}

fn texts(doc: &Document) -> Vec<String> {
    let mut v: Vec<String> = doc.nodes.values().filter_map(|n| if let Node::Text(t) = n { Some(t.text.clone()) } else { None }).collect();
    v.sort();
    v
}

mod components {
    use super::*;
    use crate::{Component, Override};

    fn el(id: &str, parent: Option<&str>, tag: &str) -> Node {
        Node::Element(ElementNode { id: id.into(), parent_id: parent.map(Into::into), order: 1.0, namespace: Namespace::Html, tag: tag.into(), attributes: Default::default(), styles: Default::default() })
    }
    fn text(id: &str, parent: &str, t: &str) -> Node {
        Node::Text(TextNode { id: id.into(), parent_id: Some(parent.into()), order: 1.0, text: t.into() })
    }
    fn run(doc: &Document, ops: Vec<Operation>) -> crate::TransactionResult {
        match doc.apply(&Transaction::new("t", ops)) {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        }
    }

    /// A design with a page frame `f`, and a `Button` component (div > "Go").
    fn with_button() -> Document {
        let doc = Document::empty("d", "D", 0.0);
        let doc = run(&doc, vec![Operation::NodeInsert { node: el("f", None, "div") }]).document;
        run(&doc, vec![Operation::ComponentDefine {
            component: Component { id: "c".into(), name: "Button".into(), template_root_ids: vec!["t".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: vec![el("t", None, "button"), text("tt", "t", "Go")],
            stylesheet: None,
        }])
        .document
    }

    fn relink_fixture() -> Document {
        let mut ops = vec![];
        for (key, label) in [("library", "Go"), ("other", "Go"), ("near", "No")] {
            let root = format!("{key}-root");
            ops.push(Operation::ComponentDefine {
                component: Component { id: key.into(), name: "Button".into(), template_root_ids: vec![root.clone()], stylesheet_id: None, description: None, props: vec![], program: None },
                template: vec![el(&root, None, "button"), text(&format!("{key}-text"), &root, label)],
                stylesheet: None,
            });
        }
        ops.push(Operation::InstanceCreate { id: Some("use".into()), root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots: Default::default() });
        run(&with_button(), ops).document
    }

    #[test]
    fn the_same_transaction_makes_the_same_unnamed_instances() {
        let copy = |order| Operation::InstanceCreate { id: None, root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order, props: Default::default(), slots: Default::default() };
        let (doc, tx) = (with_button(), Transaction::new("Copies", vec![copy(1.), copy(2.)]));
        let made = doc.apply(&tx).expect("apply").document;
        assert_eq!(made.instances.len(), 2);
        assert!(doc.apply(&tx).expect("apply again").document == made);
        let again = made.apply(&Transaction { id: "another".into(), ..tx }).expect("a new transaction").document;
        assert_eq!(again.instances.len(), 4);
    }

    #[test]
    fn relink_preserves_descendant_overrides_and_round_trips() {
        let doc = relink_fixture();
        let live = doc.instances["use"].bindings.iter().find(|(_, t)| *t == "tt").unwrap().0.clone();
        let doc = run(&doc, vec![Operation::InstanceSetOverride {
            instance_id: "use".into(), id: live.clone(), value: Override::Text { text: "Buy".into() },
        }]).document;
        let op = doc.plan_relink("use", &["library".into()]).unwrap();
        let result = run(&doc, vec![op]);
        assert_eq!(result.document.nodes, doc.nodes);
        assert_eq!(result.document.instances["use"].bindings[&live], "library-text");
        assert_eq!(result.document.instances["use"].overrides, doc.instances["use"].overrides);
        let undo = result.document.apply(&result.inverse).unwrap();
        assert_eq!(undo.document, doc);
        assert_eq!(undo.document.apply(&undo.inverse).unwrap().document, result.document);
    }

    #[test]
    fn relink_maps_prop_targets_and_preserves_existing_values() {
        use crate::components::{PropDef, PropKind, PropValue};
        let mut doc = relink_fixture();
        for (component, root, text) in [("c", "t", "tt"), ("library", "library-root", "library-text")] {
            doc = run(&doc, vec![Operation::ComponentSetProps {
                id: component.into(),
                props: vec![
                    PropDef { name: "label".into(), kind: PropKind::Text { target: text.into() } },
                    PropDef { name: "hint".into(), kind: PropKind::Attribute { target: root.into(), attribute: "title".into() } },
                    PropDef { name: "visible".into(), kind: PropKind::Boolean { default: true, target: Some(root.into()) } },
                    PropDef { name: "size".into(), kind: PropKind::Variant { options: vec!["sm".into(), "lg".into()], default: "sm".into() } },
                ],
            }]).document;
        }
        doc = run(&doc, vec![Operation::InstanceSetProps {
            instance_id: "use".into(),
            props: [
                ("label".into(), Some(PropValue::Text("Buy".into()))),
                ("hint".into(), Some(PropValue::Text("Purchase".into()))),
                ("visible".into(), Some(PropValue::Bool(true))),
            ].into(),
        }]).document;
        let op = doc.plan_relink("use", &["library".into()]).expect("independent template IDs");
        let result = run(&doc, vec![op]);
        assert_eq!(result.document.nodes, doc.nodes);
        assert_eq!(result.document.instances["use"].props, doc.instances["use"].props);
        assert_eq!(result.document.instances["use"].component_id, "library");
        assert!(result.document.instances["use"].bindings.values().any(|id| id == "library-text"));
        assert_eq!(result.document.apply(&result.inverse).unwrap().document, doc);

        // Even a valid target is incompatible if it points to a different corresponding node.
        let mut wrong = doc.clone();
        wrong.components.get_mut("library").unwrap().props[2].kind =
            PropKind::Boolean { default: true, target: Some("library-text".into()) };
        assert!(wrong.plan_relink("use", &["library".into()]).is_err());
        let mut wrong = doc.clone();
        wrong.components.get_mut("library").unwrap().props[2].kind =
            PropKind::Boolean { default: false, target: Some("library-root".into()) };
        assert!(wrong.plan_relink("use", &["library".into()]).is_err());
        let mut wrong = doc.clone();
        wrong.components.get_mut("library").unwrap().props[1].kind =
            PropKind::Attribute { target: "library-root".into(), attribute: "aria-label".into() };
        assert!(wrong.plan_relink("use", &["library".into()]).is_err());
        let mut wrong = doc.clone();
        wrong.components.get_mut("library").unwrap().props[0].name = "caption".into();
        assert!(wrong.plan_relink("use", &["library".into()]).is_err());
        let mut wrong = doc.clone();
        wrong.components.get_mut("library").unwrap().props[1].kind =
            PropKind::Slot { target: "library-root".into() };
        assert!(wrong.plan_relink("use", &["library".into()]).is_err());
    }

    #[test]
    fn relink_refuses_ambiguity_near_matches_and_stale_batches() {
        let doc = relink_fixture();
        assert!(doc.plan_relink("use", &["library".into(), "other".into()]).unwrap_err().contains("ambiguous"));
        assert!(doc.plan_relink("use", &["near".into()]).is_err());
        let op = doc.plan_relink("use", &["library".into()]).unwrap();
        assert!(doc.apply(&Transaction::new("stale", vec![op.clone(), op])).is_err());
        assert_eq!(doc.instances["use"].component_id, "c");
    }

    #[test]
    fn relink_skips_locked_instances_and_rejects_stale_plans() {
        let doc = relink_fixture();
        let op = doc.plan_relink("use", &["library".into()]).unwrap();
        for id in [doc.instances["use"].root_id.clone(), "f".into()] {
            let locked = run(&doc, vec![Operation::LayerSetState {
                id: id.clone(), state: LayerState { locked: true, hidden: false },
            }]).document;
            assert!(locked.plan_relink("use", &["library".into()]).unwrap_err().contains("unlock"), "{id}");
            assert!(matches!(locked.apply(&Transaction::new("stale link", vec![op.clone()])), Err(ApplyError::Locked { .. })));
        }
    }

    #[test]
    fn relink_journals_absent_styles_and_follows_future_library_edits() {
        let doc = run(&relink_fixture(), vec![Operation::NodePatch {
            id: "library-root".into(),
            patch: NodePatch::Element {
                tag: None, attributes: Default::default(),
                styles: [("color".into(), Some("blue".into())), ("flex-shrink".into(), Some("0".into()))].into(),
            },
        }]).document;
        let op = doc.plan_relink("use", &["library".into()]).unwrap();
        let linked = run(&doc, vec![op]);
        let usage = &linked.document.instances["use"];
        let Override::Attributes { properties, .. } = &usage.overrides[&usage.root_id] else { panic!("expected style journal") };
        assert_eq!(properties["color"], None);
        assert_eq!(properties["flex-shrink"], None);
        assert_eq!(linked.document.apply(&linked.inverse).unwrap().document, doc);
        let edited = run(&linked.document, vec![Operation::NodePatch {
            id: "library-text".into(), patch: NodePatch::Text { text: "Updated".into() },
        }]);
        assert_eq!(texts(&edited.document).iter().filter(|s| **s == "Updated").count(), 2);
    }

    #[test]
    fn linking_a_nested_symbol_rebinds_its_copies_and_replays_library_edits() {
        let define = |id: &str, nodes: Vec<Node>| Operation::ComponentDefine {
            component: Component { id: id.into(), name: id.into(), template_root_ids: vec![nodes[0].id().into()], stylesheet_id: None, description: None, props: vec![], program: None },
            template: nodes, stylesheet: None,
        };
        let mut icon = el("icon", Some("panel"), "div");
        if let Node::Element(e) = &mut icon { e.styles.insert("width".into(), "16px".into()); }
        let doc = run(&with_button(), vec![
            define("symbol", vec![el("art", None, "div"), el("shape", Some("art"), "span")]),
            define("kit", vec![el("panel", None, "div"), icon, el("path", Some("icon"), "span")]),
            Operation::InstanceCreate { id: Some("outer".into()), root_id: Some("copy".into()), component_id: "kit".into(), parent_id: Some("f".into()), order: 1., props: Default::default(), slots: Default::default() },
        ]).document;
        let op = crate::relink::LayerIndex::new(&doc).plan(&doc, "icon", "symbol").unwrap();
        for target in ["icon", "path", "panel"] {
            let controlled = run(&doc, vec![Operation::ComponentSetProps {
                id: "kit".into(),
                props: vec![PropDef { name: "visible".into(), kind: PropKind::Boolean {
                    default: true, target: Some(target.into()),
                }}],
            }]).document;
            let plan = crate::relink::LayerIndex::new(&controlled).plan(&controlled, "icon", "symbol");
            assert_eq!(plan.is_ok(), target == "panel", "{target}: {plan:?}");
        }
        let locked = run(&doc, vec![Operation::LayerSetState {
            id: "copy-path".into(), state: LayerState { locked: true, hidden: false },
        }]).document;
        assert!(locked.apply(&Transaction::new("stale link", vec![op.clone()])).is_err());
        let result = run(&doc, vec![op.clone()]);
        let linked = &result.document;
        assert_eq!(linked.nodes, doc.nodes);
        assert!(linked.instance_rooted_at("icon").unwrap().populated);
        assert_eq!(linked.instance_rooted_at("copy-icon").unwrap().bindings["copy-path"], "shape");
        assert!(!linked.instances["outer"].bindings.contains_key("copy-path"));
        assert!(linked.apply(&Transaction::new("duplicate", vec![op])).is_err());
        let edit = run(linked, vec![Operation::NodePatch { id:"shape".into(), patch:NodePatch::Element {
            tag:None, attributes:Default::default(),styles:[("color".into(),Some("red".into()))].into(),
        }}]);
        for id in ["path","copy-path"] { assert_eq!(edit.document.element(id).unwrap().styles["color"], "red"); }
        assert_eq!(edit.document.element("copy-icon").unwrap().styles["width"], "16px");
        let undo = linked.apply(&result.inverse).unwrap();
        assert_eq!(undo.document, doc);
        assert_eq!(undo.document.apply(&undo.inverse).unwrap().document, *linked);
    }

    #[test]
    fn relink_skips_usage_inside_a_template() {
        let doc = relink_fixture();
        let doc = run(&doc, vec![Operation::InstanceCreate {
            id: Some("nested".into()), root_id: None, component_id: "c".into(), parent_id: Some("other-root".into()), order: 2.0, props: Default::default(), slots: Default::default(),
        }]).document;
        assert!(doc.plan_relink("nested", &["library".into()]).unwrap_err().contains("nested"));
    }

    #[test]
    fn enterprise_libraries_exceed_the_old_component_and_instance_caps() {
        let doc = with_button();
        let mut operations = Vec::new();
        for index in 1..257 {
            let id = format!("component-{index}");
            let root = format!("template-{index}");
            operations.push(Operation::ComponentDefine {
                component: Component { id, name: "Button".into(), template_root_ids: vec![root.clone()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
                template: vec![el(&root, None, "button")], stylesheet: None,
            });
        }
        for index in 0..2_001 {
            operations.push(Operation::InstanceCreate {
                id: Some(format!("instance-{index}")), root_id: None, component_id: "c".into(),
                parent_id: Some("f".into()), order: index as f64, props: Default::default(), slots: Default::default(),
            });
        }
        let applied = run(&doc, operations);
        assert_eq!(applied.document.components.len(), 257);
        assert_eq!(applied.document.instances.len(), 2_001);
        let reopened = Document::parse(applied.document.to_json()).expect("reopen library");
        assert_eq!(reopened, applied.document);
        assert_eq!(reopened.apply(&applied.inverse).expect("undo library").document, doc);
    }

    #[test]
    fn instances_follow_their_template_and_keep_overrides() {
        let doc = with_button();
        let r = run(&doc, vec![
            Operation::InstanceCreate { id: Some("i1".into()), root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots: Default::default() },
            Operation::InstanceCreate { id: Some("i2".into()), root_id: None, component_id: "c".into(), parent_id: Some("f".into()), order: 2.0, props: Default::default(), slots: Default::default() },
        ]);
        let doc = r.document;
        assert_eq!(texts(&doc), vec!["Go", "Go", "Go"]);
        let live_text = doc.instances["i1"].bindings.iter().find(|(_, t)| t.as_str() == "tt").map(|(l, _)| l.clone()).unwrap_or_default();

        // A bound node refuses a direct patch; an override diverges it.
        assert!(matches!(doc.apply(&Transaction::new("x", vec![Operation::NodePatch { id: live_text.clone(), patch: NodePatch::Text { text: "No".into() } }])), Err(ApplyError::BoundToComponent { .. })));
        let doc = run(&doc, vec![Operation::InstanceSetOverride { instance_id: "i1".into(), id: live_text.clone(), value: Override::Text { text: "Buy".into() } }]).document;

        // Editing the template reaches the other instance, not the overridden text.
        let edited = run(&doc, vec![Operation::NodePatch { id: "tt".into(), patch: NodePatch::Text { text: "Start".into() } }]);
        assert_eq!(texts(&edited.document), vec!["Buy", "Start", "Start"]);
        // Undo puts every copy back.
        let undone = run(&edited.document, edited.inverse.operations.clone()).document;
        assert_eq!(texts(&undone), vec!["Buy", "Go", "Go"]);

        // A template insert appears in each instance.
        let added = run(&doc, vec![Operation::NodeInsert { node: text("t2", "t", "!") }]).document;
        assert_eq!(texts(&added).iter().filter(|t| t.as_str() == "!").count(), 3);
    }

    #[test]
    fn a_text_override_survives_react_export_as_an_instance_edit() {
        let mut doc = with_button();
        for (index, name) in ["one", "two"].into_iter().enumerate() {
            doc = run(&doc, vec![Operation::InstanceCreate {
                id: Some(name.into()), root_id: Some(format!("root-{name}")), component_id: "c".into(),
                parent_id: Some("f".into()), order: index as f64, props: Default::default(), slots: Default::default(),
            }]).document;
        }
        let doc = run(&doc, doc.plan_text_edit("root-one-tt", "Buy".into()).unwrap()).document;
        let doc = run(&doc, doc.plan_text_edit("tt", "Start".into()).unwrap()).document;
        let jsx = doc.to_react(None, crate::code::Styling::Inline, crate::code::Lang::Tsx).unwrap();
        assert!(jsx.contains("text: \"Buy\"") && jsx.contains("?.text ?? \"Start\"") && jsx.contains("<Button />"), "{jsx}");
        assert!(jsx.contains("export function Button("));
    }

    #[test]
    fn react_export_omits_a_hidden_layer_inside_a_nested_instance() {
        let doc = with_button();
        let doc = run(&doc, vec![Operation::ComponentDefine {
            component: Component { id: "o".into(), name: "Outer".into(), template_root_ids: vec!["ot".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: vec![el("ot", None, "section")],
            stylesheet: None,
        }]).document;
        let doc = run(&doc, vec![Operation::InstanceCreate {
            id: Some("outer".into()), root_id: Some("outer-root".into()), component_id: "o".into(),
            parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots: Default::default(),
        }]).document;
        let doc = run(&doc, vec![Operation::InstanceCreate {
            id: Some("inner".into()), root_id: Some("inner-root".into()), component_id: "c".into(),
            parent_id: Some("ot".into()), order: 1.0, props: Default::default(), slots: Default::default(),
        }]).document;
        let nested = doc.instances.values()
            .find(|i| i.component_id == "c" && doc.parent_instance(i).is_some_and(|p| p.id == "outer"))
            .expect("nested Button in the live Outer");
        let label = nested.bindings.iter().find(|(_, t)| t.as_str() == "tt").map(|(l, _)| l.clone()).expect("bound label");
        let jsx = |doc: &Document| doc.to_react(Some("f"), crate::code::Styling::Inline, crate::code::Lang::Jsx).unwrap();
        let shown = jsx(&doc);
        assert!(shown.contains("<Outer />"), "{shown}");
        let hidden = run(&doc, vec![Operation::LayerSetState { id: label, state: LayerState { hidden: true, locked: false } }]).document;
        let out = jsx(&hidden);
        assert!(!out.contains("<Outer />"), "{out}");
        let main = out.split("export default").nth(1).unwrap_or(&out);
        assert!(!main.contains("Go") && !main.contains("<Button"), "{out}");
    }

    #[test]
    fn a_component_with_instances_cannot_be_deleted_and_undo_redefines_it() {
        let doc = with_button();
        let instance = |parent_id| Operation::InstanceCreate {
            id: None, root_id: None, component_id: "c".into(), parent_id, order: 9.0, props: Default::default(), slots: Default::default(),
        };
        assert!(doc.apply(&Transaction::new("Self-reference", vec![instance(Some("t".into()))])).is_err());
        let used = run(&doc, vec![instance(None)]).document;
        assert!(used.apply(&Transaction::new("x", vec![Operation::ComponentDelete { id: "c".into() }])).is_err());
        let gone = run(&doc, vec![Operation::ComponentDelete { id: "c".into() }]);
        assert!(gone.document.components.is_empty() && !gone.document.nodes.contains_key("t"));
        let back = run(&gone.document, gone.inverse.operations.clone()).document;
        assert_eq!(back.components, doc.components);
        assert_eq!(back.roots, vec!["f".to_owned()]);
    }

    mod props {
        use super::*;
        use crate::components::{PropDef, PropKind, PropValue};

        fn def(name: &str, kind: PropKind) -> PropDef {
            PropDef { name: name.into(), kind }
        }
        fn create(id: &str, props: &[(&str, PropValue)]) -> Operation {
            Operation::InstanceCreate {
                id: Some(id.into()),
                root_id: Some(format!("{id}-root")),
                component_id: "c".into(),
                parent_id: Some("f".into()),
                order: 1.0,
                props: props.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
                slots: Default::default(),
            }
        }
        fn live_of(doc: &Document, inst: &str, template: &str) -> NodeId {
            doc.instances[inst].bindings.iter().find(|(_, t)| t.as_str() == template).map(|(l, _)| l.clone()).unwrap_or_default()
        }
        fn text_of(doc: &Document, id: &str) -> String {
            match doc.nodes.get(id) {
                Some(Node::Text(t)) => t.text.clone(),
                other => panic!("{id} is not text: {other:?}"),
            }
        }

        /// Button (button > "Go") with label, size and loud props.
        fn button_with_props() -> Document {
            let doc = with_button();
            run(&doc, vec![Operation::ComponentSetProps {
                id: "c".into(),
                props: vec![
                    def("label", PropKind::Text { target: "tt".into() }),
                    def("size", PropKind::Variant { options: vec!["sm".into(), "lg".into()], default: "sm".into() }),
                    def("loud", PropKind::Boolean { default: false, target: None }),
                ],
            }])
            .document
        }

        #[test]
        fn props_drive_text_and_variant_attributes_and_undo() {
            let doc = button_with_props();
            let made = run(&doc, vec![create("i", &[("label", PropValue::Text("Buy".into())), ("size", PropValue::Text("lg".into()))])]);
            let doc = made.document;
            assert_eq!(Document::parse(doc.to_json()).expect("reload props"), doc);
            let root = doc.element("i-root").expect("root");
            assert_eq!(root.attributes.get("data-size").map(String::as_str), Some("lg"));
            assert_eq!(root.attributes.get("data-loud").map(String::as_str), Some("false"));
            assert_eq!(text_of(&doc, &live_of(&doc, "i", "tt")), "Buy");

            let invalid = Operation::InstanceSetProps {
                instance_id: "i".into(),
                props: [("size".into(), Some(PropValue::Text("xl".into())))].into(),
            };
            assert!(doc.apply(&Transaction::new("Unknown variant", vec![invalid])).is_err());
            let set = run(&doc, vec![Operation::InstanceSetProps { instance_id: "i".into(), props: [("label".to_owned(), None), ("loud".to_owned(), Some(PropValue::Bool(true)))].into() }]);
            assert_eq!(text_of(&set.document, &live_of(&set.document, "i", "tt")), "Go", "an unset text prop follows the template");
            assert_eq!(set.document.element("i-root").and_then(|e| e.attributes.get("data-loud")).map(String::as_str), Some("true"));
            let back = run(&set.document, set.inverse.operations.clone()).document;
            assert_eq!(back.nodes, doc.nodes);
            assert_eq!(back.instances, doc.instances);
        }

        /// Card (section > body > "Body") with a `content` slot on body.
        fn card() -> Document {
            let doc = Document::empty("d", "D", 0.0);
            let doc = run(&doc, vec![Operation::NodeInsert { node: el("f", None, "div") }]).document;
            run(&doc, vec![Operation::ComponentDefine {
                component: Component {
                    id: "c".into(),
                    name: "Card".into(),
                    program: None,
                    template_root_ids: vec!["t".into()],
                    stylesheet_id: None,
                    description: None,
                    props: vec![def("content", PropKind::Slot { target: "body".into() })],
                },
                template: vec![el("t", None, "section"), el("body", Some("t"), "div"), text("dflt", "body", "Body")],
                stylesheet: None,
            }])
            .document
        }

        #[test]
        fn canvas_components_can_be_linked_without_replacing_their_instances() {
            let doc = run(&button_with_props(), vec![create("i", &[("label", PropValue::Text("Mine".into()))])]).document;
            let source = doc.component_jsx("c", crate::code::Lang::Tsx).unwrap();
            let input = crate::jsx::Import {
                component_id: Some("c".into()), symbol: "Button".into(), path: Some("src/Button.tsx".into()),
                reviewed_baseline: Some(doc.component_fingerprint(&doc.components["c"]).unwrap()), code: source, ..Default::default()
            };
            let plan = doc.import_component(&input).expect("our own definition can be linked");
            assert_eq!(plan.component_id, "c");
            let linked = run(&doc, plan.operations);
            assert_eq!(linked.document.instances, doc.instances);
            assert_eq!(linked.document.components.len(), 1);
            assert_eq!(text_of(&linked.document, &live_of(&doc, "i", "tt")), "Mine");
            assert!(linked.document.import_component(&input).unwrap().operations.is_empty());
            assert_eq!(run(&linked.document, linked.inverse.operations).document, doc);
        }

        #[test]
        fn text_edit_clears_a_legacy_mask_and_resets_with_exact_undo() {
            let doc = run(&button_with_props(), vec![create("i", &[])]).document;
            let live = live_of(&doc, "i", "tt");
            let masked = run(&doc, vec![Operation::InstanceSetOverride {
                instance_id: "i".into(), id: live.clone(), value: Override::Text { text: "Old".into() },
            }]).document;
            let edited = run(&masked, masked.plan_text_edit(&live, "New".into()).unwrap());
            assert_eq!(edited.document.instances["i"].props["label"], PropValue::Text("New".into()));
            assert!(edited.document.instances["i"].overrides.is_empty());
            assert_eq!(text_of(&edited.document, &live), "New");
            assert_eq!(run(&edited.document, edited.inverse.operations).document, masked);
            let back = run(&edited.document, edited.document.reset_instance("i").unwrap());
            assert_eq!(back.document, doc);
            assert_eq!(run(&back.document, back.inverse.operations).document, edited.document);
        }

        #[test]
        fn clearing_a_slot_does_not_resurrect_its_fallback_on_export() {
            let doc = run(&card(), vec![create("i", &[])]).document;
            let slot = live_of(&doc, "i", "body");
            let cleared = run(&doc, vec![Operation::NodeDelete { id: doc.index().children(&slot)[0].clone() }]).document;
            let jsx = cleared.to_react(None, crate::code::Styling::Inline, crate::code::Lang::Jsx).unwrap();
            assert!(jsx.contains("content={<></>}"), "{jsx}");
            let reset = run(&cleared, cleared.reset_slot("i", "content").unwrap());
            assert_eq!(text_of(&reset.document, &reset.document.index().children(&slot)[0]), "Body");
            assert_eq!(run(&reset.document, reset.inverse.operations).document, cleared);
        }

        #[test]
        fn slot_content_belongs_to_the_instance() {
            let doc = run(&card(), vec![create("i", &[])]).document;
            let body = live_of(&doc, "i", "body");
            let kids: Vec<NodeId> = doc.index().children(&body).to_vec();
            assert_eq!(kids.len(), 1);
            assert!(!doc.bound_index().contains_key(&kids[0]), "default content is copied, not bound");
            assert!(doc.accepts_children(&body) && !doc.accepts_children("i-root"));

            // Free layers: insert, patch and delete inside the slot; undo is exact.
            let added = run(&doc, vec![
                Operation::NodeInsert { node: text("mine", &body, "Mine") },
                Operation::NodePatch { id: kids[0].clone(), patch: NodePatch::Text { text: "Edited".into() } },
            ]);
            assert_eq!(text_of(&added.document, "mine"), "Mine");
            assert_eq!(run(&added.document, added.inverse.operations.clone()).document.nodes, doc.nodes);

            // Editing the template's default content does not reach existing instances.
            let template_edit = run(&doc, vec![Operation::NodeInsert { node: text("d2", "body", "More") }]).document;
            assert_eq!(template_edit.index().children(&body).len(), 1);

            // Deleting the instance and undoing brings the slot content back.
            let gone = run(&added.document, vec![Operation::InstanceDelete { id: "i".into() }]);
            let back = run(&gone.document, gone.inverse.operations.clone()).document;
            assert_eq!(back.nodes, added.document.nodes);
        }
    }
}

mod linked {
    use super::*;
    use crate::{jsx::Import, PropValue, Override, code::{Lang, Styling}};
    use crate::component_sync::{LinkUsage, Sync, Scope, digest};
    use std::collections::BTreeMap;

    const APP: &str = include_str!("../../sheet-jsx/fixtures/app.tsx");
    const CONTROLS: &str = include_str!("../../sheet-jsx/fixtures/window-controls.tsx");

    fn source(symbol: &str, path: &str, code: &str) -> Import {
        Import { symbol: symbol.into(), path: Some(path.into()), code: code.into(), ..Import::default() }
    }

    fn edit(doc: &Document, ops: Vec<Operation>) -> Document {
        doc.apply(&Transaction::new("test", ops)).expect("apply").document
    }

    fn import(doc: &Document, input: &Import) -> (Document, String) {
        let plan = doc.import_component(input).expect("compile");
        (edit(doc, plan.operations), plan.component_id)
    }

    fn app() -> (Document, Import, String) {
        let doc = Document::empty("window", "Window", 0.);
        let (doc, _) = import(&doc, &source("WindowControls", "src/window-controls.tsx", CONTROLS));
        let mut input = source("AppWindow", "src/app.tsx", APP);
        input.options.insert("platform".into(), vec!["macOS".into(), "Windows".into(), "Linux".into()]);
        let (doc, component) = import(&doc, &input);
        let placed = edit(&doc, vec![Operation::InstanceCreate {
            id: Some("window".into()), root_id: Some("window-root".into()), parent_id: None,
            component_id: component.clone(), order: 1.,
            props: [
                ("platform".into(), PropValue::Text("macOS".into())),
                ("title".into(), PropValue::Text("Sheet — Pricing".into())),
                ("columns".into(), PropValue::Number(2.into())),
            ].into(),
            slots: [("children".into(), vec![Node::Text(crate::TextNode { id: "content".into(), text: "Keep me".into(), parent_id: None, order: 1. })])].into(),
        }]);
        (placed, input, component)
    }

    fn set(id: &str, name: &str, value: PropValue) -> Operation {
        Operation::InstanceSetProps { instance_id: id.into(), props: [(name.into(), Some(value))].into() }
    }

    fn visible(doc: &Document, class: &str) -> bool {
        doc.descendants(&doc.index(), "window-root").iter().any(|id| {
            let Some(e) = doc.element(id) else { return false };
            if e.attributes.get("class").is_none_or(|c| c != class) { return false }
            let mut at = Some(id.as_str());
            while let Some(parent) = at.and_then(|p| doc.element(p)) {
                if parent.styles.get("display").is_some_and(|d| d == "none") { return false }
                at = parent.parent_id.as_deref();
            }
            true
        })
    }

    #[test]
    fn real_site_components_switch_nested_structure_without_losing_slots() {
        let (doc, input, component) = app();
        assert!(visible(&doc, "lights") && !visible(&doc, "win-controls") && !visible(&doc, "linux-controls"));
        let switched = doc.apply(&Transaction::new("Windows", vec![
            set("window", "platform", PropValue::Text("Windows".into())),
            set("window", "columns", PropValue::Number(3.into())),
        ])).unwrap();
        let win = &switched.document;
        assert!(visible(win, "win-controls") && !visible(win, "lights") && !visible(win, "linux-controls"));
        assert!(win.node_html("window-root").contains("data-columns=\"3\""));
        assert_eq!(win.nodes["content"], doc.nodes["content"]);
        assert_eq!(doc.instances.keys().collect::<Vec<_>>(), win.instances.keys().collect::<Vec<_>>());
        assert_eq!(edit(win, switched.inverse.operations), doc);
        assert!(win.apply(&Transaction::new("no 5", vec![set("window", "columns", PropValue::Number(5.into()))])).is_err());
        let jsx = win.to_react(None, Styling::Inline, Lang::Tsx).unwrap();
        assert!(jsx.contains("columns?: 2 | 3") && jsx.contains("<WindowControls platform={platform}") && jsx.contains("platform === \"Windows\""), "{jsx}");
        assert!(jsx.contains("Keep me") && jsx.contains("columns={3}"));
        assert_eq!(Document::parse(win.to_json()).unwrap(), *win);
        assert!(!win.to_json().contains("function AppWindow"));
        let repeated = win.import_component(&input).unwrap();
        assert_eq!(repeated.component_id, component);
        assert!(repeated.operations.is_empty());
    }

    #[test]
    fn source_refresh_checks_revisions_and_preserves_edited_parts() {
        let (doc, mut input, component) = app();
        let current = &doc.components[&component];
        let title = doc.instances["window"].bindings.iter().find(|(_, t)| current.text_prop_for(t) == Some("title")).unwrap().0;
        let mut edited = edit(&doc, doc.plan_text_edit(title, "New title".into()).unwrap());
        edited = edit(&edited, vec![Operation::InstanceSetOverride {
            instance_id: "window".into(), id: "window-root".into(),
            value: Override::CustomProperties { properties: [("color".into(), Some("tomato".into()))].into() },
        }]);
        input.code = APP.replace("className=\"window\" data-os", "className=\"window\" style={{ padding: 14 }} data-os")
            .replace("<WindowControls platform={platform} />", "<i data-sheet-key=\"badge\" /> <WindowControls platform={platform} />");
        assert!(edited.import_component(&input).unwrap_err().contains("baseRevision"));
        input.base_revision = Some(current.source().unwrap().revision.clone());
        let plan = edited.import_component(&input).unwrap();
        assert_eq!(plan.component_id, component);
        let refreshed = edited.apply(&Transaction::new("Refresh", plan.operations)).unwrap();
        let after = &refreshed.document;
        let root = after.element("window-root").unwrap();
        assert_eq!((&root.styles["padding"][..], &root.styles["color"][..]), ("14px", "tomato"));
        assert!(matches!(&after.nodes[title], Node::Text(t) if t.text == "New title"));
        assert_eq!(after.nodes["content"], edited.nodes["content"]);
        assert_eq!(after.instances.len(), edited.instances.len());
        assert!(after.import_component(&input).unwrap().operations.is_empty());
        assert_eq!(edit(after, refreshed.inverse.operations), edited);
    }

    #[test]
    fn effect_ui_refresh_keeps_overrides_on_the_keyed_sibling() {
        let mut input = source("Row", "Row.ts", r#"const Row = (h: Html.H<M>) =>
            h.div(h.span.key("a").children("A"), h.span.key("b").children("B"))"#);
        let (doc, component) = import(&Document::empty("d", "Row", 0.), &input);
        let html = doc.import_html("<Row />", crate::html::Target::Append { parent: None }).unwrap();
        let doc = edit(&doc, html.operations);
        let root = &html.roots[0];
        let first = doc.index().children(root)[0].clone();
        let text = doc.index().children(&first)[0].clone();
        let doc = edit(&doc, doc.plan_text_edit(&text, "Mine".into()).unwrap());
        input.base_revision = Some(doc.components[&component].source().unwrap().revision.clone());
        input.code = r#"const Row = (h: Html.H<M>) =>
            h.div(h.span.key("b").children("B"), h.span.key("a").children("A"))"#.into();
        let (updated, _) = import(&doc, &input);
        let html = updated.node_html(root);
        assert!(html.find("B").unwrap() < html.find("Mine").unwrap(), "{html}");
    }

    #[test]
    fn effect_ui_sync_combines_removals_insertions_and_aliased_slot_edits() {
        let input = source("Panel", "Panel.ts", r#"const Panel = (h: Html.H<M>,
            { label = "New", tone = "ink", children }: { label?: string; tone?: string; children?: View.Input<M> } = {}) =>
            h.article.attr("title", label).attr("data-tone", tone).children(children)"#);
        let (doc, _) = import(&Document::empty("d", "Panel", 0.), &input);
        let html = doc.import_html(r#"<Panel label="Old"><b>Original</b></Panel>"#, crate::html::Target::Append { parent: None }).unwrap();
        let doc = edit(&doc, html.operations);
        let root = &html.roots[0];
        let id = doc.instance_rooted_at(root).unwrap().id.clone();
        let text = doc.descendants(&doc.index(), root)[1].clone();
        for props in [r#"label: "Old""#, r#"children: ui.b.children("Original"), label: "Old""#] {
            let code = format!("const Page = (ui: Html.H<M>) => Panel(ui, {{ {props} }})");
            let linked = edit(&doc, doc.link_usage(&LinkUsage {
                instance_id: id.clone(), path: "Page.ts".into(), owner: "Page".into(), code: code.clone(), ..Default::default()
            }).unwrap());
            let changed = edit(&linked, vec![Operation::InstanceSetProps {
                instance_id: id.clone(),
                props: [("label".into(), None), ("tone".into(), Some(PropValue::Text("brand".into())))].into(),
            }]);
            let changed = edit(&changed, changed.plan_text_edit(&text, "New".into()).unwrap());
            let mut request = Sync { instance_id: Some(id.clone()), code: code.clone(), include_slots: true, ..Default::default() };
            let mut preview = changed.preview_component_sync(&request).unwrap();
            let updated = preview.files[0].apply(&code).unwrap();
            assert!(updated.contains(r#"tone: "brand""#) && !updated.contains("label:"), "{updated}");
            assert!(updated.contains(r#"children: ui.b.children("New")"#), "{updated}");
            let after = edit(&changed, preview.confirm(&[("Page.ts".into(), updated.clone())].into()).unwrap());
            request.code = updated;
            assert!(after.preview_component_sync(&request).unwrap().files.is_empty());
        }
    }

    #[test]
    fn effect_ui_exports_bound_custom_styles_textarea_values_and_distinct_names() {
        let input = source("Html", "Field.ts", r#"const Html = (h: Html.H<M>,
            { label = "New", color = "navy" }: { label?: string; color?: string } = {}) =>
            h.el("my-field").style({ display: "flex", color }).children(h.textarea.value(label))"#);
        let (doc, component) = import(&Document::empty("d", "Html", 0.), &input);
        let doc = edit(&doc, vec![Operation::InstanceCreate {
            id: Some("field".into()), root_id: Some("live".into()), component_id: component, parent_id: None,
            order: 1., props: Default::default(), slots: Default::default(),
        }]);
        for styling in [Styling::Inline, Styling::Tailwind] {
            let code = doc.to_effect_ui(None, styling).unwrap();
            for expected in ["export const Html2 = <M>", "export const Html3 = Html.component(", "Html2(h",
                r#""color:" + (color ?? "")"#, "h.textarea.value(label)"] {
                assert!(code.contains(expected), "missing {expected} in {code}");
            }
            if styling == Styling::Inline {
                assert!(code.contains(r#".attr("style", "display:flex" + ";" + "color:""#), "{code}");
            } else {
                assert!(code.contains(r#"class: "flex""#) && code.contains("style: \"color:\""), "{code}");
            }
        }
        let text = doc.descendants(&doc.index(), "live")[1].clone();
        let changed = edit(&doc, vec![Operation::InstanceSetOverride {
            instance_id: "field".into(), id: text, value: Override::Text { text: "Local".into() },
        }]);
        let code = changed.to_effect_ui(None, Styling::Inline).unwrap();
        assert!(code.contains("h.textarea.value($parts?.[") && code.contains("?.text ?? label)"), "{code}");
    }

    #[test]
    fn effect_ui_reserves_imports_and_prototype_bindings() {
        use crate::interactions::{Action, Interaction, Trigger};
        let doc = Document::empty("d", "Schema", 0.);
        let html = doc.import_html("<button>Play</button>", crate::html::Target::Append { parent: None }).unwrap();
        let root = &html.roots[0];
        let doc = edit(&doc, html.operations);
        let mut doc = edit(&doc, vec![Operation::InteractionAdd {
            id: root.clone(),
            interaction: Interaction {
                id: "toggle".into(), trigger: Trigger::Click,
                action: Action::ToggleClass { target: root.clone(), class: "active".into() },
            },
        }]);
        for name in ["Schema", "HtmlHead", "Effect", "Component", "Mount", "SheetPrototype"] {
            doc.name = name.into();
            let code = doc.to_effect_ui(None, Styling::Inline).unwrap();
            assert!(code.contains(&format!("export const {name}2 = Html.component(")), "{code}");
        }
    }

    #[test]
    fn conditions_drive_classes_styles_and_tokens_without_code_execution() {
        let doc = Document::empty("d", "Card", 0.);
        let input = source("Badge", "src/Badge.tsx", r#"
          function Badge({ tone = 'brand', size = 14, active = true }: {tone: 'brand' | 'quiet'; size: number; active: boolean}) {
            const dark = tone === 'brand'
            return <div className={dark ? 'solid' : 'flat'} style={{color: dark ? 'var(--brand)' : 'gray', fontSize: size}}>
              {active && <b>Active</b>}
            </div>
          }"#);
        let (doc, _) = import(&doc, &input);
        let html = doc.import_html("<Badge tone=\"quiet\" size=\"16\" active=\"false\" />", crate::html::Target::Append {parent:None}).unwrap();
        let doc = edit(&doc, html.operations);
        let id = &html.roots[0];
        let root = doc.element(id).unwrap();
        assert_eq!(root.styles["color"], "gray");
        assert_eq!(root.styles["font-size"], "16px");
        assert_eq!(root.attributes["class"], "flat");
        let instance_id = &doc.instance_rooted_at(id).unwrap().id;
        let doc = edit(&doc, vec![set(instance_id, "tone", PropValue::Text("brand".into()))]);
        assert_eq!(doc.element(id).unwrap().styles["color"], "var(--brand)");
        assert!(doc.import_component(&source("Unsafe", "src/x.tsx", "function Unsafe(){ return <script>oops</script> }")).is_err());
        assert!(doc.import_component(&source("Badge", "../x.tsx", &input.code)).is_err());
    }

    #[test]
    fn duplicating_a_linked_usage_preserves_the_component_not_the_call_site() {
        let (doc, _, _) = app();
        let linked = edit(&doc, doc.link_usage(&LinkUsage {
            instance_id: "window".into(), path: "src/app.tsx".into(), owner: "PlatformWindow".into(), code: APP.into(), ..Default::default()
        }).unwrap());
        let copy = crate::clipboard::Layers::capture(&linked, &["window-root".into()]).fresh_copy().unwrap();
        let new_root = copy.nodes[0].id().to_owned();
        let placed = linked.apply(&Transaction::new("Duplicate", vec![copy.into_operation()])).unwrap();
        let other = placed.document.instance_rooted_at(&new_root).expect("linked duplicate");
        assert!(other.source.is_none());
        assert_eq!(other.component_id, linked.instances["window"].component_id);
        assert_eq!(other.props, linked.instances["window"].props);
        assert!(placed.document.portable_node_html(&new_root).contains("Keep me"));
        let undo = placed.document.apply(&placed.inverse).unwrap();
        assert_eq!(undo.document, linked);
        assert_eq!(edit(&undo.document, undo.inverse.operations), placed.document);
    }

    #[test]
    fn shared_changes_keep_unrelated_source_and_one_off_overrides() {
        let source_code = "export const Tag = ({ label = 'Tag' }) => <b className=\"tag\">{label}</b>;\nconst other = 42;";
        let (doc, id) = import(&Document::empty("d", "Tags", 0.), &source("Tag", "Tag.tsx", source_code));
        let plan = doc.import_html("<Tag style=\"color:red\"/><Tag style=\"color:blue\"/>", crate::html::Target::Append {parent:None}).unwrap();
        let doc = edit(&doc, plan.operations);
        let one = &plan.roots[0];
        let two = &plan.roots[1];
        let first = doc.instance_rooted_at(one).unwrap();
        let request = Sync { scope: Scope::Component, instance_id: Some(first.id.clone()), code: source_code.into(), ..Default::default() };
        let mut preview = doc.preview_component_sync(&request).unwrap();
        let updated = preview.files[0].apply(source_code).unwrap();
        assert!(updated.ends_with(";\nconst other = 42;") && updated.contains("red"), "{updated}");
        let applied = edit(&doc, preview.confirm(&[("Tag.tsx".into(), updated)].into()).unwrap());
        assert_eq!(applied.element(one).unwrap().styles["color"], "red");
        assert_eq!(applied.element(two).unwrap().styles["color"], "blue");
        assert_eq!(applied.element(&applied.components[&id].template_root_ids[0]).unwrap().styles["color"], "red");
        assert!(!applied.instances[&first.id].overrides.values().any(|v| matches!(v, Override::CustomProperties {properties} if properties.contains_key("color"))));
    }

    #[test]
    fn an_instance_is_replaced_by_another_instance_but_never_by_nothing() {
        use crate::html::Target;
        let (doc, id) = import(&Document::empty("d", "Tags", 0.), &source("Tag", "Tag.tsx", "const Tag = () => <b>Tag</b>"));
        let placed = doc.import_html("<Tag/>", Target::Append { parent: None }).unwrap();
        let doc = edit(&doc, placed.operations);
        let target = Target::Replace { id: &placed.roots[0] };
        assert!(doc.import_html("<style>b{color:red}</style>", target).is_err());
        // An instance adds no plain nodes, only its root.
        let swap = doc.import_html("<Tag/>", target).unwrap();
        assert_eq!(swap.node_count, 0);
        assert_eq!(edit(&doc, swap.operations).roots, swap.roots);
        // A tag that matches two components is skipped. Say so instead of deleting the instance.
        let mut ambiguous = doc.clone();
        let twin = Component { id: "twin".into(), ..doc.components[&id].clone() };
        ambiguous.components.insert("twin".into(), twin);
        let refused = ambiguous.import_html("<Tag/>", target).unwrap_err();
        assert!(refused.contains("Several components match <Tag>"), "{refused}");
    }

    #[test]
    fn repeated_siblings_need_stable_keys_before_transferring_local_edits() {
        for key in ["", " key=\"first\""] {
            let original = format!("function Row(){{return <div><span{key}>First</span></div>}}");
            let mut input = source("Row", "Row.tsx", &original);
            let (doc, _) = import(&Document::empty("s", "Repeated", 0.), &input);
            let html = doc.import_html("<Row/>", crate::html::Target::Append {parent:None}).unwrap();
            let doc = edit(&doc, html.operations);
            let text = &doc.descendants(&doc.index(), &html.roots[0])[1];
            let doc = edit(&doc, doc.plan_text_edit(text, "Mine".into()).unwrap());
            input.code = original.replace("<div>", "<div><span>Earlier</span>");
            input.base_revision = Some(digest(&original));
            if key.is_empty() {
                assert!(doc.import_component(&input).unwrap_err().contains("stable key"));
            } else {
                let (updated, _) = import(&doc, &input);
                let body = updated.node_html(&html.roots[0]);
                assert!(body.find("Earlier").unwrap() < body.find("Mine").unwrap());
                assert_eq!(updated.nodes[text], doc.nodes[text]);
            }
        }
    }

    #[test]
    fn changing_a_slot_requires_explicit_scope_and_only_replaces_its_children() {
        let code = "function Panel({children}) {return <article>{children}</article>}";
        let caller = "function App(){return <main><Panel><b>Original</b></Panel><i>Outside</i></main>}";
        let (doc, _) = import(&Document::empty("s", "Slot", 0.), &source("Panel", "Panel.tsx", code));
        let html = doc.import_html("<Panel><b>Original</b></Panel>", crate::html::Target::Append {parent:None}).unwrap();
        let doc = edit(&doc, html.operations);
        let root = &html.roots[0];
        let id = doc.instance_rooted_at(root).unwrap().id.clone();
        let doc = edit(&doc, doc.link_usage(&LinkUsage {
            instance_id: id.clone(), path: "App.tsx".into(), owner: "App".into(), code: caller.into(), ..Default::default()
        }).unwrap());
        let text = &doc.descendants(&doc.index(), root)[1];
        let doc = edit(&doc, doc.plan_text_edit(text, "Yes & no".into()).unwrap());
        let mut request = Sync { instance_id: Some(id), code: caller.into(), ..Default::default() };
        assert!(doc.preview_component_sync(&request).unwrap_err().contains("includeSlots"));
        request.include_slots = true;
        let mut patch = doc.preview_component_sync(&request).unwrap();
        let file = &mut patch.files[0];
        assert_eq!(file.edits.len(), 1);
        assert_eq!(file.edits[0].before, "<b>Original</b>");
        let updated = file.apply(caller).unwrap();
        assert!(updated.contains("Yes & no") && updated.ends_with("</Panel><i>Outside</i></main>}"));
        let after = edit(&doc, patch.confirm(&[("App.tsx".to_owned(), updated.clone())].into()).unwrap());
        request.code = updated;
        assert!(after.preview_component_sync(&request).unwrap().files.is_empty());
    }

    #[test]
    fn nested_instances_cannot_be_removed_or_linked_as_independent_call_sites() {
        let (doc, _, _) = app();
        let nested = doc.instances.values().find(|i| doc.parent_instance(i).is_some()).unwrap();
        let link = LinkUsage { instance_id: nested.id.clone(), owner: "AppWindow".into(), path: "src/app.tsx".into(), code: APP.into(), ..Default::default() };
        assert!(doc.link_usage(&link).unwrap_err().contains("enclosing"));
        let remove = Operation::InstanceDelete { id: nested.id.clone() };
        assert!(doc.apply(&Transaction::new("Remove", vec![remove])).is_err());
        let wrong_owner = Operation::InstanceSetOverride {
            instance_id: "window".into(), id: nested.root_id.clone(),
            value: Override::CustomProperties { properties: [("color".into(), Some("red".into()))].into() },
        };
        assert!(doc.apply(&Transaction::new("Misplaced", vec![wrong_owner])).is_err());
    }

    #[test]
    fn branches_merge_the_authored_props_then_recompute_shared_text_once() {
        let code = "function Label({name='My', item='order'}) {return <span>{`${name} ${item}`}</span>}";
        let (doc, _) = import(&Document::empty("s", "Orders", 0.), &source("Label", "Label.tsx", code));
        let html = doc.import_html("<Label/>", crate::html::Target::Append { parent: None }).unwrap();
        let base = edit(&doc, html.operations);
        let inst = base.instance_rooted_at(&html.roots[0]).unwrap();
        let main = edit(&base, vec![set(&inst.id, "name", PropValue::Text("Your".into()))]);
        let branch = edit(&base, vec![set(&inst.id, "item", PropValue::Text("plans".into()))]);
        let result = crate::merge::merge(&base, &main, &branch, &BTreeMap::new()).unwrap();
        assert!(result.conflicts.is_empty(), "{:?}", result.conflicts);
        assert!(result.document.node_html(&inst.root_id).contains("Your plans"));
        let branch = edit(&base, vec![set(&inst.id, "name", PropValue::Text("Shared".into()))]);
        let clash = crate::merge::merge(&base, &main, &branch, &BTreeMap::new()).unwrap();
        assert_eq!(clash.conflicts.len(), 1);
        assert_eq!(clash.conflicts[0].scope, crate::merge::Scope::Instance);
        let resolution = [(clash.conflicts[0].id.clone(), crate::merge::Side::Branch)].into();
        let chosen = crate::merge::merge(&base, &main, &branch, &resolution).unwrap();
        assert!(chosen.document.node_html(&inst.root_id).contains("Shared order"));
    }

    #[test]
    fn removing_referenced_props_or_forwarding_targets_is_atomic() {
        let (doc, _, id) = app();
        let c = &doc.components[&id];
        let props = c.props.iter().filter(|p| p.name != "title").cloned().collect();
        let tx = Transaction::new("Remove title", vec![Operation::ComponentSetProps { id, props }]);
        assert!(doc.apply(&tx).unwrap_err().to_string().contains("title"));
        let child = doc.components.values().find(|c| c.name == "WindowControls").unwrap();
        let tx = Transaction::new("Remove platform", vec![Operation::ComponentSetProps { id: child.id.clone(), props: Vec::new() }]);
        assert!(doc.apply(&tx).unwrap_err().to_string().contains("platform"));
        assert!(doc.node_html("window-root").contains("Sheet — Pricing"));
    }

    #[test]
    fn nested_jsx_slot_content_stays_linked_and_refresh_preserves_a_custom_slot() {
        let doc = Document::empty("d", "Composition", 0.);
        let (doc, _) = import(&doc, &source("BuyButton", "Button.tsx", "function BuyButton({children}) {return <button>{children}</button>}"));
        let (doc, _) = import(&doc, &source("Panel", "Panel.tsx", "function Panel({label,children}) {return <article><b>{label}</b><footer>{children}</footer></article>}"));
        let mut campaign = source("Campaign", "Campaign.tsx", r#"function Campaign({title="Launch"}) {
            return <div><Panel label={title} style={{padding:8}}><i>New</i><BuyButton>Buy</BuyButton></Panel></div>
        }"#);
        let (defined, id) = import(&doc, &campaign);
        let html = defined.import_html("<Campaign title=\"Today\"/><Campaign title=\"Soon\"/>", crate::html::Target::Append { parent: None }).unwrap();
        let doc = edit(&defined, html.operations);
        let index = doc.index();
        let [first, second] = html.roots.as_slice() else { panic!("two uses") };
        let panel = &index.children(first)[0];
        let nested = doc.instance_rooted_at(panel).unwrap();
        let slot = &index.children(panel)[1];
        let button = &index.children(slot)[1];
        assert!(doc.instance_rooted_at(button).is_some());
        assert!(doc.node_html(first).contains("Today") && doc.node_html(first).contains("Buy"));
        assert_eq!(doc.element(panel).unwrap().styles["padding"], "8px");
        assert!(doc.import_component(&campaign).unwrap().operations.is_empty());
        let tsx = doc.to_react(None, Styling::Inline, Lang::Tsx).unwrap();
        assert!(tsx.contains("<Panel label={title}") && tsx.contains("<BuyButton>") && !tsx.contains("$parts"), "{tsx}");
        let text = &index.children(button)[0];
        let custom = edit(&doc, doc.plan_text_edit(text, "Subscribe".into()).unwrap());
        assert!(custom.node_html(first).contains("Subscribe") && custom.node_html(second).contains("Buy"));
        campaign.base_revision = Some(digest(&campaign.code));
        campaign.code = campaign.code.replace("Buy</", "Join</").replace("padding:8", "padding:12");
        let plan = custom.import_component(&campaign).unwrap();
        assert_eq!(plan.component_id, id);
        let refreshed = custom.apply(&Transaction::new("Refresh nested", plan.operations)).unwrap();
        let after = &refreshed.document;
        assert!(after.node_html(first).contains("Subscribe") && after.node_html(second).contains("Join"));
        assert_eq!(after.element(panel).unwrap().styles["padding"], "12px");
        assert_eq!(after.instance_rooted_at(panel).unwrap().id, nested.id);
        assert!(after.import_component(&campaign).unwrap().operations.is_empty());
        let reset = edit(after, after.reset_slot(&nested.id, "children").unwrap());
        assert!(reset.node_html(first).contains("Join"));
        assert_eq!(edit(after, refreshed.inverse.operations), custom);
    }

    #[test]
    fn adding_a_nested_call_with_children_updates_existing_uses_and_undo_restores_them() {
        let (doc, _) = import(&Document::empty("d", "Cards", 0.), &source("Box", "Box.tsx", "function Box({children}) {return <aside>{children}</aside>}"));
        let mut owner = source("Owner", "Owner.tsx", "function Owner(){return <main/>}");
        let (doc, _) = import(&doc, &owner);
        let html = doc.import_html("<Owner/><Owner/>", crate::html::Target::Append {parent:None}).unwrap();
        let doc = edit(&doc, html.operations);
        owner.base_revision = Some(digest(&owner.code));
        owner.code = "function Owner(){return <main><Box><b>Now</b></Box></main>}".into();
        let imported = doc.apply(&Transaction::new("Compose", doc.import_component(&owner).unwrap().operations)).unwrap();
        for id in html.roots {
            assert!(imported.document.node_html(&id).contains("Now"));
            assert!(imported.document.instance_rooted_at(&imported.document.index().children(&id)[0]).is_some());
        }
        let undo = imported.document.apply(&imported.inverse).unwrap();
        assert_eq!(undo.document, doc);
        let redo = undo.document.apply(&undo.inverse).unwrap();
        assert_eq!(redo.document, imported.document);
        assert_eq!(edit(&redo.document, redo.inverse.operations), doc);
    }

    #[test]
    fn conditional_styles_and_custom_properties_stay_typed_in_tsx() {
        let code = "function Token({open=false}){return <div style={{'--ink':'tomato', color:'var(--ink)', padding:open?8:undefined}}/>}";
        let (doc, id) = import(&Document::empty("d", "Tokens", 0.), &source("Token", "Token.tsx", code));
        let typed = doc.component_jsx(&id, Lang::Tsx).unwrap();
        assert!(typed.contains("open ? 8 : undefined") && typed.contains("as React.CSSProperties"));
        let js = doc.component_jsx(&id, Lang::Jsx).unwrap();
        assert!(!js.contains("as React.CSSProperties"));
        let fresh = Document::empty("d", "Import", 0.);
        assert!(fresh.import_component(&source("Token", "Token.tsx", &typed)).is_ok(), "{typed}");
    }

    #[test]
    fn a_root_slot_can_take_a_linked_child_and_undo_the_insertion() {
        let (doc, _) = import(&Document::empty("s", "Root slot", 0.), &source("Panel", "Panel.tsx", "function Panel({children}){return <article>{children}</article>}"));
        let (doc, _) = import(&doc, &source("Tag", "Tag.tsx", "function Tag({title}){return <b>{title}</b>}"));
        let html = doc.import_html("<Panel><Tag title=\"Active\"/></Panel>", crate::html::Target::Append { parent: None }).unwrap();
        assert!(html.warnings.is_empty(), "{:?}", html.warnings);
        let applied = doc.apply(&Transaction::new("Root slot", html.operations)).unwrap();
        let outer = &html.roots[0];
        let index = applied.document.index();
        let child = &index.children(outer)[0];
        assert!(applied.document.instance_rooted_at(child).is_some());
        assert!(applied.document.node_html(outer).contains("Active"));
        assert_eq!(edit(&applied.document, applied.inverse.operations), doc);
    }

    #[test]
    fn inactive_parts_stay_hidden_until_their_condition_is_true() {
        let (doc, _) = import(&Document::empty("s", "Conditional", 0.), &source("Details", "Details.tsx",
            "function Details({open=false}){return <section>{open && <aside>Info</aside>}</section>}"));
        let plan = doc.import_html("<Details/>", crate::html::Target::Append { parent: None }).unwrap();
        let doc = edit(&doc, plan.operations);
        let instance = doc.instance_rooted_at(&plan.roots[0]).unwrap();
        let part = doc.index().children(&instance.root_id)[0].clone();
        let hidden = edit(&doc, vec![Operation::InstanceSetOverride {
            instance_id: instance.id.clone(), id: part.clone(),
            value: Override::CustomProperties { properties: [("display".into(), Some("flex".into()))].into() },
        }]);
        assert_eq!(hidden.element(&part).unwrap().styles["display"], "none");
        let shown = edit(&hidden, vec![set(&instance.id, "open", PropValue::Bool(true))]);
        assert_eq!(shown.element(&part).unwrap().styles["display"], "flex");
    }

    #[test]
    fn shared_style_edits_touch_one_value_and_never_replace_a_computed_field() {
        let code = "function Card({active=true}) { return <div style={{ padding: 10, /* Keep */ color: active ? 'red' : 'gray', opacity: .7 }} /> }";
        let (doc, cid) = import(&Document::empty("d", "Changes", 0.), &source("Card", "Card.tsx", code));
        let sync_style = |property: &str, value: &str| {
            let id = doc.components[&cid].template_root_ids[0].clone();
            let changed = edit(&doc, vec![Operation::NodePatch {
                id, patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles: [(property.into(), Some(value.into()))].into() },
            }]);
            changed.preview_component_sync(&Sync { scope: Scope::Component, component_id: Some(cid.clone()), code: code.into(), ..Default::default() })
        };
        let mut preview = sync_style("padding", "22px").unwrap();
        assert_eq!(preview.files[0].edits.len(), 1);
        assert_eq!(preview.files[0].edits[0].before, "10");
        assert_eq!(preview.files[0].apply(code).unwrap(), code.replace("10", "\"22px\""));
        assert!(sync_style("color", "blue").unwrap_err().contains("computed"));
        let mut preview = sync_style("border-radius", "8px").unwrap();
        assert!(preview.files[0].apply(code).unwrap().contains("padding: 10, /* Keep */ color: active ? 'red' : 'gray', opacity: .7"));
    }

    #[test]
    fn variants_work_on_no_arg_functions_and_extend_an_inline_union() {
        for definition in [
            "function Tag() {return <b>Tag</b>}",
            "function Tag({variant='list'}:{variant?:'list'|'row'}) {return <b>Tag</b>}",
        ] {
            let code = format!("{definition}\nfunction List(){{return <Tag/>}}");
            let (doc, cid) = import(&Document::empty("d", "Tags", 0.), &source("Tag", "Tag.tsx", &code));
            let parsed = doc.import_html("<Tag style=\"color:purple\"/><Tag/>", crate::html::Target::Append {parent:None}).unwrap();
            let doc = edit(&doc, parsed.operations);
            let iid = doc.instance_rooted_at(&parsed.roots[0]).unwrap().id.clone();
            let doc = edit(&doc, doc.link_usage(&LinkUsage {
                instance_id: iid.clone(), path: "Tag.tsx".into(), owner: "List".into(), code: code.clone(), ..Default::default()
            }).unwrap());
            let request = Sync { scope: Scope::Variant, code: code.clone(), instance_id: Some(iid.clone()), variant_value: Some("tile".into()), ..Default::default() };
            let mut plan = doc.preview_component_sync(&request).unwrap();
            assert_eq!(plan.files.len(), 1);
            let next = plan.files[0].apply(&code).unwrap();
            assert!(next.contains("<Tag variant=\"tile\"/>"), "{next}");
            let after = edit(&doc, plan.confirm(&[("Tag.tsx".into(), next)].into()).unwrap());
            assert!(matches!(&after.components[&cid].prop("variant").unwrap().kind, PropKind::Variant { options, .. } if options.contains(&"tile".into())));
            assert_eq!(after.element(&parsed.roots[0]).unwrap().styles["color"], "purple");
            assert!(!after.element(&parsed.roots[1]).unwrap().styles.contains_key("color"));
        }
    }

    #[test]
    fn the_real_app_window_title_sync_changes_exactly_one_attribute() {
        let (doc, _, component) = app();
        let linked = edit(&doc, doc.link_usage(&LinkUsage {
            instance_id: "window".into(), path: "src/app.tsx".into(), owner: "PlatformWindow".into(), code: APP.into(), ..Default::default()
        }).unwrap());
        let changed = edit(&linked, vec![set("window", "title", PropValue::Text("Account settings".into()))]);
        let mut request = Sync { instance_id: Some("window".into()), code: APP.into(), ..Default::default() };
        let mut plan = changed.preview_component_sync(&request).unwrap();
        assert_eq!(plan.files.len(), 1);
        assert_eq!(plan.files[0].edits.len(), 1);
        let next = plan.files[0].apply(APP).unwrap();
        assert_eq!(next, APP.replacen("title=\"Sheet — Pricing\"", "title=\"Account settings\"", 1));
        assert!(changed.preview_component_sync(&request).unwrap().confirm(&BTreeMap::new()).is_err());
        let accepted = edit(&changed, plan.confirm(&[("src/app.tsx".into(), next.clone())].into()).unwrap());
        assert_eq!(accepted.components[&component].source().unwrap().revision, digest(&next));
        assert_eq!(accepted.instances["window"].source.as_ref().unwrap().revision, digest(&next));
        assert!(accepted.preview_component_sync(&request).unwrap_err().contains("changed"));
        request.code = next;
        assert!(accepted.preview_component_sync(&request).unwrap().files.is_empty());
        let changed = edit(&accepted, vec![set("window", "platform", PropValue::Text("Windows".into()))]);
        assert!(changed.preview_component_sync(&request).unwrap_err().contains("dynamic"));
    }

    #[test]
    fn aria_and_data_props_renamed_in_the_signature_import_render_and_export() {
        let def = r#"export function Badge({ children, className = "badge", 'aria-label': ariaLabel, "data-testid": testId = "badge" }: { children?: ReactNode; className?: string; 'aria-label'?: string; "data-testid"?: string }) {
            return <span className={className} aria-label={ariaLabel} data-testid={testId}>{children}</span>
        }"#;
        let (doc, id) = import(&Document::empty("d", "Badges", 0.), &source("Badge", "Badge.tsx", def));
        let names: Vec<_> = doc.components[&id].props.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["children", "className", "aria-label", "data-testid"]);
        let doc = edit(&doc, vec![Operation::InstanceCreate {
            id: Some("one".into()), root_id: Some("root-one".into()), parent_id: None, component_id: id.clone(), order: 1.,
            props: [("aria-label".into(), PropValue::Text("Unread".into()))].into(), slots: Default::default(),
        }]);
        let root = doc.element("root-one").unwrap();
        assert_eq!(root.attributes["aria-label"], "Unread");
        assert_eq!(root.attributes["data-testid"], "badge");
        let tsx = doc.to_react(None, Styling::Inline, Lang::Tsx).unwrap();
        assert!(tsx.contains(r#""aria-label"?: string;"#) && tsx.contains(r#""aria-label": ariaLabel"#), "{tsx}");
        assert!(tsx.contains(r#""data-testid": dataTestid = "badge""#) && tsx.contains("aria-label={ariaLabel}"), "{tsx}");
        assert!(tsx.contains(r#"<Badge aria-label="Unread" "#), "{tsx}");
        let caller = r#"function Inbox(){ return <Badge aria-label="New" /> }"#;
        let (doc, _) = import(&doc, &source("Inbox", "Inbox.tsx", caller));
        assert!(doc.instances.values().any(|i| i.props.get("aria-label") == Some(&PropValue::Text("New".into()))));
        let clash = r#"export function Tag({ ariaLabel, 'aria-label': label }: { ariaLabel?: string; 'aria-label'?: string }) { return <i aria-label={label}>{ariaLabel}</i> }"#;
        assert!(Document::empty("d", "Tags", 0.).import_component(&source("Tag", "Tag.tsx", clash)).unwrap_err().contains("local name"));
        let clash = r#"export function Tag({ 'data-a1': a, 'data-a-1': b }: { 'data-a1'?: string; 'data-a-1'?: string }) { return <i data-a1={a} data-a-1={b} /> }"#;
        assert!(Document::empty("d", "Tags", 0.).import_component(&source("Tag", "Tag.tsx", clash)).unwrap_err().contains("local name"));
    }

    #[test]
    fn variant_sync_writes_renamed_props_through_their_source_locals() {
        let def = r#"export function Card({ title: heading = "A", subtitle: title = "B" }: { title?: string; subtitle?: string }) { return <section title={heading}>{title}</section> }"#;
        let caller = r#"function Planner(){ return <Card key="one" /> }"#;
        let (doc, id) = import(&Document::empty("d", "Plants", 0.), &source("Card", "Card.tsx", def));
        let doc = edit(&doc, vec![Operation::InstanceCreate {
            id: Some("one".into()), root_id: Some("root-one".into()), parent_id: None,
            component_id: id.clone(), order: 1., props: Default::default(), slots: Default::default(),
        }]);
        let link = LinkUsage { instance_id: "one".into(), path: "Planner.tsx".into(), owner: "Planner".into(), code: caller.into(), key: Some("one".into()), ..Default::default() };
        let doc = edit(&doc, doc.link_usage(&link).unwrap());
        let doc = edit(&doc, vec![Operation::InstanceSetOverride {
            instance_id: "one".into(), id: "root-one".into(), value: Override::Attributes {
                attributes: [("title".into(), Some("X".into()))].into(), properties: Default::default(),
            },
        }]);
        let request = Sync { scope: Scope::Variant, instance_id: Some("one".into()), code: def.into(),
            usage_code: Some(caller.into()), variant_value: Some("tile".into()), ..Default::default() };
        let mut plan = doc.preview_component_sync(&request).unwrap();
        let new_def = plan.files[0].apply(def).unwrap();
        assert!(new_def.contains(r#"title={variant === "tile" ? "X" : heading}"#), "{new_def}");
        assert!(new_def.contains("{title}</section>"), "{new_def}");

        let clash = Sync { variant_name: Some("heading".into()), ..request };
        assert!(doc.preview_component_sync(&clash).unwrap_err().contains("renamed prop"));
    }

    #[test]
    fn extract_a_variant_to_its_definition_and_only_the_linked_key() {
        let def = r#"export function Card({ title }: { title: string }) { return <section style={{padding: 10}}>{title}</section> }"#;
        let caller = r#"function Planner(){ return <><Card key="one" title="Mint"/><Card key="two" title="Basil"/></> }"#;
        let (doc, id) = import(&Document::empty("d", "Plants", 0.), &source("Card", "Card.tsx", def));
        let mut doc = edit(&doc, ["one", "two"].into_iter().map(|name| Operation::InstanceCreate {
            id: Some(name.into()), root_id: Some(format!("root-{name}")), parent_id: None,
            component_id: id.clone(), order: 1., props: Default::default(), slots: Default::default(),
        }).collect());
        let mut link = LinkUsage { instance_id: "one".into(), path: "Planner.tsx".into(), owner: "Planner".into(), code: caller.into(), ..Default::default() };
        assert!(doc.link_usage(&link).unwrap_err().contains("Ambiguous"));
        link.key = Some("one".into());
        doc = edit(&doc, doc.link_usage(&link).unwrap());
        assert_eq!(doc.instances["one"].props["title"], PropValue::Text("Mint".into()));
        doc = edit(&doc, vec![Operation::InstanceSetOverride {
            instance_id: "one".into(), id: "root-one".into(), value: Override::CustomProperties { properties: [
                ("padding".into(), Some("20px".into())), ("left".into(), Some("45px".into())),
            ].into() },
        }]);
        let request = Sync { scope: Scope::Variant, instance_id: Some("one".into()), code: def.into(),
            usage_code: Some(caller.into()), variant_value: Some("tile".into()), ..Default::default() };
        let mut plan = doc.preview_component_sync(&request).unwrap();
        assert_eq!(plan.files.len(), 2);
        let new_def = plan.files[0].apply(def).unwrap();
        let new_call = plan.files[1].apply(caller).unwrap();
        assert!(new_def.contains("variant === \"tile\"") && !new_def.contains("45px"), "{new_def}");
        assert_eq!(new_call, caller.replace("title=\"Mint\"", "title=\"Mint\" variant=\"tile\""));
        let accepted = doc.apply(&Transaction::new("Confirm patch", plan.confirm(&[("Card.tsx".into(), new_def), ("Planner.tsx".into(), new_call)].into()).unwrap())).unwrap();
        let one = accepted.document.element("root-one").unwrap();
        assert_eq!(one.styles["padding"], "20px");
        assert_eq!(one.styles["left"], "45px");
        assert_eq!(accepted.document.element("root-two").unwrap().styles["padding"], "10px");
        assert_eq!(accepted.document.instances["one"].props["variant"], PropValue::Text("tile".into()));
        assert_eq!(edit(&accepted.document, accepted.inverse.operations), doc);
    }
}

#[test]
fn layer_moves_nest_reorder_and_refuse_cycles() {
    use crate::pages::DropZone;
    let doc = sample();
    // `a` into its own child `b` would be a cycle; onto itself too.
    assert_eq!(doc.plan_layer_move("a", Some(("b", DropZone::Inside)), &None), None);
    let cycle = Operation::NodeMove { id: "a".into(), parent_id: Some("b".into()), order: 1.0 };
    assert!(matches!(doc.apply(&Transaction::new("Cycle", vec![cycle])), Err(ApplyError::BadParent { .. })));
    assert_eq!(doc.plan_layer_move("a", Some(("a", DropZone::After)), &None), None);
    // `b` before `a` lands at the top level, ordered ahead of it.
    let (parent, order) = doc.plan_layer_move("b", Some(("a", DropZone::Before)), &None).expect("before");
    assert_eq!(parent, None);
    assert!(order < 1.0);
    // `b` dropped on empty space goes to the end of the page.
    let (parent, order) = doc.plan_layer_move("b", None, &None).expect("top level");
    assert_eq!(parent, None);
    assert!(order > 1.0);
    // Text cannot hold children.
    assert_eq!(doc.plan_layer_move("a", Some(("t", DropZone::Inside)), &None), None);
    let tx = Transaction::new("Move layer", vec![Operation::NodeMove { id: "b".into(), parent_id: parent, order }]);
    let moved = doc.apply(&tx).expect("move applies").document;
    assert_eq!(moved.ordered_roots(), vec!["a".to_owned(), "b".to_owned()]);
}

mod variables {
    use super::*;
    use crate::variables::{VariableError, rename_references};
    use crate::{Component, Override};
    use std::collections::BTreeMap;

    fn apply(doc: &Document, ops: Vec<Operation>) -> (Document, crate::Transaction) {
        match doc.apply(&Transaction::new("vars", ops)) {
            Ok(r) => (r.document, r.inverse),
            Err(e) => panic!("{e}"),
        }
    }
    fn set(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned))).collect()
    }

    #[test]
    fn modes_override_existing_variables_after_root_and_stay_out_of_the_base() {
        let base = sample();
        assert!(matches!(base.variable_ops(&set(&[("ink", Some("red; color: blue"))])), Err(VariableError::BadValue { .. })));
        let (doc, undo) = apply(&base, base.variable_ops(&set(&[("bg", Some("#fff")), ("text", Some("#111"))])).expect("define variables"));
        assert!(apply(&doc, undo.operations).0.stylesheets.is_empty());
        assert_eq!(doc.mode_variable_ops("dark", &set(&[("nope", Some("#000"))])), Err(VariableError::Missing { name: "nope".into() }));
        let (dark, inverse) = apply(&doc, doc.mode_variable_ops("dark", &set(&[("bg", Some("#000"))])).unwrap_or_default());
        assert_eq!(dark.modes(), vec!["dark".to_owned()]);
        assert_eq!(dark.mode_variables("dark").get("bg").map(String::as_str), Some("#000"));
        assert_eq!(dark.variables().get("bg").map(String::as_str), Some("#fff"), "the mode does not leak into the base");
        let sheet = dark.ordered_stylesheets()[0];
        let selectors: Vec<&str> = sheet.ordered_rules().iter().map(|r| r.selector.as_str()).collect();
        assert_eq!(selectors, vec![":root", "[data-theme=\"dark\"]"]);

        // Base edits stay on :root; a second mode value patches the same rule.
        let (dark, _) = apply(&dark, dark.variable_ops(&set(&[("bg", Some("#fafafa"))])).unwrap_or_default());
        let (dark, _) = apply(&dark, dark.mode_variable_ops("dark", &set(&[("text", Some("#eee"))])).unwrap_or_default());
        assert_eq!((dark.variables()["bg"].as_str(), dark.mode_variables("dark").len()), ("#fafafa", 2));
        let (dark, _) = apply(&dark, dark.mode_variable_ops("dark", &set(&[("text", None)])).unwrap_or_default());
        assert_eq!(dark.mode_variables("dark").len(), 1);

        let (gone, _) = apply(&dark, dark.delete_mode_ops("dark").unwrap_or_default());
        assert!(gone.modes().is_empty() && gone.variables().len() == 2);
        assert_eq!(gone.delete_mode_ops("dark"), Err(VariableError::MissingMode { mode: "dark".into() }));
        let (back, _) = apply(&dark, inverse.operations);
        assert!(back.modes().is_empty());
    }

    #[test]
    fn renaming_moves_the_declaration_and_every_reference() {
        let doc = sample();
        let (doc, _) = apply(&doc, doc.variable_ops(&set(&[("ink", Some("#111")), ("ink-2", Some("#222")), ("text", Some("var(--ink)"))])).unwrap_or_default());
        let mut styles = crate::PropsPatch::new();
        styles.insert("color".into(), Some("var(--ink, black)".to_owned()));
        styles.insert("border-color".into(), Some("var(--ink-2)".to_owned()));
        let (doc, _) = apply(&doc, vec![Operation::NodePatch { id: "a".into(), patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles } }]);
        let (renamed, inverse) = apply(&doc, doc.rename_variable_ops("ink", "fg").unwrap_or_default());
        let vars = renamed.variables();
        assert_eq!((vars.get("fg").map(String::as_str), vars.get("ink")), (Some("#111"), None));
        assert_eq!(vars.get("text").map(String::as_str), Some("var(--fg)"));
        let a = renamed.element("a").map(|e| e.styles.clone()).unwrap_or_default();
        assert_eq!(a.get("color").map(String::as_str), Some("var(--fg, black)"));
        assert_eq!(a.get("border-color").map(String::as_str), Some("var(--ink-2)"), "another variable is untouched");
        let (back, _) = apply(&renamed, inverse.operations);
        assert_eq!(back.variables(), doc.variables());
        assert_eq!(doc.rename_variable_ops("ink", "ink-2"), Err(VariableError::Exists { name: "ink-2".into() }));
        assert_eq!(rename_references("calc(var(--ink) + var(--inkwell))", "ink", "fg").as_deref(), Some("calc(var(--fg) + var(--inkwell))"));
    }

    fn el(id: &str, parent: Option<&str>, tag: &str, styles: &[(&str, &str)]) -> Node {
        Node::Element(ElementNode {
            id: id.into(), parent_id: parent.map(Into::into), order: 1., namespace: Namespace::Html, tag: tag.into(),
            attributes: Default::default(), styles: styles.iter().map(|(k, v)| ((*k).into(), (*v).to_owned())).collect(),
        })
    }
    fn define(id: &str, template: Vec<Node>) -> Operation {
        let component = Component {
            id: id.into(), name: id.into(), template_root_ids: vec![template[0].id().into()], stylesheet_id: None,
            description: None, props: Vec::new(), program: None,
        };
        Operation::ComponentDefine { component, template, stylesheet: None }
    }
    fn place(id: &str, root: &str, component: &str, parent: &str) -> Operation {
        Operation::InstanceCreate {
            id: Some(id.into()), root_id: Some(root.into()), component_id: component.into(), parent_id: Some(parent.into()),
            order: 1., props: Default::default(), slots: Default::default(),
        }
    }
    fn restyle(instance: &str, id: &str, properties: &[(&str, Option<&str>)]) -> Operation {
        Operation::InstanceSetOverride { instance_id: instance.into(), id: id.into(), value: Override::CustomProperties { properties: set(properties) } }
    }
    fn styles(doc: &Document, id: &str) -> BTreeMap<String, String> {
        doc.element(id).map(|e| e.styles.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()).unwrap_or_default()
    }
    fn pairs(of: &[(&str, &str)]) -> BTreeMap<String, String> {
        of.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }
    /// `--ink: #111` and `--ink-2: #222`, and a `button` component (`btn` holding `label`, both drawn in `--ink`).
    fn inked() -> Document {
        let doc = sample();
        let mut ops = doc.variable_ops(&set(&[("ink", Some("#111")), ("ink-2", Some("#222"))])).expect("declare variables");
        ops.push(define("button", vec![
            el("btn", None, "button", &[("color", "var(--ink)"), ("--ink", "navy")]),
            el("label", Some("btn"), "span", &[("color", "var(--ink)")]),
        ]));
        apply(&doc, ops).0
    }
    /// Renames `--ink` to `--fg`, checking that undo and redo reproduce both documents whole.
    fn rename(doc: &Document) -> Document {
        let (renamed, inverse) = apply(doc, doc.rename_variable_ops("ink", "fg").expect("rename"));
        let (undone, redo) = apply(&renamed, inverse.operations);
        assert_eq!(undone, *doc, "undo restores the overrides and the live layers");
        assert_eq!(apply(&undone, redo.operations).0, renamed);
        renamed
    }

    #[test]
    fn renaming_reaches_instance_overrides_and_keeps_their_other_entries() {
        let (doc, _) = apply(&inked(), vec![
            place("i2", "r2", "button", "a"),
            place("i1", "r1", "button", "a"),
            place("i3", "r3", "button", "a"),
            restyle("i1", "r1", &[
                ("--ink", Some("#fff")), ("background", Some("var(--ink, black)")), ("border-color", Some("var(--ink-2)")),
                ("padding", Some("4px")), ("color", None),
            ]),
            Operation::InstanceSetOverride { instance_id: "i1".into(), id: "r1-label".into(), value: Override::Attributes {
                attributes: set(&[("title", Some("var(--ink)")), ("hidden", None)]),
                properties: set(&[("color", Some("color-mix(in srgb, var(--ink), var(--ink-2))")), ("font-size", Some("12px"))]),
            } },
            restyle("i2", "r2", &[("outline", Some("1px solid var(--ink)"))]),
            restyle("i3", "r3", &[("border-color", Some("var(--ink-2)"))]),
        ]);
        let ops = doc.rename_variable_ops("ink", "fg").expect("rename");
        let touched: Vec<_> = ops.iter().filter_map(|op| match op {
            Operation::InstanceSetOverride { instance_id, id, .. } => Some((instance_id.as_str(), id.as_str())),
            _ => None,
        }).collect();
        assert_eq!(touched, [("i1", "r1"), ("i1", "r1-label"), ("i2", "r2")], "only overrides naming --ink change, in id order");

        let renamed = rename(&doc);
        assert_eq!(renamed.instances["i1"].overrides["r1"], Override::CustomProperties { properties: set(&[
            ("--fg", Some("#fff")), ("background", Some("var(--fg, black)")), ("border-color", Some("var(--ink-2)")),
            ("padding", Some("4px")), ("color", None),
        ]) });
        assert_eq!(renamed.instances["i1"].overrides["r1-label"], Override::Attributes {
            attributes: set(&[("title", Some("var(--ink)")), ("hidden", None)]),
            properties: set(&[("color", Some("color-mix(in srgb, var(--fg), var(--ink-2))")), ("font-size", Some("12px"))]),
        });
        assert_eq!(renamed.instances["i3"], doc.instances["i3"]);
        assert_eq!(styles(&renamed, "r1"), pairs(&[
            ("--fg", "#fff"), ("background", "var(--fg, black)"), ("border-color", "var(--ink-2)"), ("padding", "4px"),
        ]));
        assert_eq!(styles(&renamed, "r1-label"), pairs(&[("color", "color-mix(in srgb, var(--fg), var(--ink-2))"), ("font-size", "12px")]));
        assert_eq!(styles(&renamed, "r2"), pairs(&[("--fg", "navy"), ("color", "var(--fg)"), ("outline", "1px solid var(--fg)")]));
        assert_eq!(styles(&renamed, "btn"), pairs(&[("--fg", "navy"), ("color", "var(--fg)")]), "the template is an ordinary layer");
    }

    #[test]
    fn renaming_reaches_instances_nested_in_a_template_and_in_its_copies() {
        let (doc, _) = apply(&inked(), vec![
            define("card", vec![el("ct", None, "section", &[])]),
            place("nested", "slot", "button", "ct"),
            restyle("nested", "slot", &[("background", Some("var(--ink)"))]),
            place("outer", "r", "card", "a"),
        ]);
        let copy = doc.instances.values().find(|i| doc.parent_instance(i).is_some_and(|p| p.id == "outer")).expect("live copy").clone();
        let (doc, _) = apply(&doc, vec![restyle(&copy.id, &copy.root_id, &[("outline-color", Some("var(--ink)")), ("--ink", None)])]);
        assert_eq!(styles(&doc, &copy.root_id), pairs(&[("background", "var(--ink)"), ("color", "var(--ink)"), ("outline-color", "var(--ink)")]));

        let renamed = rename(&doc);
        assert_eq!(styles(&renamed, "slot"), pairs(&[("--fg", "navy"), ("background", "var(--fg)"), ("color", "var(--fg)")]));
        assert_eq!(renamed.instances[&copy.id].overrides[&copy.root_id], Override::CustomProperties {
            properties: set(&[("outline-color", Some("var(--fg)")), ("--fg", None)]),
        }, "removing the template's own value still removes it under the new name");
        assert_eq!(styles(&renamed, &copy.root_id), pairs(&[("background", "var(--fg)"), ("color", "var(--fg)"), ("outline-color", "var(--fg)")]));
    }

    #[test]
    fn renaming_never_overwrites_a_value_a_layer_already_holds() {
        let exists = Err(VariableError::Exists { name: "fg".into() });
        let (doc, _) = apply(&inked(), vec![place("i1", "r1", "button", "a")]);
        // The template sets `--ink` and the instance sets `--fg`: the live layer has both.
        let (both, _) = apply(&doc, vec![restyle("i1", "r1", &[("--fg", Some("gold"))])]);
        assert_eq!(both.rename_variable_ops("ink", "fg"), exists);
        let (plain, _) = apply(&doc, vec![Operation::NodeInsert { node: el("p", Some("a"), "p", &[("--ink", "red"), ("--fg", "gold")]) }]);
        assert_eq!(plain.rename_variable_ops("ink", "fg"), exists);
        // Here the instance drops the template's `--ink`, so `--fg` is its only value.
        let (one, _) = apply(&doc, vec![restyle("i1", "r1", &[("--ink", None), ("--fg", Some("gold"))])]);
        assert_eq!(styles(&rename(&one), "r1"), pairs(&[("--fg", "gold"), ("color", "var(--fg)")]));
    }

    #[test]
    fn renaming_reaches_svg_paint_in_layers_and_overrides_but_not_labels() {
        let mut path = ElementNode {
            id: "path".into(), parent_id: Some("icon".into()), order: 1., namespace: Namespace::Svg, tag: "path".into(),
            attributes: Default::default(), styles: Default::default(),
        };
        let painted = ["fill", "stroke", "stroke-linejoin", "stroke-miterlimit", "vector-effect", "stop-color", "stop-opacity"];
        let labels = ["aria-label", "data-name", "title", "href"];
        for key in painted.into_iter().chain(labels) {
            path.attributes.insert(key.into(), "var(--ink)".into());
        }
        let icon = Node::Element(ElementNode { id: "icon".into(), parent_id: None, tag: "svg".into(), attributes: Default::default(), ..path.clone() });
        let (doc, _) = apply(&inked(), vec![
            define("icon", vec![icon, Node::Element(path)]),
            place("i1", "r1", "icon", "a"),
            Operation::InstanceSetOverride { instance_id: "i1".into(), id: "r1-path".into(), value: Override::Attributes {
                attributes: set(&[
                    ("fill", Some("var( --ink, red)")),
                    ("stop-color", Some("var(--ink, blue)")),
                    ("aria-label", Some("The var(--ink) token")),
                    ("title", Some("Use var(--ink)")),
                    ("href", Some("https://example.com/var(--ink)")),
                ]),
                properties: Default::default(),
            } },
        ]);
        let renamed = rename(&doc);
        let attributes = |id: &str| -> BTreeMap<String, String> {
            renamed.element(id).map(|e| e.attributes.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()).unwrap_or_default()
        };
        let mut want: BTreeMap<String, String> = painted.map(|key| (key.to_owned(), "var(--fg)".to_owned())).into();
        want.extend(labels.map(|key| (key.to_owned(), "var(--ink)".to_owned())));
        assert_eq!(attributes("path"), want);
        want.extend(pairs(&[
            ("fill", "var( --fg, red)"), ("stop-color", "var(--fg, blue)"),
            ("aria-label", "The var(--ink) token"),
            ("title", "Use var(--ink)"), ("href", "https://example.com/var(--ink)"),
        ]));
        assert_eq!(attributes("r1-path"), want);
    }

    #[test]
    fn renaming_reaches_the_computed_styles_of_a_code_component() {
        let doc = inked();
        let input = crate::jsx::Import {
            symbol: "Tag".into(), path: Some("src/Tag.tsx".into()),
            code: r#"function Tag({ label = 'x', on = true, size = 1, tone = 'var(--ink)' }) {
              return <div title={on ? 'var(--ink)' : 'off'} style={{
                '--ink': on ? 'gold' : undefined,
                color: on ? 'var(--ink)' : 'gray',
                border: `${size}px solid var(--ink)`,
                outlineColor: tone === 'var(--ink)' ? 'var(--ink-2)' : 'red',
                backgroundColor: `var(--ink${on ? '-2' : ''})`,
              }}>{label}</div>
            }"#.into(),
            ..Default::default()
        };
        let plan = doc.import_component(&input).expect("compile");
        let label = [("label".to_owned(), Some(crate::PropValue::Text("var(--ink)".into())))].into();
        let (doc, _) = apply(&apply(&doc, plan.operations).0, vec![
            place("i1", "r1", &plan.component_id, "a"),
            Operation::InstanceSetProps { instance_id: "i1".into(), props: label },
        ]);
        let root = "r1";
        assert_eq!(styles(&doc, root), pairs(&[
            ("--ink", "gold"), ("color", "var(--ink)"), ("border", "1px solid var(--ink)"), ("outline-color", "var(--ink-2)"),
            ("background-color", "var(--ink-2)"),
        ]));
        let renamed = rename(&doc);
        assert_eq!(styles(&renamed, root), pairs(&[
            ("--fg", "gold"), ("color", "var(--fg)"), ("border", "1px solid var(--fg)"), ("outline-color", "var(--ink-2)"),
            ("background-color", "var(--ink-2)"),
        ]));
        assert_eq!(renamed.element(root).and_then(|e| e.attributes.get("title")).map(String::as_str), Some("var(--ink)"));
        assert!(texts(&renamed).contains(&"var(--ink)".to_owned()), "a prop holding copy keeps its words");

        // Collision split between static and computed styles on the same template layer is refused
        // even when the computed branch currently evaluates to undefined.
        let split = crate::jsx::Import {
            symbol: "Split".into(), path: Some("src/Split.tsx".into()),
            code: r#"function Split({ on = false }) {
              return <div style={{ '--ink': 'navy', '--fg': on ? 'gold' : undefined, color: 'var(--ink)' }}>Split</div>
            }"#.into(),
            ..Default::default()
        };
        let split_plan = doc.import_component(&split).expect("compile split");
        let (split_doc, _) = apply(&apply(&doc, split_plan.operations).0, vec![place("i2", "r2", &split_plan.component_id, "a")]);
        assert_eq!(split_doc.rename_variable_ops("ink", "fg"), Err(VariableError::Exists { name: "fg".into() }));
    }
}

#[test]
fn white_space_pre_on_non_pre_elements_keeps_newlines() {
    let blank = Document::empty("d", "Text", 0.);
    let import = |html: &str| {
        let plan = blank.import_html(html, html::Target::Append { parent: None }).expect("markup");
        blank.apply(&Transaction::new("Import", plan.operations)).expect("insert").document
    };
    let text_of = |doc: &Document| doc.nodes.values().find_map(|n| match n {
        Node::Text(t) => Some(t.text.clone()),
        _ => None,
    }).expect("a text node");
    for style in ["pre", "pre-wrap", "break-spaces", "pre !important"] {
        let doc = import(&format!("<div style='white-space:{style}'>One\nTwo</div>"));
        assert_eq!(text_of(&doc), "One\nTwo", "white-space:{style} preserves the newline");
    }
    let leading = import("<div style='white-space:pre'>\nOne</div>");
    assert_eq!(text_of(&leading), "\nOne", "a styled element keeps its leading newline");
    let pre_leading = import("<pre>\nOne</pre>");
    assert_eq!(text_of(&pre_leading), "One", "only the <pre> tag drops the newline after it");
    let reread = Document::parse(&leading.to_json()).expect("reopen");
    let reimported = import(&reread.portable_html());
    assert_eq!(text_of(&reimported), "\nOne", "re-export and re-import keep the newline");
    let doc = import("<div style='white-space:pre'><span>One\n  Two</span></div>");
    let text = doc.nodes.values().find_map(|n| match n {
        Node::Text(t) => Some(t.text.as_str()),
        _ => None,
    }).expect("a text node");
    assert_eq!(text, "One\n  Two", "white-space inherits into descendants");
    let doc = import("<div>One\nTwo</div>");
    let text = doc.nodes.values().find_map(|n| match n {
        Node::Text(t) => Some(t.text.as_str()),
        _ => None,
    }).expect("a text node");
    assert_eq!(text, "One Two", "normal white-space still collapses");
}

#[test]
fn html_limits_nesting_before_building_the_raw_tree_but_allows_wide_imports() {
    let blank = Document::empty("d", "Layers", 0.);
    let import = |html: &str| blank.import_html(html, html::Target::Append { parent: None });
    let open = "<div>".repeat(MAX_ELEMENT_DEPTH);
    let close = "</div>".repeat(MAX_ELEMENT_DEPTH);
    for extra in ["<div>", "<span/>", "<img>"] {
        let error = import(&format!("{open}{extra}{close}")).expect_err("too deep");
        assert!(error.contains("nested elements"), "{error}");
    }
    let wrappers = "<div>".repeat(MAX_ELEMENT_DEPTH - 1);
    import(&format!("{wrappers}<p>one<p>two")).expect("sibling paragraphs at the depth limit");
    let wide = "<i/>".repeat(html::MAX_IMPORT_NODES);
    assert_eq!(import(&wide).expect("siblings").node_count, html::MAX_IMPORT_NODES);
}

#[test]
fn element_depth_includes_existing_parents_and_moved_descendants() {
    let blank = Document::empty("d", "Layers", 0.);
    let html = format!("{}x{}<aside><p/></aside>", "<div>".repeat(MAX_ELEMENT_DEPTH), "</div>".repeat(MAX_ELEMENT_DEPTH));
    let plan = blank.import_html(&html, html::Target::Append { parent: None }).expect("at limit");
    let doc = blank.apply(&Transaction::new("Import", plan.operations)).expect("at limit").document;
    let doc = Document::parse(doc.to_json()).expect("reopen at limit");
    let chain = doc.descendants(&doc.index(), &plan.roots[0]);
    let last = &chain[MAX_ELEMENT_DEPTH - 2];
    let append = doc.import_html("<span/>", html::Target::Append { parent: Some(last) }).expect("plan");
    assert!(matches!(doc.apply(&Transaction::new("Append", append.operations)), Err(ApplyError::TooDeep)));

    let id = &plan.roots[1];
    let parent_id = Some(chain[MAX_ELEMENT_DEPTH - 3].clone());
    let moved = Operation::NodeMove { id: id.clone(), parent_id: parent_id.clone(), order: 1. };
    assert!(matches!(doc.apply(&Transaction::new("Move", vec![moved])), Err(ApplyError::TooDeep)));
    let mut stored = doc;
    stored.nodes.get_mut(id).expect("aside").set_place(parent_id, 1.);
    assert!(matches!(Document::parse(stored.to_json()), Err(ParseError::TooDeep)));
}

#[test]
fn repeated_html_leaves_become_ordered_independently_editable_nodes() {
    use crate::html::Target;
    let blank = Document::empty("d", "Chart", 0.);
    let target = Target::Append { parent: None };
    let import = |body: &str| {
        let plan = blank.import_html(body, target).expect("parse");
        assert!(plan.warnings.is_empty());
        blank.apply(&Transaction::new("Import", plan.operations)).expect("import")
    };
    let repeated = import("<main><i class='bar' data-sheet-repeat='height:8 12.5 5'/><b data-sheet-repeat='2'/><p>End</p></main>");
    let expanded = import("<main><i class='bar' style='height:8px'/><i class='bar' style='height:12.5px'/><i class='bar' style='height:5px'/><b/><b/><p>End</p></main>");
    let doc = &repeated.document;
    assert_eq!(doc.portable_html(), expanded.document.portable_html());
    let tree = doc.index();
    let children = tree.children(&doc.roots[0]);
    assert_eq!(children.len(), 6);
    assert_eq!(doc.element(&children[1]).expect("second bar").styles["height"], "12.5px");
    assert_ne!(children[3], children[4]);
    assert!(!doc.apply(&repeated.inverse).expect("undo").document.differs(&blank));
    let widths = import("<div><span style='color:blue;width:1px' data-sheet-repeat='width:25% 10px' /></div>");
    let full = import("<div><span style='color:blue;width:25%'/><span style='color:blue;width:10px'/></div>");
    assert_eq!(widths.document.portable_html(), full.document.portable_html());
}

#[test]
fn repeated_rows_have_the_same_operations_and_undo_as_explicit_html() {
    let blank = Document::empty("d", "Orders", 0.);
    let plan = |html| {
        seed_ids(123);
        blank.import_html(html, crate::html::Target::Append { parent: None }).expect("plan")
    };
    let repeated = plan("<main><h1>Orders</h1><article class='row {2}' data-name='{0}' data-sheet-repeat='rows:Tea &amp; Milk|3|paid;Café|4|new'><b>{0}</b><span style='width:{1}0px'>${1}</span></article><footer>End</footer></main>");
    let expanded = plan("<main><h1>Orders</h1><article class='row paid' data-name='Tea &amp; Milk'><b>Tea &amp; Milk</b><span style='width:30px'>$3</span></article><article class='row new' data-name='Café'><b>Café</b><span style='width:40px'>$4</span></article><footer>End</footer></main>");
    assert_eq!(repeated.operations, expanded.operations);
    let applied = blank.apply(&Transaction::new("Rows", repeated.operations)).expect("apply");
    let doc = &applied.document;
    let index = doc.index();
    let kids = index.children(&doc.roots[0]);
    assert_eq!(kids.len(), 4);
    assert_ne!(kids[1], kids[2]);
    let first = &index.children(&index.children(&kids[1])[0])[0];
    let edit = Transaction::new("Rename", doc.plan_text_edit(first, "Coffee".into()).expect("edit text"));
    let edited = doc.apply(&edit).expect("edit");
    assert!(edited.document.portable_html().contains("<b>Coffee</b>"));
    assert!(edited.document.portable_html().contains("<b>Café</b>"));
    assert!(!doc.apply(&applied.inverse).expect("undo").document.differs(&blank));
}

#[test]
fn repeated_row_budget_counts_imported_text_in_its_whitespace_context() {
    let doc = Document::empty("d", "Rows", 0.);
    let plan = |html: &str| doc.import_html(html, crate::html::Target::Append { parent: None });
    let data = vec!["x"; 128].join(";");
    let row = |space: &str| format!(
        "<div data-sheet-repeat='rows:{data}'>{}{space}</div>",
        format!("{space}<span>{{0}}</span>").repeat(13),
    );
    let formatted = row("\n  ");
    for markup in [row(""), formatted.clone()] {
        assert_eq!(plan(&markup).expect("128 rows").node_count, 128 * 27);
    }
    // The same whitespace really does create text nodes under a preformatted ancestor.
    for markup in [format!("<pre>{formatted}</pre>"), format!("<section style='white-space:pre-wrap'>{formatted}</section>")] {
        let error = plan(&markup).expect_err("preserved whitespace exceeds the native node limit");
        assert!(error.contains("5000 nodes"), "{error}");
    }
    let pre = "<pre data-sheet-repeat='rows:a;b'>\n<span>{0}</span>\n</pre>";
    assert_eq!(plan(pre).expect("only the first newline drops").node_count, 8);

    // Comments can split discarded whitespace into arbitrarily many raw fragments.
    let fragments = "\n<!--split-->".repeat(40);
    let group = format!("<div data-sheet-repeat='rows:{data}' data-name='{{0}}'>{fragments}</div>");
    assert_eq!(plan(&group).expect("only divs survive").node_count, 128);
    assert!(plan(&group.repeat(2)).expect_err("bounded across groups").contains("text fragments"));
}

#[test]
fn repeated_row_text_limits_count_literal_utf8_bytes_before_escaping() {
    let doc = Document::empty("d", "Rows", 0.);
    let plan = |data: &str, body: &str| doc.import_html(
        &format!("<p data-sheet-repeat='rows:{data}'>{body}</p>"),
        crate::html::Target::Append { parent: None },
    );
    for (data, body, expected) in [
        ("&".repeat(205), "{0}", "&".repeat(205)),
        ("&amp;".repeat(1024), "{0}", "&".repeat(1024)),
        ("&".repeat(1022), "&amp;{0}&amp;", "&".repeat(1024)),
        ("&".repeat(511), "{0}é{0}", format!("{}é{}", "&".repeat(511), "&".repeat(511))),
        ("&amp;".into(), "{0}copy; &amp; more", "&copy; & more".into()),
    ] {
        let rows = plan(&data, body).expect("within the literal text limit");
        let imported = doc.apply(&Transaction::new("Rows", rows.operations)).expect("apply").document;
        let index = imported.index();
        let text = &index.children(&imported.roots[0])[0];
        assert!(matches!(&imported.nodes[text], Node::Text(t) if t.text == expected));
    }
    assert!(plan(&"&".repeat(1025), "{0}").is_err());
    assert!(plan(&"&".repeat(512), "{0}x{0}").is_err());
    assert!(plan(&"é".repeat(512), "{0}x").is_err());
}

#[test]
fn repeated_row_entities_cannot_cross_cell_boundaries() {
    let doc = Document::empty("d", "Rows", 0.);
    for (cell, template, expected) in [
        ("#65", "&{0};", "&#65;"),
        ("copy", "&{0};", "&copy;"),
        ("x", "&copy;{0}", "©x"),
        ("x", "{0}&copy; &amp;copy;", "x© &copy;"),
        ("#65", "&#38;{0}; / &{0}; / {0}&amp;", "&#65; / &#65; / #65&"),
        ("x", "&#123;0&#125;{0}", "{0}x"),
    ] {
        let markup = format!("<p data-sheet-repeat='rows:{cell}' title='&amp;{{0}};'>{template}</p>");
        let rows = doc.import_html(&markup, crate::html::Target::Append { parent: None }).expect("rows");
        let imported = doc.apply(&Transaction::new("Rows", rows.operations)).expect("apply").document;
        let root = &imported.roots[0];
        assert_eq!(imported.element(root).expect("row").attributes["title"], format!("&{cell};"));
        let index = imported.index();
        let Node::Text(text) = &imported.nodes[&index.children(root)[0]] else { panic!("text") };
        assert_eq!(text.text, expected, "{template}");
    }
    // A numeric carriage return is decoded after raw line endings are normalized.
    let plan = |html| {
        seed_ids(123);
        doc.import_html(html, crate::html::Target::Append { parent: None }).expect("preformatted text")
    };
    let repeated = plan("<pre data-sheet-repeat='rows:x'>&#13;{0}\r\n&amp;&#13;</pre>");
    let explicit = plan("<pre>&#13;x\r\n&amp;&#13;</pre>");
    assert_eq!(repeated.operations, explicit.operations);
}

#[test]
fn repeated_rows_distinguish_raw_template_and_decoded_text_limits() {
    let doc = Document::empty("d", "Rows", 0.);
    let plan = |body: &str| doc.import_html(
        &format!("<p data-sheet-repeat='rows:x' data-name='{{0}}'>{body}</p>"),
        crate::html::Target::Append { parent: None },
    );
    let reference = format!("&#x{}41;", "0".repeat(26));
    assert_eq!(reference.len(), 32);
    assert!(plan(&reference.repeat(160)).is_ok());
    let raw = plan(&reference.repeat(161)).expect_err("over the raw template limit");
    assert!(raw.contains("5,120 bytes") && raw.contains("before decoding"), "{raw}");
    assert!(plan(&"a".repeat(1025)).expect_err("over the decoded limit").contains("1 KiB"));
}

#[test]
fn repeated_rows_are_bounded_and_cells_never_become_markup() {
    let doc = Document::empty("d", "Rows", 0.);
    let plan = |body: &str| doc.import_html(body, crate::html::Target::Append { parent: None });
    let html = "<ul><li data-sheet-repeat='rows:&lt;img src=x&gt;|{0};2|3' title='{1}'>{0} {1}</li></ul>";
    let imported = doc.apply(&Transaction::new("Import", plan(html).expect("plan").operations)).expect("apply").document;
    assert_eq!(imported.nodes.len(), 5);
    assert!(imported.portable_html().ends_with("><li title=\"{0}\">&lt;img src=x&gt; {0}</li><li title=\"3\">2 3</li></ul>"));
    for bad in [
        "<div data-sheet-repeat='rows:'>{0}</div>",
        "<div data-sheet-repeat='rows:a|b;c'>{0}{1}</div>",
        "<div data-sheet-repeat='rows:a|b'>{0}</div>",
        "<div data-sheet-repeat='rows:x'>{16}</div>",
        "<div data-sheet-repeat='rows:x'>{x}</div>",
        "<div data-sheet-repeat='rows:x'>{0</div>",
        "<div data-sheet-repeat='rows:x'><b id='dup'>{0}</b></div>",
        "<div data-sheet-repeat='rows:x'><b DATA-SHEET-NODE='dup'>{0}</b></div>",
        "<div data-sheet-repeat='rows:x'><a href='{0}'>go</a></div>",
        "<div data-sheet-repeat='rows:red' style='color:{0}'/>",
        "<div data-sheet-repeat='rows:1e90;nan' style='width:{0}px'/>",
        "<div data-sheet-repeat='rows:x' data-sheet-repeat='2'>{0}</div>",
        "<div data-sheet-repeat='rows:x'><i data-sheet-repeat='rows:x'>{0}</i>{0}</div>",
        "<div data-sheet-repeat='rows:x'><i data-sheet-repeat='2'/>{0}</div>",
    ] {
        assert!(plan(bad).is_err(), "{bad}");
    }
    let repeat = |data: &str| format!("<li data-sheet-repeat='rows:{data}'>{{0}}</li>");
    assert!(plan(&repeat(&vec!["x"; 129].join(";"))).is_err());
    assert!(plan(&repeat(&vec!["x"; 17].join("|"))).is_err());
    assert!(plan(&repeat(&"x".repeat(1025))).is_err());
    assert!(plan(&format!("<i data-sheet-repeat='4998'/>{}", repeat("x;y"))).is_err());
}

#[test]
fn repeated_html_never_duplicates_identity_children_or_unbounded_input() {
    let blank = Document::empty("d", "Marks", 0.);
    let target = crate::html::Target::Append { parent: None };
    for invalid in [
        "<i data-sheet-repeat='0'/>", "<span data-sheet-repeat='height:'/>",
        "<b data-sheet-repeat='width:-1'/>", "<i data-sheet-repeat='height:NaN 3'/>",
        "<div data-sheet-repeat='height:1e80'/>", "<div data-sheet-repeat='width:20vw'/>",
        "<div data-sheet-repeat='left:1 2'/>", "<div data-sheet-repeat='2' id='clash'/>",
        "<i data-sheet-repeat='2' data-sheet-repeat='3'/>", "<i data-sheet-repeat='2'>Label</i>",
        "<b data-sheet-repeat='2'><span data-sheet-repeat='2'/></b>",
        "<div data-sheet-repeat='9999999999'/>", "<i data-sheet-repeat='3000'/><b data-sheet-repeat='2001'/>",
    ] {
        assert!(blank.import_html(invalid, target).is_err(), "{invalid}");
    }
}

#[test]
fn html_frames_distinguish_a_positioning_context_from_a_canvas_location() {
    use crate::html::Target;
    let blank = Document::empty("d", "Frames", 0.);
    let append = Target::Append { parent: None };
    let first = blank.import_html("<main style='position:absolute;left:0;top:0;width:340px;height:200px'/>", append).expect("first");
    let doc = blank.apply(&Transaction::new("First", first.operations)).expect("apply").document;
    let next = doc.import_html("<div style='position:relative;width:460px'><section style='position:relative'/></div>", append).expect("next");
    let id = &next.roots[0];
    let doc = doc.apply(&Transaction::new("Next", next.operations)).expect("apply").document;
    let frame = doc.element(id).expect("frame");
    assert_eq!(frame.styles["position"], "absolute");
    assert_eq!(frame.styles["left"], crate::frames::px(340. + crate::frames::FRAME_GAP));
    let index = doc.index();
    let child = doc.element(&index.children(id)[0]).expect("nested layer");
    assert_eq!(child.styles["position"], "relative");
    assert!(!child.styles.contains_key("left"));
    let replace = doc.import_html("<article/>", Target::Replace { id }).expect("replacement");
    let after = doc.apply(&Transaction::new("Replace", replace.operations)).expect("apply").document;
    assert_eq!(after.element(&replace.roots[0]).expect("replacement").styles["left"], frame.styles["left"]);
}

#[test]
fn local_css_import_marks_only_new_roots_and_undo_removes_the_rules() {
    use crate::html::{CssScope, Target};
    let doc = Document::empty("d", "Scope", 0.);
    let target = Target::Append { parent: None };
    let html = "<style>:root{--paint:blue}.kicker, :is(p, b){color:var(--paint)}</style><div class='kicker'><b>One</b></div><p>Two</p>";
    let plan = doc.import_html_with_scope(html, target, CssScope::Local).expect("local");
    let result = doc.apply(&Transaction::new("Import", plan.operations)).expect("apply");
    let imported = &result.document;
    assert_eq!(plan.roots.len(), 2);
    let key = imported.element(&plan.roots[0]).expect("first").attributes.keys().find(|k| k.starts_with("data-scope_")).expect("scope");
    assert!(imported.element(&plan.roots[1]).expect("second").attributes.contains_key(key));
    assert!(imported.stylesheets.values().flat_map(|s| s.rules.values()).all(|r| r.selector.contains(key.as_str())));
    assert!(imported.to_html().contains(key.as_str()));
    assert!(!imported.apply(&result.inverse).expect("undo").document.differs(&doc));
    for css in ["<style>body{color:red}</style>", "<style>@keyframes blink{to{opacity:0}}</style><div></div>"] {
        assert!(doc.import_html_with_scope(css, target, CssScope::Local).is_err());
        assert!(doc.import_html(css, target).is_ok());
    }
}

#[test]
fn local_css_binds_root_references_inside_selectors_to_the_new_roots() {
    use crate::html::{CssScope, Target};
    let doc = Document::empty("d", "Scope", 0.);
    let html = "<style>:root > p{color:red}:root + p{color:orange}:ROOT.dark, .note{color:blue}:not(:scope) b{color:green}.a\\:root{color:gray}</style><section class='dark'><p>Text</p></section>";
    let plan = doc.import_html_with_scope(html, Target::Append { parent: None }, CssScope::Local).expect("local");
    let imported = doc.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    let key = imported.element(&plan.roots[0]).expect("root").attributes.keys().find(|k| k.starts_with("data-scope_")).expect("scope").clone();
    let mut selectors: Vec<String> = imported.stylesheets.values().flat_map(|s| s.rules.values()).map(|r| r.selector.clone()).collect();
    selectors.sort();
    let local = format!(":where([{key}], [{key}] *)");
    let mut expected = vec![
        format!("[{key}] > p{local}"),
        format!("[{key}] + p{local}"),
        format!("[{key}].dark{local}, .note{local}"),
        format!(":not([{key}]) b{local}"),
        format!(".a\\:root{local}"),
    ];
    expected.sort();
    assert_eq!(selectors, expected);
}

#[test]
fn replacing_a_layer_without_replacement_markup_is_refused() {
    use crate::html::{CssScope, Target};
    let blank = Document::empty("d", "Replace", 0.);
    let append = Target::Append { parent: None };
    let plan = blank.import_html("<main><section><p>Keep me</p></section></main>", append).expect("frame");
    let doc = blank.apply(&Transaction::new("Frame", plan.operations)).expect("apply").document;
    let frame = &plan.roots[0];
    let index = doc.index();
    let section = &index.children(frame)[0];
    let css = "<style>main{color:red}</style>";
    let mut wrong = Vec::new();
    for html in ["", "   ", "\t", " \n\t ", "<!-- later -->", " <!-- later --> ", css, " <style>main{color:red}</style> ", "<!-- a --><style>main{color:red}</style>\n", "<script>go()</script>"] {
        for id in [frame, section] {
            for scope in [CssScope::Global, CssScope::Local] {
                let planned = doc.import_html_with_scope(html, Target::Replace { id }, scope).map(|plan| plan.operations);
                if !matches!(&planned, Err(e) if e.contains(id.as_str()) && e.contains("nothing was changed")) {
                    wrong.push((html, scope, planned));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "not refused as a replacement without markup: {wrong:#?}");

    // CSS alone is still an import, and anything drawable is still a replacement.
    let styles = doc.import_html(css, append).expect("css-only append");
    assert_eq!((styles.roots.len(), styles.rule_count), (0, 1));
    let styled = doc.apply(&Transaction::new("CSS", styles.operations)).expect("apply").document;
    assert_eq!(styled.nodes, doc.nodes);
    for html in ["<article/>", "Just text", "<style>article{color:red}</style><article/>"] {
        let plan = doc.import_html(html, Target::Replace { id: section }).expect(html);
        let after = doc.apply(&Transaction::new("Replace", plan.operations)).expect("apply").document;
        assert_eq!(after.index().children(frame), plan.roots, "{html}");
    }
}

#[test]
fn markup_and_style_blocks_become_nodes_and_rules() {
    let html = r#"<!doctype html><html><head><title>x</title><style>
        /* cards */ .card { padding: 4px; color: var(--ink) }
        @media (max-width: 600px) { .card { padding: 2px } }
        @font-face { font-family: X; src: url(x.woff) }
      </style></head><body>
      <div class="card" style="display:flex; gap: 8px; background: url('a;b.png')" onclick="x()">
        <h1>Hi &amp; bye</h1>
        <p>
          One <b>two</b>
        </p>
        <img src="a.png" alt="A"><svg viewBox="0 0 24 24"><linearGradient id="g"/></svg>
      </div></body></html>"#;
    let empty = Document::empty("d", "D", 0.0);
    let plan = empty.import_html(html, crate::html::Target::Append { parent: None }).expect("import");
    let doc = empty.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    assert_eq!(plan.roots.len(), 1);
    let root = doc.element(&plan.roots[0]).expect("root element");
    assert_eq!(root.tag, "div");
    assert_eq!(root.attributes.get("class").map(String::as_str), Some("card"));
    assert!(!root.attributes.contains_key("onclick"));
    assert_eq!(root.styles.get("background").map(String::as_str), Some("url('a;b.png')"));
    assert_eq!(root.styles.get("position").map(String::as_str), Some("absolute"), "a top-level element becomes a placed frame");
    assert_eq!(texts(&doc), vec!["Hi & bye", "One ", "two"]);
    assert!(doc.nodes.values().any(|n| matches!(n, Node::Element(e) if e.tag == "linearGradient" && e.namespace == Namespace::Svg)));
    let sheet = doc.stylesheets.values().next().expect("import stylesheet");
    assert_eq!(sheet.rules.len(), 2);
    assert!(sheet.rules.values().any(|r| r.conditions == vec![Condition::Media { query: "(max-width: 600px)".into() }]));
    assert!(plan.warnings.iter().any(|w| w.contains("font-face")) && plan.warnings.iter().any(|w| w.contains("onclick")));
    assert_eq!(doc.ordered_roots(), plan.roots);
}

#[test]
fn moni73_import_closes_optional_end_tags() {
    let import = |html: &str| {
        let empty = Document::empty("d", "D", 0.0);
        let plan = empty.import_html(html, crate::html::Target::Append { parent: None }).expect("import");
        empty.apply(&Transaction::new("Import", plan.operations)).expect("apply").document
    };
    let tags = |doc: &Document, id: &str| -> Vec<String> {
        doc.index().children(id).into_iter().filter_map(|id| doc.element(&id).map(|e| e.tag.clone())).collect()
    };
    let doc = import("<div><p>One<p>Two<ul><li>a<li>b</ul></div>");
    let block = doc.ordered_roots()[0].clone();
    assert_eq!(tags(&doc, &block), ["p", "p", "ul"], "block children are {:?}", tags(&doc, &block));
    let list = doc.index().children(&block)[2].clone();
    assert_eq!(tags(&doc, &list), ["li", "li"], "list items are {:?}", tags(&doc, &list));
    let doc = import("<dl><dt>a<dd>b<dt>c</dl><select><option>x<option>y</select><table><tr><td>1<td>2<tr><td>3</table>");
    let roots = doc.ordered_roots();
    assert_eq!(tags(&doc, &roots[0]), ["dt", "dd", "dt"]);
    assert_eq!(tags(&doc, &roots[1]), ["option", "option"]);
    let index = doc.index();
    let rows = index.children(&roots[2]);
    assert_eq!(tags(&doc, &rows[0]), ["td", "td"]);
    assert_eq!(tags(&doc, &rows[1]), ["td"]);
}

// Import under a frame so the subtree has no canvas positioning styles.
fn imported_subtree(doc: &Document, markup: &str) -> String {
    let plan = doc.import_html(&format!("<main>{markup}</main>"), html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    let index = doc.index();
    let children = index.children(&plan.roots[0]);
    assert_eq!(children.len(), 1, "{markup}");
    doc.portable_node_html(&children[0])
}

#[test]
fn implied_end_tags_do_not_cross_nested_containers() {
    let doc = Document::empty("d", "D", 0.);
    for markup in [
        "<ul><li>a<ul><li>b</li></ul></li></ul>",
        "<ol><li>a<ol><li>b</li></ol></li></ol>",
        "<dl><dd><dl><dt>term</dt><dd>value</dd></dl></dd></dl>",
        "<table><tbody><tr><td><table><tbody><tr><td>cell</td></tr></tbody></table></td></tr></tbody></table>",
    ] {
        assert_eq!(imported_subtree(&doc, markup), markup);
    }
    assert_eq!(
        imported_subtree(&doc, "<ol><li><UL><LI>a<Li>b</UL></li></ol>"),
        "<ol><li><ul><li>a</li><li>b</li></ul></li></ol>",
    );
}

#[test]
fn one_start_tag_can_close_multiple_open_elements() {
    let doc = Document::empty("d", "D", 0.);
    assert_eq!(imported_subtree(&doc, "<ul><li><p>a<li>b</ul>"), "<ul><li><p>a</p></li><li>b</li></ul>");
    assert_eq!(
        imported_subtree(&doc, "<select><optgroup><option>x<optgroup><option>y</select>"),
        "<select><optgroup><option>x</option></optgroup><optgroup><option>y</option></optgroup></select>",
    );
}

#[test]
fn component_tags_keep_their_nesting_when_their_names_match_html_tags() {
    let element = |id: &str, parent: Option<&str>, tag: &str| Node::Element(ElementNode {
        id: id.into(), parent_id: parent.map(str::to_owned), order: 1.0, namespace: Namespace::Html, tag: tag.into(),
        attributes: Default::default(), styles: Default::default(),
    });
    let comp = Operation::ComponentDefine {
        component: Component {
            id: "c".into(), name: "P".into(), template_root_ids: vec!["pt".into()], stylesheet_id: None,
            description: None, program: None,
            props: vec![crate::components::PropDef { name: "content".into(), kind: PropKind::Slot { target: "pbody".into() } }],
        },
        template: vec![element("pt", None, "section"), element("pbody", Some("pt"), "div")],
        stylesheet: None,
    };
    let empty = Document::empty("d", "D", 0.0);
    let doc = empty.apply(&Transaction::new("Component", vec![comp])).expect("define").document;
    assert_eq!(imported_subtree(&doc, "<p><P><div>body</div></P></p>"), "<p><section><div><div>body</div></div></section></p>");
    assert_eq!(
        imported_subtree(&doc, "<p><P><p>one<p>two</p></P></p>"),
        "<p><section><div><p>one</p><p>two</p></div></section></p>",
    );
    let plan = doc.import_html("<div><P><b>one</b><P><b>two</b></div>", crate::html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    let block = doc.ordered_roots()[0].clone();
    assert_eq!(doc.index().children(&block).len(), 1, "a <P> component tag does not close the previous <P>");
    assert_eq!(doc.instances.len(), 2, "both component tags become instances");
}

#[test]
fn a_pre_keeps_its_line_breaks_indentation_and_blank_lines() {
    let empty = Document::empty("d", "Pre", 0.0);
    let html = "<pre>a\n  b\n\nc</pre><p>one\n  two</p><pre>\nlead</pre><pre>a\n<span>  b</span></pre>";
    let plan = empty.import_html(html, crate::html::Target::Append { parent: None }).expect("import");
    let doc = empty.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    let text_in = |root: &str| -> String {
        let first = doc.index().children(root).first().cloned().expect("a text child");
        match doc.nodes.get(&first) {
            Some(Node::Text(t)) => t.text.clone(),
            other => panic!("expected text, found {other:?}"),
        }
    };
    assert_eq!(text_in(&plan.roots[0]), "a\n  b\n\nc");
    assert_eq!(text_in(&plan.roots[1]), "one two", "outside a <pre> white space still collapses");
    assert_eq!(text_in(&plan.roots[2]), "lead", "HTML drops the one newline right after the start tag");
    let index = doc.index();
    let nested = index.children(&plan.roots[3]);
    assert_eq!(nested.len(), 2, "the <span> stays an element");
    let inner = index.children(&nested[1])[0].clone();
    assert!(matches!(doc.nodes.get(&inner), Some(Node::Text(t)) if t.text == "  b"), "a nested element inherits the preformatted text");
}

#[test]
fn a_pre_reads_windows_line_endings_and_keeps_an_opening_blank_line_through_export() {
    let import = |html: &str| {
        let empty = Document::empty("d", "Pre", 0.0);
        let plan = empty.import_html(html, crate::html::Target::Append { parent: None }).expect("import");
        empty.apply(&Transaction::new("Import", plan.operations)).expect("apply").document
    };
    let text = |doc: &Document| {
        doc.nodes.values().find_map(|n| match n { Node::Text(t) => Some(t.text.clone()), _ => None }).expect("text")
    };
    assert_eq!(text(&import("<pre>\r\na\r\n  b\rc</pre>")), "a\n  b\nc");
    let doc = import("<pre>\n\nlead</pre>");
    assert_eq!(text(&doc), "\nlead");
    assert_eq!(text(&import(&doc.to_html())), "\nlead", "the exported <pre> lost its opening blank line");
}

#[test]
fn open_page_exports_keep_the_arrangement_and_ignore_hidden_frames() {
    use crate::frames::{FrameSpec, PageSpec, frame_node, page_node};
    let page = page_node(PageSpec { name: "Cards", order: 1., width: 1440., height: 900., background: None, open: true });
    let id = page.id().to_owned();
    let frame = |name, left, top| frame_node(FrameSpec {
        name, parent: Some(id.clone()), order: left, width: 200., height: 100., left, top,
    });
    let second = frame("Two", 160., 50.);
    let hide = Operation::LayerSetState { id: second.id().into(), state: LayerState { hidden: true, locked: false } };
    let insert = [page, frame("One", -60., 80.), second].into_iter().map(|node| Operation::NodeInsert { node }).collect();
    let doc = Document::empty("d", "Cards", 0.).apply(&Transaction::new("Cards", insert)).expect("insert").document;
    let html = doc.to_page();
    assert!(html.contains("left:0px") && html.contains("top:30px") && html.contains("left:220px") && html.contains("top:0px"), "{html}");
    assert_eq!(html.matches("width:200px").count(), 2);
    let doc = doc.apply(&Transaction::new("Hide", vec![hide])).expect("hide").document;
    let html = doc.to_page();
    let jsx = doc.to_react(Some(&id), code::Styling::Inline, code::Lang::Jsx).expect("JSX");
    for file in [html, jsx] {
        assert!(!file.contains("-60px") && !file.contains("200px") && !file.contains("1440px"), "{file}");
        assert_eq!(file.matches("100dvh").count(), 2);
    }
    assert!(doc.preview_page("nonce").contains("left:-60px"));
    assert!(doc.portable_html().contains("left:-60px"));
}

#[test]
fn prototype_links_follow_remapped_ids_after_html_export_and_import() {
    use crate::interactions::{Action, Interaction, Trigger};

    let doc = sample();
    let item = Interaction {
        id: "highlight".into(),
        trigger: Trigger::Click,
        action: Action::ToggleClass { target: "a".into(), class: "highlighted".into() },
    };
    let added = doc.apply(&Transaction::new("Wire prototype", vec![Operation::InteractionAdd {
        id: "b".into(), interaction: item.clone(),
    }])).expect("valid interaction");
    assert_eq!(added.document.interactions("b"), [item.clone()]);
    assert_eq!(added.document.apply(&added.inverse).expect("undo").document.interactions("b"), []);
    let html = added.document.to_page();
    let empty = Document::empty("imported", "Imported", 0.0);
    let imported = empty.import_html(&html, crate::html::Target::Append { parent: None }).expect("import exported prototype");
    let imported = empty.apply(&Transaction::new("Import prototype", imported.operations)).expect("apply imported prototype").document;
    let root = imported.ordered_roots().remove(0);
    let index = imported.index();
    let child = &index.children(&root)[0];
    assert_eq!(imported.interactions(child), [Interaction {
        action: Action::ToggleClass { target: root, class: "highlighted".into() }, ..item
    }]);
}

#[test]
fn prototype_actions_reject_handlers_and_nonweb_urls() {
    use crate::interactions::{Action, Interaction, Trigger};

    for action in [
        Action::SetAttribute { target: "b".into(), name: "onfocus".into(), value: Some("alert(1)".into()) },
        Action::OpenUrl { url: "javascript:alert(1)".into() },
        Action::Navigate { frame: "b".into(), transition: Default::default() },
    ] {
        let doc = sample();
        let interaction = Interaction { id: "unsafe".into(), trigger: Trigger::Click, action };
        assert!(doc.apply(&Transaction::new("Invalid prototype", vec![Operation::InteractionAdd {
            id: "a".into(), interaction,
        }])).is_err());
        assert!(doc.interactions("a").is_empty());
    }
}

#[test]
fn deleting_page_one_promotes_the_next_page_and_deleting_a_page_removes_its_layers() {
    use crate::frames::{FrameSpec, PageSpec, frame_node, page_node};

    let page = |name: &str, order: f64| page_node(PageSpec { name, order, width: 1440.0, height: 900.0, background: None, open: true });
    let frame = |parent: Option<NodeId>, name: &str| frame_node(FrameSpec { parent, order: 1024.0, name, width: 100.0, height: 100.0, left: 0.0, top: 0.0 });
    let (cover, art) = (page("Cover", 2048.0), page("Art", 3072.0));
    let (cover_id, art_id) = (cover.id().to_owned(), art.id().to_owned());
    let blank = frame(None, "Blank");
    let hero = frame(Some(cover_id.clone()), "Hero");
    let (blank_id, hero_id) = (blank.id().to_owned(), hero.id().to_owned());
    let doc = Document::empty("p", "P", 1.0)
        .apply(&Transaction::new("Pages", [cover, art, blank, hero].into_iter().map(|node| Operation::NodeInsert { node }).collect()))
        .expect("insert pages").document;

    let ops = doc.plan_page_delete(&None).expect("page 1 can go while other pages exist");
    let doc = doc.apply(&Transaction::new("Delete page", ops)).expect("delete page 1").document;
    let names: Vec<_> = doc.pages().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["Cover", "Art"]);
    assert!(!doc.nodes.contains_key(&blank_id) && !doc.nodes.contains_key(&cover_id));
    assert_eq!(doc.visible_roots(&None), vec![hero_id]);

    let ops = doc.plan_page_delete(&Some(art_id.clone())).expect("a page node can go");
    let doc = doc.apply(&Transaction::new("Delete page", ops)).expect("delete art").document;
    assert!(!doc.nodes.contains_key(&art_id));
    assert_eq!(doc.plan_page_delete(&None), None, "the last page stays");
}

#[test]
fn bounded_page_copies_clear_existing_device_bezels() {
    use crate::frames::{FrameSpec, IPHONE_18_PRO, PageSpec, frame_node_with_device, page_node};
    let page = page_node(PageSpec { name: "Phones", order: 1024.0, width: 900.0, height: 940.0, background: None, open: false });
    let page_id = page.id().to_owned();
    let phone = frame_node_with_device(FrameSpec { parent: Some(page_id.clone()), order: 1024.0, name: "Phone", width: 402.0, height: 874.0, left: 21.0, top: 21.0 }, IPHONE_18_PRO.device());
    let phone_id = phone.id().to_owned();
    let doc = Document::empty("p", "P", 1.0)
        .apply(&Transaction::new("Setup", vec![Operation::NodeInsert { node: page }, Operation::NodeInsert { node: phone }]))
        .expect("setup").document;
    let plan = clipboard::Layers::capture(&doc, &[phone_id]).plan_copy(&doc, Some(page_id)).expect("copy fits beside the bezel");
    let next = doc.apply(&Transaction::new("Duplicate", plan.operations)).expect("duplicate").document;
    let copy = next.element(&plan.roots[0]).expect("copy");
    assert_eq!(copy.styles["left"], "465px");
}

#[test]
fn page_color_and_opacity_count_as_version_changes() {
    let stage = |doc: &Document, color: &str| doc.apply(&Transaction::new("Page colour", vec![
        Operation::PageSetStage { page_id: None, color: Some(color.into()) },
    ])).expect("set page colour").document;
    let doc = sample();
    let solid = stage(&doc, "#2248e8");
    let faded = stage(&solid, "#2248e880");
    for (before, after) in [(&doc, &solid), (&solid, &faded), (&faded, &doc)] {
        assert!(before.differs(after));
        assert_eq!(before.diff(after).changed, 1);
    }
}

#[test]
fn bounded_page_promotion_keeps_its_box_and_undo_restores_the_page() {
    use crate::frames::{PageSpec, page_node};
    let page = page_node(PageSpec { name: "Art", order: 1024.0, width: 800.0, height: 600.0, background: Some("#123456"), open: false });
    let id = page.id().to_owned();
    let doc = Document::empty("p", "P", 1.0)
        .apply(&Transaction::new("Page", vec![
            Operation::NodeInsert { node: page },
            Operation::PageSetStage { page_id: Some(id.clone()), color: Some("#777".into()) },
        ])).expect("page").document;
    let ops = doc.plan_page_delete(&None).expect("promotion");
    let out = doc.apply(&Transaction::new("Delete page", ops)).expect("promote");
    assert_eq!(out.document.visible_roots(&None), [id.clone()]);
    assert_eq!(out.document.element(&id).expect("retained box").styles, doc.element(&id).expect("page").styles);
    assert_eq!(out.document.stage_color(&None), Some("#777"));
    let undone = out.document.apply(&out.inverse).expect("undo").document;
    assert!(undone.is_page_node(&id));
    assert_eq!(undone.stage_color(&Some(id)), Some("#777"));
}

#[test]
fn stored_export_presets_reject_bad_scales_and_unsafe_filenames() {
    assert!(crate::export_presets::parse(Some("not json")).is_err());
    assert!(crate::export_presets::parse(Some(r#"[{"scale":9,"format":"png"}]"#)).is_err());
    for suffix in ["sub/folder", "sub\\folder", ":stream", "\0", "x?y"] {
        let raw = serde_json::json!([{ "scale": 1, "format": "png", "suffix": suffix }]).to_string();
        assert!(crate::export_presets::parse(Some(&raw)).is_err());
    }
    assert!(crate::export_presets::parse(Some(r#"[{"scale":1,"format":"png","suffix":"@2x"}]"#)).is_ok());
}

#[test]
fn comment_markup_caps_freehand_points_and_rejects_invalid_geometry() {
    use crate::annotations::Markup;
    assert!(Markup::Freehand { points: vec![[1.0, 1.0]; 512] }.valid());
    assert!(!Markup::Freehand { points: vec![[1.0, 1.0]; 513] }.valid());
    assert!(!Markup::Box { rect: [0.0, 0.0, 0.0, 1.0] }.valid());
    assert!(!Markup::Arrow { from: [f32::NAN, 1.0], to: [2.0, 3.0] }.valid());
}

#[test]
fn a_page_rename_is_a_change_versions_and_commit_count() {
    let doc = sample();
    let renamed = doc.apply(&Transaction::new("Rename", vec![Operation::PageSetName { name: Some("Cover".into()) }]))
        .expect("rename").document;
    assert_ne!(renamed.metadata.page_one_name, doc.metadata.page_one_name);
    assert!(doc.differs(&renamed), "the editor would keep Commit disabled after a page rename");
    assert!(!doc.diff(&renamed).is_empty(), "commitVersion would answer \"Nothing changed since the last version\"");
}

#[test]
fn a_branch_summary_counts_css_and_page_settings() {
    let run = |doc: &Document, ops| doc.apply(&Transaction::new("Edit", ops)).expect("edit").document;
    let rule = |id: &str, selector: &str, color: &str| StyleRule {
        id: id.into(), selector: selector.into(), order: 1.0, conditions: Vec::new(),
        declarations: Props::from_iter([("--accent".into(), color.to_owned())]),
    };
    let sheet = |id: &str, rules: Vec<StyleRule>| StyleSheet {
        id: id.into(), name: id.into(), order: 1.0,
        rule_order: rules.iter().map(|r| r.id.clone()).collect(),
        rules: rules.into_iter().map(|r| (r.id.clone(), r)).collect(),
    };
    let base = run(&sample(), vec![Operation::StylesheetInsert { stylesheet: sheet("theme", vec![
        rule("root", ":root", "#111"), rule("dark", "[data-theme=\"dark\"]", "#eee"),
    ]) }]);
    let recolor = |id: &str| Operation::RulePatch { stylesheet_id: "theme".into(), id: id.into(), patch: crate::ops::RulePatch {
        declarations: Some([("--accent".to_owned(), Some("#2248e8".to_owned()))].into()), ..Default::default()
    } };
    for (what, ops, counts) in [
        ("tokens in two modes", vec![recolor("root"), recolor("dark")], (0, 0, 2)),
        ("new rule", vec![Operation::RuleInsert { stylesheet_id: "theme".into(), rule: rule("card", ".card", "#222") }], (1, 0, 0)),
        ("deleted rule", vec![Operation::RuleDelete { stylesheet_id: "theme".into(), id: "dark".into() }], (0, 1, 0)),
        ("empty stylesheet", vec![Operation::StylesheetInsert { stylesheet: sheet("print", Vec::new()) }], (1, 0, 0)),
        ("renamed stylesheet", vec![Operation::StylesheetPatch { id: "theme".into(), patch: crate::ops::StylesheetPatch { name: Some("Brand".into()), order: None } }], (0, 0, 1)),
        ("deleted stylesheet", vec![Operation::StylesheetDelete { id: "theme".into() }], (0, 1, 0)),
        ("page name", vec![Operation::PageSetName { name: Some("Cover".into()) }], (0, 0, 1)),
        ("layer beside a token", vec![Operation::NodeDelete { id: "t".into() }, recolor("root")], (0, 1, 1)),
        ("nothing", Vec::new(), (0, 0, 0)),
    ] {
        let branch = run(&base, ops);
        let summary = merge::summary(&base, &branch);
        assert_eq!((summary.added, summary.removed, summary.changed), counts, "{what}");
        assert_eq!(merge::merge(&base, &base, &branch, &BTreeMap::new()).expect("merge").summary, summary, "{what}");
    }
}

#[test]
fn a_branch_summary_and_differs_count_instance_root_moves() {
    let run = |doc: &Document, ops| doc.apply(&Transaction::new("Edit", ops)).expect("edit").document;
    let base = run(&sample(), vec![
        Operation::NodeInsert { node: Node::Element(ElementNode { id: "home".into(), parent_id: None, order: 2.0, namespace: Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default() }) },
        Operation::NodeInsert { node: Node::Element(ElementNode { id: "other".into(), parent_id: None, order: 3.0, namespace: Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default() }) },
        Operation::ComponentDefine {
            component: Component { id: "c".into(), name: "Chip".into(), template_root_ids: vec!["ct".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: vec![Node::Element(ElementNode { id: "ct".into(), parent_id: None, order: 1.0, namespace: Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default() })],
            stylesheet: None,
        },
        Operation::InstanceCreate { id: Some("i".into()), root_id: Some("live".into()), component_id: "c".into(), parent_id: Some("home".into()), order: 1.0, props: Default::default(), slots: Default::default() },
    ]);
    let reparented = run(&base, vec![Operation::NodeMove { id: "live".into(), parent_id: Some("other".into()), order: 1.0 }]);
    let reordered = run(&base, vec![Operation::NodeMove { id: "live".into(), parent_id: Some("home".into()), order: 9.0 }]);
    for (label, moved) in [("reparented", &reparented), ("reordered", &reordered)] {
        assert!(base.differs(moved), "{label} instance root must register in differs()");
        let summary = merge::summary(&base, moved);
        assert_eq!((summary.added, summary.removed, summary.changed), (0, 0, 1), "{label} instance root must count in summary");
    }
}

#[test]
fn node_insert_refuses_blank_ids_the_way_subtree_insert_does() {
    let doc = sample();
    let layer = |id: &str| Node::Element(ElementNode {
        id: id.into(), parent_id: None, order: 3.0, namespace: Namespace::Html, tag: "div".into(),
        attributes: Default::default(), styles: Default::default(),
    });
    for id in ["", "   ", "\n"] {
        let tx = Transaction::new("Insert", vec![Operation::NodeInsert { node: layer(id) }]);
        assert!(doc.apply(&tx).is_err(), "node.insert accepted a blank id {id:?}");
    }
    for order in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let Node::Element(mut node) = layer("fresh") else { panic!("element") };
        node.order = order;
        let tx = Transaction::new("Insert", vec![Operation::NodeInsert { node: Node::Element(node) }]);
        assert!(doc.apply(&tx).is_err(), "node.insert accepted the order {order}");
    }
    assert!(doc.apply(&Transaction::new("Insert", vec![Operation::NodeInsert { node: layer("fresh") }])).is_ok());
}

mod merges {
    use super::*;
    use crate::merge::{Merged, Scope, Side, merge};
    use crate::{Component, PropDef, PropKind, StyleRule, StyleSheet};
    use std::collections::BTreeSet;

    fn layer(id: &str, parent: Option<&str>, order: f64) -> Node {
        Node::Element(ElementNode {
            id: id.into(), parent_id: parent.map(Into::into), order, namespace: Namespace::Html,
            tag: "div".into(), attributes: Default::default(), styles: Default::default(),
        })
    }
    fn words(id: &str, parent: &str, order: f64) -> Node {
        Node::Text(TextNode { id: id.into(), parent_id: Some(parent.into()), order, text: id.into() })
    }
    fn insert(node: Node) -> Operation {
        Operation::NodeInsert { node }
    }
    fn to(id: &str, parent: Option<&str>) -> Operation {
        Operation::NodeMove { id: id.into(), parent_id: parent.map(Into::into), order: 9.0 }
    }
    fn delete(id: &str) -> Operation {
        Operation::NodeDelete { id: id.into() }
    }
    fn retext(id: &str) -> Operation {
        Operation::NodePatch { id: id.into(), patch: NodePatch::Text { text: "edited".into() } }
    }
    fn edit(doc: &Document, ops: Vec<Operation>) -> Document {
        doc.apply(&Transaction::new("Edit", ops)).expect("edit").document
    }
    fn parent(doc: &Document, id: &str) -> Option<String> {
        doc.nodes.get(id).unwrap_or_else(|| panic!("layer `{id}` was lost")).parent_id().map(str::to_owned)
    }
    fn ids(doc: &Document) -> Vec<&str> {
        doc.nodes.keys().map(String::as_str).collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// `home` holds a card with a label; `bin` holds a title and a caption; `spare` is empty.
    fn board() -> Document {
        edit(&Document::empty("d", "Board", 0.0), vec![
            insert(layer("home", None, 1.0)), insert(layer("card", Some("home"), 1.0)), insert(words("label", "card", 1.0)),
            insert(layer("bin", None, 2.0)), insert(words("title", "bin", 1.0)), insert(words("caption", "bin", 2.0)),
            insert(layer("spare", None, 3.0)),
        ])
    }

    /// `validate_tree` cannot see a loop, so also walk every layer up from the roots. And project files
    /// refuse a design with a layer that is on no canvas and in no template, or a record of nothing.
    fn assert_sound(doc: &Document) {
        doc.validate_tree().expect("valid tree");
        let roots: BTreeSet<&String> = doc.roots.iter().chain(doc.components.values().flat_map(|c| &c.template_root_ids)).collect();
        let tops: BTreeSet<&String> = doc.nodes.iter().filter(|(_, node)| node.parent_id().is_none()).map(|(id, _)| id).collect();
        assert_eq!(roots, tops, "{}", doc.to_json());
        assert!(doc.instances.iter().all(|(id, inst)| *id == inst.id && doc.components.contains_key(&inst.component_id) && doc.nodes.contains_key(&inst.root_id)), "{}", doc.to_json());
        let reopened = Document::parse(doc.to_json()).expect("the merged document reopens");
        let index = reopened.index();
        let reached: usize = index.ordered_roots(&reopened.nodes).iter().map(|root| 1 + reopened.descendants(&index, root).len()).sum();
        assert_eq!(reached, reopened.node_count(), "every layer hangs off a root: {}", doc.to_json());
    }

    /// `card` with these declarations inline and in a rule.
    fn declared(declarations: &[(&str, &str)]) -> Document {
        let mut doc = board();
        let props: crate::Props = declarations.iter().map(|(name, value)| ((*name).into(), (*value).to_owned())).collect();
        if let Some(Node::Element(card)) = doc.nodes.get_mut("card") {
            card.styles = props.clone();
        }
        let rule = StyleRule { id: "rule".into(), selector: ".card".into(), declarations: props, conditions: Vec::new(), order: 1.0 };
        let sheet = StyleSheet { id: "sheet".into(), name: "Sheet".into(), order: 1.0, rules: [("rule".into(), rule)].into(), rule_order: vec!["rule".into()] };
        doc.stylesheets.insert("sheet".into(), sheet);
        doc.sync_orders();
        doc
    }

    /// A later shorthand overrides an earlier longhand, so the order is part of what was written.
    #[test]
    fn declarations_keep_the_order_they_were_written_in() {
        let base = [("margin-left", "10px"), ("margin", "0"), ("color", "red")];
        let moved = [("margin", "0"), ("color", "red"), ("margin-left", "10px")];
        for (what, main, branch, expected) in [
            ("both edit", &[("margin-left", "10px"), ("margin", "0"), ("color", "blue")][..], &[("margin-left", "20px"), ("margin", "0"), ("color", "red")][..], "margin-left:20px margin:0 color:blue"),
            ("both add at the end", &[base[0], base[1], base[2], ("width", "1px")], &[base[0], base[1], base[2], ("height", "2px")], "margin-left:10px margin:0 color:red width:1px height:2px"),
            ("the branch adds in between", &[base[0], base[1], ("color", "blue")], &[base[0], ("top", "1px"), base[1], base[2]], "margin-left:10px top:1px margin:0 color:blue"),
            ("main moves one and the branch sets another", &moved, &[base[0], base[1], ("color", "blue")], "margin:0 margin-left:10px color:blue"),
            ("the branch only moves one", &[base[0], base[1], ("color", "blue")], &moved, "margin:0 color:blue margin-left:10px"),
            ("the branch moves one and nothing else happens", &base, &moved, "margin:0 color:red margin-left:10px"),
            ("both take one out", &[base[1], base[2]], &[base[0], base[1]], "margin:0"),
            // As an edit in Sheet leaves them: what was set is at the end, where it wins.
            ("each sets another one", &[base[1], base[2], ("margin-left", "8px")], &[base[0], base[2], ("margin", "1px")], "color:red margin-left:8px margin:1px"),
            ("the branch adds before one that main sets", &[base[1], base[2], ("margin-left", "8px")], &[base[0], ("top", "1px"), base[1], base[2]], "margin-left:8px top:1px margin:0 color:red"),
            ("the branch sets the one that already is last", &[base[1], ("color", "red"), ("margin-left", "8px")], &[base[0], base[1], ("color", "blue")], "margin:0 margin-left:8px color:blue"),
            ("the branch sets two and one is what it was", &[base[0], base[1], ("color", "blue")], &[("margin", "8px"), base[0], base[2]], "margin:8px margin-left:10px color:blue"),
            ("the branch also takes one out", &[base[1], base[2], ("margin-left", "8px")], &[base[0], ("margin", "1px")], "margin-left:8px margin:1px"),
            ("the branch sets one and then another to what it was", &[base[1], base[2], ("margin-left", "8px")], &[base[0], ("margin", "1px"), base[2]], "margin-left:8px margin:1px color:red"),
            ("the branch sets one before what main has, next to one that only main has", &[base[0], base[1], base[2], ("top", "1px")], &[("width", "1px"), base[0], base[1], base[2]], "top:1px width:1px margin-left:10px margin:0 color:red"),
            ("both set the same two in another order", &[base[2], ("margin", "1px"), ("margin-left", "8px")], &[base[2], ("margin-left", "8px"), ("margin", "1px")], "color:red margin-left:8px margin:1px"),
        ] {
            let result = merge(&declared(&base), &declared(main), &declared(branch), &BTreeMap::new()).expect("merge");
            assert!(result.conflicts.is_empty(), "{what}: {:?}", result.conflicts);
            let written = |props: &crate::Props| props.iter().map(|(name, value)| format!("{name}:{value}")).collect::<Vec<_>>().join(" ");
            assert_eq!(written(&result.document.element("card").expect("card").styles), expected, "{what}, inline");
            assert_eq!(written(&result.document.stylesheets["sheet"].rules["rule"].declarations), expected, "{what}, in a rule");
        }
    }

    /// Whoever keeps one side's values wants them to look as they do there.
    #[test]
    fn a_side_that_is_kept_keeps_its_order() {
        let main = [("margin", "1px"), ("margin-left", "8px"), ("color", "red")];
        for (what, branch, kept_main, took_branch) in [
            ("in another order", &[("margin-left", "12px"), ("margin", "2px"), ("width", "1px")][..], "margin:1px margin-left:8px color:red width:1px", "color:red margin-left:12px margin:2px width:1px"),
            ("in the same order, one alike", &[("margin", "1px"), ("margin-left", "12px")], "margin:1px margin-left:8px color:red", "color:red margin:1px margin-left:12px"),
            ("in another order, one alike", &[("margin-left", "12px"), ("margin", "1px")], "margin:1px margin-left:8px color:red", "color:red margin-left:12px margin:1px"),
            ("with one of its own between them", &[("margin-left", "12px"), ("top", "1px"), ("margin", "2px")], "margin:1px margin-left:8px color:red top:1px", "color:red margin-left:12px top:1px margin:2px"),
        ] {
            let (main_merged, branch_merged) = both_ways(&declared(&[]), &declared(&main), &declared(branch));
            for (merged, expected) in [(main_merged, kept_main), (branch_merged, took_branch)] {
                let written = |props: &crate::Props| props.iter().map(|(name, value)| format!("{name}:{value}")).collect::<Vec<_>>().join(" ");
                assert_eq!(written(&merged.document.element("card").expect("card").styles), expected, "{what}, inline");
                assert_eq!(written(&merged.document.stylesheets["sheet"].rules["rule"].declarations), expected, "{what}, in a rule");
            }
        }

        // Keeping a deletion is keeping Main's side as well.
        let deleted = declared(&[("margin", "1px"), ("margin-left", "8px")]);
        let edited = declared(&[("margin-left", "8px"), ("margin", "1px"), ("color", "blue")]);
        let (kept_main, took_branch) = both_ways(&declared(&[("color", "red")]), &deleted, &edited);
        let names = |merged: &Merged| merged.document.element("card").expect("card").styles.keys().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!((names(&kept_main), names(&took_branch)), (vec!["margin".to_owned(), "margin-left".into()], vec!["margin-left".into(), "margin".into(), "color".into()]));

        // What only the branch set keeps its order around Main's.
        let old = [("color", "red"), ("width", "10px"), ("margin-left", "4px"), ("height", "0px")];
        let taller = declared(&[old[0], old[1], old[2], ("height", "1px")]);
        let edited = declared(&[old[1], ("height", "2px"), ("margin-left", "8px"), ("margin", "1px"), old[0]]);
        assert_eq!(names(&both_ways(&declared(&old), &taller, &edited).0), ["color", "width", "height", "margin-left", "margin"]);

        // Keeping Main's height still lets the incoming margin-left override Main's margin.
        let ours = declared(&[("height", "1px"), ("color", "red"), ("margin", "8px")]);
        let theirs = declared(&[("height", "2px"), ("margin-left", "1px"), ("color", "red")]);
        assert_eq!(names(&both_ways(&declared(&[]), &ours, &theirs).0), ["height", "color", "margin", "margin-left"]);

        // A choice of its own for each. What both sides put first stays first.
        let [base, main, branch] = [declared(&[]), declared(&main[..2]), declared(&[("margin", "2px"), ("margin-left", "12px")])];
        let picks = merge(&base, &main, &branch, &BTreeMap::new()).expect("review").conflicts.into_iter().map(|c| (c.id, if c.path.ends_with("margin") { Side::Branch } else { Side::Main })).collect();
        let mixed = merge(&base, &main, &branch, &picks).expect("mixed").document;
        assert_eq!(mixed.element("card").expect("card").styles.iter().map(|(name, value)| format!("{name}:{value}")).collect::<Vec<_>>(), ["margin:2px", "margin-left:8px"]);
    }

    /// The merge as reviewed (Main wins by default) and with the branch picked for everything.
    fn both_ways(base: &Document, main: &Document, branch: &Document) -> (Merged, Merged) {
        let review = merge(base, main, branch, &BTreeMap::new()).expect("review merges");
        let picks = |side| review.conflicts.iter().map(|c| (c.id.clone(), side)).collect::<BTreeMap<_, _>>();
        let main_picked = merge(base, main, branch, &picks(Side::Main)).expect("Main merges");
        let branch_picked = merge(base, main, branch, &picks(Side::Branch)).expect("branch merges");
        assert_eq!(review.unresolved, review.conflicts.iter().map(|c| c.id.clone()).collect::<Vec<_>>());
        assert_eq!(main_picked.document, review.document, "an unresolved conflict shows Main");
        for picked in [&main_picked, &branch_picked] {
            assert_eq!(picked.conflicts, review.conflicts, "a pick never uncovers a conflict the review did not list");
            assert!(picked.unresolved.is_empty(), "{:?}", picked.unresolved);
            assert_sound(&picked.document);
        }
        (review, branch_picked)
    }

    #[test]
    fn moving_a_layer_into_a_frame_the_other_side_deleted_is_a_conflict() {
        let base = board();
        let moved = edit(&base, vec![to("card", Some("bin"))]);
        let deleted = edit(&base, vec![delete("bin")]);
        for (main, branch) in [(&deleted, &moved), (&moved, &deleted)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            assert_eq!(kept_main.unresolved, ["node:card:parentId"]);
            let conflict = &kept_main.conflicts[0];
            assert_eq!((conflict.scope, conflict.target_id.as_str()), (Scope::Node, "card"));
            assert_eq!(conflict.base, Some("home".into()));
            assert_eq!(conflict.main, Some(parent(main, "card").into()));
            assert_eq!(conflict.draft, Some(parent(branch, "card").into()));
            // Each pick is that side's design, whole: the card and the frame around it.
            assert_eq!(kept_main.document.nodes, main.nodes);
            assert_eq!(took_branch.document.nodes, branch.nodes);
        }
    }

    #[test]
    fn a_group_made_in_a_deleted_frame_gives_back_the_layer_it_wrapped() {
        let base = board();
        let wrapped = edit(&base, vec![
            insert(layer("group", Some("bin"), 3.0)), to("card", Some("group")), insert(words("note", "bin", 4.0)),
        ]);
        let deleted = edit(&base, vec![delete("bin")]);
        for (main, branch) in [(&deleted, &wrapped), (&wrapped, &deleted)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            // Only the layer that was there before is in question; the new ones go or stay with `bin`.
            assert_eq!(kept_main.unresolved, ["node:card:parentId"]);
            assert_eq!(kept_main.document.nodes, main.nodes);
            assert_eq!(took_branch.document.nodes, branch.nodes);
        }
    }

    #[test]
    fn changes_that_leave_every_layer_a_place_are_not_conflicts() {
        let base = board();
        let grouped = edit(&base, vec![insert(layer("group", Some("spare"), 1.0)), to("card", Some("group"))]);
        // The other side deletes a frame nobody uses, moves the group's frame, or also deletes
        // what the card holds.
        for (ops, gone) in [(vec![delete("bin")], "bin"), (vec![to("spare", Some("bin"))], ""), (vec![delete("label"), delete("bin")], "label")] {
            let other = edit(&base, ops);
            for (main, branch) in [(&grouped, &other), (&other, &grouped)] {
                let (merged, _) = both_ways(&base, main, branch);
                assert!(merged.conflicts.is_empty(), "{:?}", merged.conflicts);
                assert_eq!(parent(&merged.document, "card").as_deref(), Some("group"));
                assert_eq!(parent(&merged.document, "spare"), parent(&other, "spare"));
                assert!(!merged.document.nodes.contains_key(gone));
            }
        }
    }

    #[test]
    fn a_layer_survives_when_each_side_deleted_the_frame_the_other_keeps_it_in() {
        let base = board();
        let deleted = edit(&base, vec![delete("bin")]);
        let emptied = edit(&base, vec![to("card", Some("bin")), delete("home")]);
        for (main, branch) in [(&deleted, &emptied), (&emptied, &deleted)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            assert_eq!(kept_main.unresolved, ["node:card:parentId"]);
            assert_eq!(kept_main.document.nodes, main.nodes);
            assert_eq!(took_branch.document.nodes, branch.nodes);
        }
    }

    #[test]
    fn picking_a_move_keeps_the_frame_it_moved_into() {
        let base = board();
        let main = edit(&base, vec![to("card", Some("spare")), delete("bin")]);
        let branch = edit(&base, vec![to("card", Some("bin"))]);
        let (kept_main, took_branch) = both_ways(&base, &main, &branch);
        assert_eq!(kept_main.unresolved, ["node:card:parentId"]);
        assert_eq!(kept_main.document.nodes, main.nodes);
        assert_eq!(took_branch.document.nodes, branch.nodes);
    }

    #[test]
    fn opposite_moves_are_one_conflict_and_keep_both_subtrees() {
        let base = board();
        let main = edit(&base, vec![to("home", Some("bin"))]);
        let branch = edit(&base, vec![to("bin", Some("home"))]);
        let (kept_main, took_branch) = both_ways(&base, &main, &branch);
        // One choice for the pair: picking each side's own move would close the loop again.
        assert_eq!(kept_main.unresolved, ["node:bin:parentId"]);
        let conflict = &kept_main.conflicts[0];
        assert_eq!(conflict.scope, Scope::Node);
        assert_eq!(conflict.base, Some(serde_json::json!({ "bin": null, "home": null })));
        assert_eq!(conflict.main, Some(serde_json::json!({ "bin": null, "home": "bin" })));
        assert_eq!(conflict.draft, Some(serde_json::json!({ "bin": "home", "home": null })));
        assert_eq!(kept_main.document.nodes, main.nodes);
        assert_eq!(took_branch.document.nodes, branch.nodes);
    }

    #[test]
    fn a_loop_through_new_groups_and_deleted_frames_still_resolves_to_either_side() {
        let base = edit(&board(), vec![insert(layer("shelf", Some("home"), 5.0)), insert(layer("box", Some("shelf"), 1.0))]);
        // Main puts `box` in `spare`, then the emptied `shelf`'s frame in `box`.
        let main = edit(&base, vec![to("box", Some("spare")), delete("shelf"), to("home", Some("box"))]);
        // The branch groups `spare` inside `box`, so going back to it needs `shelf` and `home`.
        let branch = edit(&base, vec![insert(layer("group", Some("box"), 1.0)), to("spare", Some("group"))]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            assert_eq!(kept_main.unresolved, ["node:box:parentId"]);
            assert_eq!(parent(&kept_main.document, "box"), parent(main, "box"));
            assert_eq!(parent(&kept_main.document, "spare"), parent(main, "spare"));
            assert_eq!(parent(&kept_main.document, "home"), parent(main, "home"));
            assert_eq!(took_branch.document.nodes.contains_key("shelf"), branch.nodes.contains_key("shelf"));
            assert_eq!(parent(&took_branch.document, "box"), parent(branch, "box"));
            assert_eq!(parent(&took_branch.document, "spare"), parent(branch, "spare"));
            assert_eq!(parent(&took_branch.document, "home"), parent(branch, "home"));
        }
    }

    #[test]
    fn keeping_an_edit_keeps_the_deleted_frame_around_it() {
        let hidden = LayerState { locked: false, hidden: true };
        let base = edit(&board(), vec![Operation::LayerSetState { id: "bin".into(), state: hidden }]);
        let edited = edit(&base, vec![retext("title")]);
        let deleted = edit(&base, vec![delete("bin")]);
        for (main, branch) in [(&deleted, &edited), (&edited, &deleted)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            assert_eq!(kept_main.unresolved, ["node:title:$"]);
            for (picked, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!(picked.nodes, side.nodes);
                assert_eq!(picked.layer_state("bin"), side.layer_state("bin"), "the frame comes back as it was");
            }
        }
    }

    /// The board with a `Button` component, used once in `bin`.
    fn board_with_a_button() -> Document {
        edit(&board(), vec![
            Operation::ComponentDefine {
                component: Component { id: "c".into(), name: "Button".into(), template_root_ids: vec!["t".into()], stylesheet_id: Some("c-css".into()), description: None, props: Vec::new(), program: None },
                template: vec![layer("t", None, 1.0), words("go", "t", 1.0)],
                stylesheet: Some(sheet("c-css")),
            },
            Operation::InstanceCreate {
                id: Some("i".into()), root_id: Some("button".into()), component_id: "c".into(), parent_id: Some("bin".into()),
                order: 5.0, props: Default::default(), slots: Default::default(),
            },
        ])
    }

    #[test]
    fn a_frame_that_comes_back_brings_its_instances_and_their_component() {
        let base = board_with_a_button();
        let moved = edit(&base, vec![to("card", Some("bin"))]);
        let deleted = edit(&base, vec![delete("bin"), Operation::ComponentDelete { id: "c".into() }]);
        for (main, branch) in [(&deleted, &moved), (&moved, &deleted)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            assert_eq!(kept_main.unresolved, ["node:card:parentId"]);
            for (picked, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!(picked.nodes, side.nodes);
                assert_eq!(picked.instances, side.instances);
                assert_eq!(picked.components, side.components);
                assert_eq!(picked.stylesheets, side.stylesheets);
                assert_eq!(picked.roots, side.roots, "a template never turns into a layer on the canvas");
            }
        }
    }

    #[test]
    fn keeping_an_instance_record_keeps_its_layers() {
        let base = board_with_a_button();
        let base = edit(&base, vec![delete("home"), delete("spare")]);
        let mut linked = base.clone();
        // Only the record changes, as linking it to its source does.
        linked.instances.get_mut("i").expect("instance").props.insert("note".into(), crate::PropValue::Text("kept".into()));
        let deleted = edit(&base, vec![delete("bin"), Operation::ComponentDelete { id: "c".into() }]);
        for (main, branch) in [(&deleted, &linked), (&linked, &deleted)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            assert_eq!(kept_main.unresolved, ["instance:i:$"]);
            for (picked, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!((&picked.nodes, &picked.instances, &picked.components), (&side.nodes, &side.instances, &side.components));
            }
        }
    }

    #[test]
    fn no_mix_of_picks_leaves_half_an_instance() {
        let base = board_with_a_button();
        let edited = edit(&base, vec![to("card", Some("bin")), retext("go")]);
        let frame_gone = edit(&base, vec![delete("bin")]);
        let both_gone = edit(&frame_gone, vec![Operation::ComponentDelete { id: "c".into() }]);
        for (deleted, choices) in [(&frame_gone, 1), (&both_gone, 2)] {
            for (main, branch) in [(deleted, &edited), (&edited, deleted)] {
                let review = merge(&base, main, branch, &BTreeMap::new()).expect("review merges");
                assert_eq!(review.conflicts.len(), choices, "{:?}", review.unresolved);
                for mix in 0..1 << choices {
                    let picks = review.unresolved.iter().enumerate()
                        .map(|(i, id)| (id.clone(), if mix >> i & 1 == 1 { Side::Branch } else { Side::Main })).collect();
                    let doc = merge(&base, main, branch, &picks).expect("picked merges").document;
                    assert_sound(&doc);
                    assert_instances_mirror(&doc);
                    assert_eq!(doc.nodes.contains_key("bin"), doc.instances.contains_key("i"), "{picks:?}");
                }
            }
        }
    }

    /// A panel rooted at `id`, as instance `{id}-use`.
    fn panel(id: &str, parent: &str, order: f64) -> Operation {
        Operation::InstanceCreate {
            id: Some(format!("{id}-use")), root_id: Some(id.into()), component_id: "p".into(), parent_id: Some(parent.into()),
            order, props: Default::default(), slots: Default::default(),
        }
    }

    /// Makes `targets` the slots of `component`, and nothing else.
    fn slots(component: &str, targets: &[&str]) -> Operation {
        let props = targets.iter().map(|slot| PropDef { name: slot.replace('-', ""), kind: PropKind::Slot { target: (*slot).into() } }).collect();
        Operation::ComponentSetProps { id: component.into(), props }
    }

    /// A `Panel` component used twice: a card, a bin holding a note, and a tray for each
    /// instance's own layers. `chip` sits in the first instance's tray.
    fn board_with_panels() -> Document {
        edit(&board(), vec![
            Operation::ComponentDefine {
                component: Component {
                    id: "p".into(), name: "Panel".into(), template_root_ids: vec!["t".into()], stylesheet_id: None, description: None,
                    props: vec![PropDef { name: "tray".into(), kind: PropKind::Slot { target: "tray".into() } }], program: None,
                },
                template: vec![
                    layer("t", None, 1.0), layer("a", Some("t"), 1.0), words("text", "a", 1.0),
                    layer("b", Some("t"), 2.0), words("note", "b", 1.0), layer("tray", Some("t"), 3.0),
                ],
                stylesheet: None,
            },
            panel("one", "home", 7.0), panel("two", "spare", 8.0), insert(layer("chip", Some("one-tray"), 1.0)),
        ])
    }

    /// `board_with_panels` with an instance of another component in the panel.
    fn board_with_badges() -> Document {
        edit(&board_with_panels(), vec![
            Operation::ComponentDefine {
                component: Component { id: "q".into(), name: "Badge".into(), template_root_ids: vec!["q-t".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
                template: vec![layer("q-t", None, 1.0), words("word", "q-t", 1.0)], stylesheet: None,
            },
            Operation::InstanceCreate {
                id: Some("nested".into()), root_id: Some("badge".into()), component_id: "q".into(), parent_id: Some("b".into()),
                order: 3.0, props: Default::default(), slots: Default::default(),
            },
        ])
    }

    /// Every instance is an exact copy of its template, as the engine itself checks on a
    /// duplicate, and every later edit of the template still reaches all of them.
    fn check_instances(doc: &Document) -> Result<(), String> {
        for inst in doc.instances.values().filter(|inst| doc.template_owner(&inst.root_id).is_none()) {
            let copy = clipboard::Layers::standalone(doc, std::slice::from_ref(&inst.root_id), None)?.plan_copy(doc, None)?;
            doc.apply(&Transaction::new("Duplicate", copy.operations)).map_err(|e| format!("duplicating `{}`: {e}", inst.id))?;
        }
        let roots: BTreeSet<&str> = doc.components.values().flat_map(|c| c.template_root_ids.iter().map(String::as_str)).collect();
        for id in doc.template_members().iter().filter(|id| !roots.contains(id.as_str())) {
            let remove = match doc.instance_rooted_at(id) {
                Some(nested) => Operation::InstanceDelete { id: nested.id.clone() },
                None if doc.is_bound(id) => continue,
                None => delete(id),
            };
            for op in [to(id, doc.nodes[id].parent_id()), remove] {
                doc.apply(&Transaction::new("Edit the component", vec![op.clone()])).map_err(|e| format!("{op:?}: {e}"))?;
            }
        }
        Ok(())
    }

    fn assert_instances_mirror(doc: &Document) {
        assert_sound(doc);
        check_instances(doc).unwrap_or_else(|e| panic!("{e}\n{}", doc.to_json()));
    }

    /// Every mix of picks, up to seven choices, on top of what `both_ways` checks.
    fn every_mix(base: &Document, main: &Document, branch: &Document, mut check: impl FnMut(&Merged, &BTreeMap<String, Side>)) -> Merged {
        let merge = |picks: &BTreeMap<String, Side>| merge(base, main, branch, picks)
            .unwrap_or_else(|e| panic!("{e}: {picks:?}\nmain {}\nbranch {}", main.to_json(), branch.to_json()));
        let review = merge(&BTreeMap::new());
        for mix in 0..1_usize << review.conflicts.len().min(7) {
            let picks: BTreeMap<_, _> = review.conflicts.iter().enumerate()
                .map(|(i, c)| (c.id.clone(), if mix >> (i % 7) & 1 == 1 { Side::Branch } else { Side::Main })).collect();
            let merged = merge(&picks);
            assert_eq!(merged.conflicts, review.conflicts, "{picks:?}");
            assert!(merged.unresolved.is_empty(), "{picks:?}");
            check(&merged, &picks);
        }
        review
    }

    #[test]
    fn a_template_frame_that_comes_back_comes_back_in_every_instance() {
        let base = board_with_panels();
        let moved = edit(&base, vec![to("a", Some("b"))]);
        // The deleting side also uses the component once more, so that copy never had `b`.
        let deleted = edit(&base, vec![delete("b"), panel("three", "home", 9.0)]);
        for (main, branch) in [(&deleted, &moved), (&moved, &deleted)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, ["node:a:parentId"], "the choice is the component's, not each copy's");
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!(doc.instances["one-use"], side.instances["one-use"]);
                assert_eq!(parent(doc, "one-a"), parent(side, "one-a"));
                let note = doc.instances["three-use"].bindings.values().any(|template| template == "note");
                assert_eq!(note, side.nodes.contains_key("note"), "the new use follows the component too");
            }
        }
    }

    #[test]
    fn opposite_template_moves_are_one_choice_that_every_instance_follows() {
        let base = board_with_panels();
        let main = edit(&base, vec![to("a", Some("b"))]);
        let branch = edit(&base, vec![to("b", Some("a"))]);
        let review = every_mix(&base, &main, &branch, |merged, _| assert_instances_mirror(&merged.document));
        assert_eq!(review.unresolved, ["node:a:parentId"]);
        let (kept_main, took_branch) = both_ways(&base, &main, &branch);
        assert_eq!(kept_main.document.nodes, main.nodes);
        assert_eq!(took_branch.document.nodes, branch.nodes);
        let reordered = edit(&kept_main.document, vec![Operation::NodeMove { id: "a".into(), parent_id: Some("b".into()), order: 0.5 }]);
        assert_instances_mirror(&reordered);
        assert_eq!(parent(&reordered, "one-a").as_deref(), Some("one-b"));
        assert_eq!(parent(&reordered, "one-b").as_deref(), Some("one"));
    }

    #[test]
    fn editing_a_component_never_asks_about_its_copies() {
        let base = board_with_panels();
        let edited = edit(&base, vec![retext("text"), to("a", Some("b")), insert(words("extra", "a", 3.0))]);
        let deleted = edit(&base, vec![Operation::InstanceDelete { id: "one-use".into() }]);
        for (main, branch) in [(&edited, &deleted), (&deleted, &edited)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert!(review.conflicts.is_empty(), "{:?}", review.unresolved);
            assert!(!review.document.nodes.contains_key("one") && review.document.instances.contains_key("two-use"));
        }
        // A layer added to the component reaches an instance the other side added meanwhile.
        let used = edit(&base, vec![panel("three", "home", 9.0)]);
        for (main, branch) in [(&edited, &used), (&used, &edited)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(&merged.document);
        }
    }

    #[test]
    fn an_override_on_a_deleted_template_layer_is_a_conflict() {
        let base = board_with_panels();
        let overridden = |doc: &Document, text: &str| edit(doc, vec![Operation::InstanceSetOverride {
            instance_id: "one-use".into(), id: "one-note".into(), value: crate::Override::Text { text: text.into() },
        }]);
        // Whether the override is new or changed, deleting the layer under it would lose it.
        for base in [base.clone(), overridden(&base, "First")] {
            let changed = overridden(&base, "Mine");
            let deleted = edit(&base, vec![delete("b")]);
            for (main, branch) in [(&changed, &deleted), (&deleted, &changed)] {
                let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
                assert_eq!(review.unresolved, ["instance:one-use:overrides.one-note"]);
                let (kept_main, took_branch) = both_ways(&base, main, branch);
                for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                    assert_eq!(doc.nodes, side.nodes);
                    assert_eq!(doc.instances["one-use"].bindings, side.instances["one-use"].bindings);
                    assert_eq!(doc.node_html("one").contains("Mine"), *side == changed);
                }
            }
        }
    }

    #[test]
    fn a_layer_kept_in_a_slot_keeps_the_slot() {
        let base = board_with_panels();
        let moved = edit(&base, vec![to("card", Some("two-tray"))]);
        let nested = edit(&base, vec![insert(layer("inner", Some("b"), 5.0)), to("tray", Some("inner")), to("card", Some("two-tray"))]);
        let recoloured = edit(&base, vec![Operation::NodePatch {
            id: "chip".into(), patch: NodePatch::Element { tag: Some("i".into()), attributes: Default::default(), styles: Default::default() },
        }]);
        for (kept, choice) in [(&moved, "node:card:parentId"), (&nested, "node:card:parentId"), (&recoloured, "node:chip:$")] {
            let unused = ["one-use", "two-use"].map(|id| Operation::InstanceDelete { id: id.into() }).to_vec();
            for gone in [vec![delete("tray")], unused, vec![delete("b"), delete("tray")]] {
                let deleted = edit(&base, gone);
                for (main, branch) in [(kept, &deleted), (&deleted, kept)] {
                    let review = every_mix(&base, main, branch, |merged, picks| {
                        assert_instances_mirror(&merged.document);
                        let keeper = if std::ptr::eq(main, kept) { Side::Main } else { Side::Branch };
                        let id = choice.split(':').nth(1).expect("target");
                        if picks[choice] == keeper { assert_eq!(parent(&merged.document, id), parent(kept, id)); }
                    });
                    assert!(review.unresolved.iter().any(|id| id == choice), "{:?}", review.unresolved);
                }
            }
        }
    }

    #[test]
    fn copies_come_back_with_what_the_instance_put_in_them() {
        let text = |id: &str, text: &str| Operation::InstanceSetOverride {
            instance_id: "one-use".into(), id: id.into(), value: crate::Override::Text { text: text.into() },
        };
        let base = edit(&board_with_panels(), vec![to("tray", Some("b")), text("one-note", "First")]);
        // With the template frame they are in: the note's own text, and the chip in the tray.
        let moved = edit(&base, vec![to("a", Some("b"))]);
        // With the whole instance.
        let edited = edit(&base, vec![text("one-text", "Mine")]);
        for (kept, gone, choice) in [
            (&moved, delete("b"), "node:a:parentId"),
            (&edited, Operation::InstanceDelete { id: "one-use".into() }, "instance:one-use:$"),
        ] {
            let deleted = edit(&base, vec![gone]);
            for (main, branch) in [(kept, &deleted), (&deleted, kept)] {
                let (kept_main, took_branch) = both_ways(&base, main, branch);
                assert_eq!(kept_main.unresolved, [choice]);
                let doc = if main == kept { &kept_main.document } else { &took_branch.document };
                assert_eq!((&doc.nodes, &doc.instances), (&kept.nodes, &kept.instances));
            }
        }
    }

    #[test]
    fn an_instance_that_comes_back_follows_the_component_as_it_is_now() {
        let base = board_with_panels();
        let edited = edit(&base, vec![Operation::InstanceSetOverride {
            instance_id: "one-use".into(), id: "one-text".into(), value: crate::Override::Text { text: "Mine".into() },
        }]);
        let deleted = edit(&base, vec![Operation::InstanceDelete { id: "one-use".into() }, delete("b")]);
        for (main, branch) in [(&edited, &deleted), (&deleted, &edited)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, ["instance:one-use:$"]);
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for doc in [&kept_main.document, &took_branch.document] {
                assert!(!doc.nodes.contains_key("b"), "nobody asked for `b` back");
            }
        }
    }

    #[test]
    fn an_override_in_a_new_instance_is_a_choice_when_its_layer_is_deleted() {
        let base = board_with_panels();
        let used = |parent: &str| vec![
            panel("three", parent, 9.0),
            Operation::InstanceSetOverride { instance_id: "three-use".into(), id: "three-note".into(), value: crate::Override::Text { text: "Mine".into() } },
        ];
        let overridden = edit(&base, used("home"));
        let deleted = edit(&base, vec![delete("b")]);
        for (main, branch) in [(&deleted, &overridden), (&overridden, &deleted)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, ["instance:three-use:overrides.three-note"]);
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!(doc.nodes.contains_key("note"), *side == overridden, "the override needs its template layer");
                assert_eq!(doc.node_html("three").contains("Mine"), *side == overridden);
                assert_eq!(parent(doc, "three").as_deref(), Some("home"), "the instance itself stays either way");
            }
        }
        // An instance added inside a frame the other side deleted follows it out, overrides and all.
        let base = edit(&base, vec![insert(layer("shelf", None, 9.0))]);
        let (overridden, deleted) = (edit(&base, used("shelf")), edit(&base, vec![delete("shelf"), delete("b")]));
        for (main, branch) in [(&deleted, &overridden), (&overridden, &deleted)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_eq!((&merged.document.nodes, &merged.document.instances), (&deleted.nodes, &deleted.instances));
        }
    }

    #[test]
    fn edits_to_a_nested_instance_are_a_choice_when_its_place_in_the_template_is_deleted() {
        let base = board_with_badges();
        let used = edit(&base, vec![panel("three", "home", 9.0)]);
        let inner = used.instance_rooted_at("three-badge").expect("nested instance").id.clone();
        let overridden = edit(&used, vec![Operation::InstanceSetOverride {
            instance_id: inner.clone(), id: "three-badge-word".into(), value: crate::Override::Text { text: "Mine".into() },
        }]);
        let deleted = edit(&base, vec![Operation::InstanceDelete { id: "nested".into() }, Operation::ComponentDelete { id: "q".into() }]);
        for (main, branch) in [(&deleted, &overridden), (&overridden, &deleted)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, [format!("instance:{inner}:$")]);
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!(doc.node_html("three").contains("Mine"), *side == overridden);
                assert_eq!(doc.components.contains_key("q"), *side == overridden);
            }
        }
        // Keeping the edits to one of two brings the place in the template back, so both are there.
        let root = base.bound_clone("one-use", "badge").expect("copy");
        let other = base.instance_rooted_at(&root).expect("nested instance").id.clone();
        let both = edit(&overridden, vec![Operation::InstanceSetOverride {
            instance_id: other.clone(), id: format!("{root}-word"), value: crate::Override::Text { text: "Mine too".into() },
        }]);
        for (main, branch) in [(&deleted, &both), (&both, &deleted)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let kept = picks.values().any(|side| [main, branch][usize::from(*side == Side::Branch)] == &both);
                assert_eq!([&inner, &other].map(|id| doc.instances.contains_key(id)), [kept; 2]);
            });
            let listed: std::collections::BTreeSet<String> = review.unresolved.into_iter().collect();
            assert_eq!(listed, [&inner, &other].map(|id| format!("instance:{id}:$")).into());
        }
        for (main, branch) in [(&deleted, &used), (&used, &deleted)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "a nested instance nobody touched just goes: {:?}", merged.unresolved);
            assert_instances_mirror(&merged.document);
        }
    }

    #[test]
    fn competing_slots_reuse_the_copies_the_instances_have() {
        let text = |id: &str, text: &str| Operation::NodePatch { id: id.into(), patch: NodePatch::Text { text: text.into() } };
        let base = edit(&board_with_panels(), vec![Operation::InstanceSetOverride {
            instance_id: "two-use".into(), id: "two-note".into(), value: crate::Override::Text { text: "First".into() },
        }]);
        let a = edit(&base, vec![slots("p", &["tray", "a"])]);
        let b = edit(&base, vec![slots("p", &["tray", "b"])]);
        for (main, branch) in [(&a, &b), (&b, &a)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, ["component:p:props"]);
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!((&doc.nodes, &doc.instances), (&side.nodes, &side.instances));
            }
        }
        // An override that says what the template says still does once the template changes.
        let pinned = edit(&base, vec![Operation::InstanceSetOverride {
            instance_id: "one-use".into(), id: "one-note".into(), value: crate::Override::Text { text: "note".into() },
        }]);
        let retold = edit(&pinned, vec![text("note", "Told"), slots("p", &["tray", "a"])]);
        let freed = edit(&pinned, vec![slots("p", &["tray", "b"])]);
        for (main, branch) in [(&retold, &freed), (&freed, &retold)] {
            let (kept_main, took_branch) = both_ways(&pinned, main, branch);
            let doc = if *main == retold { &kept_main.document } else { &took_branch.document };
            assert_eq!((&doc.nodes, &doc.instances), (&retold.nodes, &retold.instances));
        }
        // What the branch did with the note while it was the instance's own is not lost when the
        // pick makes it a copy again: a new text is an override, and one it took elsewhere stays there.
        let edits = [
            (vec![slots("p", &["tray", "b"]), text("one-note", "Mine")], "Mine", 1),
            (vec![slots("p", &["tray", "b"]), to("one-note", Some("one-tray")), text("one-note", "Mine")], "Mine", 1),
            (vec![slots("p", &["tray", "b"]), to("one-note", Some("card")), text("one-note", "Mine")], "note", 2),
            (vec![slots("p", &["tray", "b"]), delete("one-note"), delete("two-note")], "note", 1),
        ];
        for (ops, shown, notes) in edits {
            let branch = edit(&base, ops);
            let review = every_mix(&base, &a, &branch, |merged, picks| {
                assert_instances_mirror(&merged.document);
                if picks["component:p:props"] == Side::Branch { assert_eq!(merged.document.nodes, branch.nodes); }
            });
            assert_eq!(review.unresolved, ["component:p:props"]);
            let doc = &review.document;
            let copies: Vec<&String> = doc.instances["one-use"].bindings.iter().filter(|(_, template)| *template == "note").map(|(live, _)| live).collect();
            assert_eq!(copies.len(), 1, "one copy of the note: {copies:?}");
            assert_eq!(parent(doc, copies[0]).as_deref(), Some("one-b"));
            assert!(matches!(&doc.nodes[copies[0].as_str()], Node::Text(t) if t.text == shown), "{:?}", doc.nodes[copies[0].as_str()]);
            let texts = |doc: &Document| doc.nodes.values().filter(|node| matches!(node, Node::Text(t) if t.text == "Mine" || t.text == "note")).count();
            assert_eq!(texts(doc), notes + 1, "no copy beside the template's own and what the branch made of it");
            assert_eq!(doc.instances["two-use"], a.instances["two-use"], "the other instance never changed");
        }
    }

    #[test]
    fn a_template_edit_in_a_new_slot_is_one_choice_for_every_instance() {
        let text = |text: &str| Operation::NodePatch { id: "note".into(), patch: NodePatch::Text { text: text.into() } };
        let base = board_with_panels();
        let branch = edit(&base, vec![text("Theirs"), slots("p", &["tray", "b"])]);
        let plain = edit(&base, vec![text("Ours")]);
        let slotted = edit(&base, vec![text("Ours"), slots("p", &["tray", "a"])]);
        for (main, listed) in [(&plain, vec!["node:note:text"]), (&slotted, vec!["component:p:props", "node:note:text"])] {
            for (main, branch) in [(main, &branch), (&branch, main)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let picked = [main, branch][usize::from(picks["node:note:text"] == Side::Branch)];
                    for id in ["note", "one-note", "two-note"] { assert_eq!(doc.nodes[id], picked.nodes[id], "{picks:?}"); }
                });
                let mut unresolved = review.unresolved;
                unresolved.sort();
                assert_eq!(unresolved, listed);
            }
        }
    }

    #[test]
    fn a_layer_an_instance_had_as_a_copy_is_not_copied_in_again() {
        let mine = || Operation::NodePatch { id: "one-note".into(), patch: NodePatch::Text { text: "Mine".into() } };
        let one_note = |doc: &Document| {
            assert_instances_mirror(doc);
            let copies: Vec<&String> = doc.instances["one-use"].bindings.iter().filter(|(_, template)| *template == "note").map(|(live, _)| live).collect();
            assert_eq!(copies, ["one-note"]);
            assert_eq!(doc.node_html("one-b").matches("</").count(), 1, "nothing beside it: {}", doc.node_html("one-b"));
            assert!(doc.node_html("one-b").contains("Mine"));
        };
        // One side deleted the whole instance, and the pick keeps it with that side's slots.
        let base = board_with_panels();
        let deleted = edit(&base, vec![slots("p", &["tray", "a"]), Operation::InstanceDelete { id: "one-use".into() }]);
        let edited = edit(&base, vec![slots("p", &["tray", "b"]), mine()]);
        for (main, branch) in [(&deleted, &edited), (&edited, &deleted)] {
            let mut kept = 0;
            every_mix(&base, main, branch, |merged, _| {
                let doc = &merged.document;
                if doc.nodes.contains_key("one") && doc.components["p"].slot_targets().any(|slot| slot == "a") {
                    one_note(doc);
                    kept += 1;
                }
            });
            assert!(kept > 0, "a mix keeps the instance with the other side's slots");
        }
        // An override that says what the template says comes back as well.
        let text = |id: &str, text: &str| Operation::InstanceSetOverride { instance_id: "one-use".into(), id: id.into(), value: crate::Override::Text { text: text.into() } };
        let pinned = edit(&base, vec![text("one-note", "note")]);
        let deleted = edit(&pinned, vec![slots("p", &["tray", "a"]), Operation::InstanceDelete { id: "one-use".into() }]);
        let edited = edit(&pinned, vec![slots("p", &["tray", "b"]), text("one-text", "Mine")]);
        let mut kept = 0;
        every_mix(&pinned, &deleted, &edited, |merged, _| {
            let doc = &merged.document;
            if let Some(inst) = doc.instances.get("one-use").filter(|_| doc.components["p"].slot_targets().any(|slot| slot == "a")) {
                assert_eq!(inst.overrides["one-note"], pinned.instances["one-use"].overrides["one-note"]);
                kept += 1;
            }
        });
        assert!(kept > 0);
        // One side took a slot back that was there before the branch.
        let slotted = board_with_panels().apply(&Transaction::new("Slot", vec![slots("p", &["tray", "b"])])).expect("slot");
        let undone = slotted.document.apply(&slotted.inverse).expect("undo").document;
        let edited = edit(&slotted.document, vec![mine()]);
        for (main, branch) in [(&undone, &edited), (&edited, &undone)] {
            let (merged, _) = both_ways(&slotted.document, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            one_note(&merged.document);
        }
    }

    #[test]
    fn a_detached_instance_that_comes_back_has_its_nested_instances() {
        let base = board_with_badges();
        let detached = detach(&base, "one-use");
        let overridden = edit(&base, vec![Operation::InstanceSetOverride {
            instance_id: "one-use".into(), id: "one-note".into(), value: crate::Override::Text { text: "Mine".into() },
        }]);
        for (main, branch) in [(&detached, &overridden), (&overridden, &detached)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_instances_mirror(doc);
                assert_eq!(doc.instances, side.instances);
            }
        }
    }

    #[test]
    fn instances_follow_a_nested_instance_that_became_a_plain_layer() {
        let base = board_with_badges();
        let use_panel = || panel("three", "home", 9.0);
        let mine = |doc: &Document, badge: &str| Operation::InstanceSetOverride {
            instance_id: doc.instance_rooted_at(badge).expect("nested instance").id.clone(), id: format!("{badge}-word"), value: crate::Override::Text { text: "Mine".into() },
        };
        let replace = || vec![Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some("b"), 3.0))];
        // A slot lets a side take the instance in it apart, which only touches the template.
        let slotted = edit(&edit(&base, vec![slots("p", &["tray", "b"])]), replace());
        let used = edit(&base, vec![slots("p", &["tray", "a"]), use_panel()]);
        let old = base.bound_clone("one-use", "badge").expect("copy");
        for (side, edited) in [(&edit(&base, replace()), "three-badge"), (&slotted, "three-badge"), (&slotted, old.as_str())] {
            let overridden = edit(&used, vec![mine(&used, edited)]);
            let choice = format!("instance:{}:$", overridden.instance_rooted_at(edited).expect("nested instance").id);
            for (plain, nested) in [(side, &used), (side, &overridden)] {
                for (main, branch) in [(plain, nested), (nested, plain)] {
                    let review = every_mix(&base, main, branch, |merged, picks| {
                        let doc = &merged.document;
                        assert_instances_mirror(doc);
                        let keeper = if std::ptr::eq(main, nested) { Side::Main } else { Side::Branch };
                        if picks.get(&choice) == Some(&keeper) { assert!(doc.node_html(edited).contains("Mine"), "{picks:?}"); }
                    });
                    assert_eq!(review.unresolved.contains(&choice), std::ptr::eq(nested, &overridden), "{:?}", review.unresolved);
                }
            }
        }
        // Without another slot to pick, the instances own what is in theirs, and nothing is a choice.
        let used = edit(&base, vec![use_panel()]);
        let overridden = edit(&used, vec![mine(&used, "three-badge")]);
        for (main, branch) in [(&slotted, &overridden), (&overridden, &slotted)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert!(merged.document.node_html("three-badge").contains("Mine"));
            assert!(merged.document.instance_rooted_at("three-badge").is_some());
        }
    }

    #[test]
    fn an_instance_kept_with_an_override_brings_back_the_new_layer_it_is_on() {
        let base = board_with_panels();
        let added = edit(&base, vec![insert(words("new", "a", 5.0))]);
        let copy = added.bound_clone("one-use", "new").expect("copy");
        let added = edit(&added, vec![Operation::InstanceSetOverride { instance_id: "one-use".into(), id: copy, value: crate::Override::Text { text: "Mine".into() } }]);
        let deleted = edit(&base, vec![Operation::InstanceDelete { id: "one-use".into() }, delete("a")]);
        for (main, branch) in [(&deleted, &added), (&added, &deleted)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, ["instance:one-use:$"]);
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!(doc.nodes, side.nodes);
            }
        }
    }

    #[test]
    fn an_edited_nested_instance_brings_back_its_place_in_the_template() {
        let base = board_with_badges();
        let root = base.bound_clone("one-use", "badge").expect("copy");
        let nested = base.instance_rooted_at(&root).expect("nested instance").id.clone();
        // The branch takes the template's own instance apart, which its new slot lets it do, and
        // edits the one it has in `one`. Main deletes `one`.
        let branch = edit(&edit(&base, vec![slots("p", &["tray", "b"])]), vec![
            Operation::InstanceSetOverride { instance_id: nested.clone(), id: format!("{root}-word"), value: crate::Override::Text { text: "Mine".into() } },
            Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some("b"), 3.0)),
        ]);
        let main = edit(&base, vec![slots("p", &["tray", "a"]), Operation::InstanceDelete { id: "one-use".into() }]);
        for (main, branch, ours) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let kept = picks[&format!("instance:{nested}:$")] != ours;
                assert_eq!(doc.nodes.contains_key(&root) && doc.node_html(&root).contains("Mine"), kept, "{picks:?}");
                assert_eq!(doc.instances.contains_key("nested"), kept && picks["component:p:props"] == ours, "{picks:?}");
            });
            assert_eq!(review.unresolved.len(), 2, "{:?}", review.unresolved);
        }
        // Not where the instances own what is there, also when the component itself comes back for it.
        let main = edit(&base, vec![
            Operation::InstanceDelete { id: "one-use".into() }, Operation::InstanceDelete { id: "two-use".into() }, Operation::ComponentDelete { id: "p".into() },
        ]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            let mut kept = 0;
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert!(!doc.instances.contains_key("nested"), "{picks:?}");
                kept += usize::from(doc.nodes.contains_key(&root));
            });
            assert!(kept > 0);
        }
        // Not one that was taken out of its instance: that has no place there.
        let main = edit(&base, vec![slots("p", &["tray", "a"])]);
        let branch = edit(&branch, vec![to(&root, Some("card"))]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            let review = every_mix(&base, main, branch, |merged, _| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(parent(doc, &root).as_deref(), Some("card"));
                assert!(doc.node_html(&root).contains("Mine"));
                assert!(!doc.instances.contains_key("nested"));
            });
            assert_eq!(review.unresolved, ["component:p:props"]);
        }
    }

    #[test]
    fn a_nested_instance_taken_apart_with_its_template_is_no_copy() {
        let base = board_with_badges();
        let root = base.bound_clone("one-use", "badge").expect("copy");
        let nested = base.instance_rooted_at(&root).expect("nested instance").id.clone();
        let ink = |value: &str| crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some(value.to_owned()))].into() };
        let main = edit(&base, vec![slots("p", &["tray", "b"])]);
        let main = detach(&detach(&main, &nested), "nested");
        let main = edit(&main, vec![Operation::NodePatch { id: "badge".into(), patch: NodePatch::Element {
            tag: None, attributes: Default::default(), styles: [("--ink".to_owned(), Some("m".to_owned()))].into(),
        } }]);
        let branch = edit(&base, vec![slots("p", &["tray", "a"]), Operation::InstanceSetOverride { instance_id: nested.clone(), id: root.clone(), value: ink("n") }]);
        for (main, branch, theirs) in [(&main, &branch, Side::Branch), (&branch, &main, Side::Main)] {
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_sound(doc);
                if picks[&format!("instance:{nested}:$")] == theirs && picks["component:p:props"] == theirs {
                    assert_instances_mirror(doc);
                    assert_eq!(doc.bound_clone("one-use", "badge").as_ref(), Some(&root));
                    assert!(doc.node_html(&root).contains("--ink"), "{}", doc.node_html(&root));
                }
            });
        }
        // What was in it is the instance's own then, and stays with what was done to it.
        let edited = edit(&main, vec![Operation::NodePatch { id: format!("{root}-word"), patch: NodePatch::Text { text: "Mine".into() } }]);
        for other in [edit(&base, vec![slots("p", &["tray", "a"])]), edit(&base, vec![slots("p", &["tray", "badge"])])] {
            for (main, branch) in [(&edited, &other), (&other, &edited)] {
                every_mix(&base, main, branch, |merged, picks| {
                    assert_sound(&merged.document);
                    assert!(merged.document.node_html(&root).contains("Mine"), "{picks:?}");
                });
            }
        }
        // Taking only the instance's own apart leaves the instance those layers, whatever is picked.
        let own = edit(&base, vec![slots("p", &["tray", "b"])]);
        let own = edit(&detach(&own, &nested), vec![Operation::NodePatch { id: format!("{root}-word"), patch: NodePatch::Text { text: "Mine".into() } }]);
        let other = edit(&base, vec![slots("p", &["tray", "a"])]);
        for (main, branch) in [(&own, &other), (&other, &own)] {
            every_mix(&base, main, branch, |merged, _| {
                assert_sound(&merged.document);
                assert!(merged.document.node_html(&root).contains("Mine"));
            });
        }
    }

    #[test]
    fn a_nested_instance_kept_for_its_settings_brings_back_its_place_in_the_template() {
        let size = PropDef { name: "size".into(), kind: PropKind::Variant { options: vec!["s".into(), "l".into()], default: "s".into() } };
        let base = edit(&board_with_badges(), vec![Operation::ComponentSetProps { id: "q".into(), props: vec![size] }]);
        let used = edit(&base, vec![panel("three", "home", 9.0)]);
        let nested = used.instance_rooted_at("three-badge").expect("nested instance").id.clone();
        let set = edit(&used, vec![Operation::InstanceSetProps { instance_id: nested.clone(), props: [("size".to_owned(), Some(crate::components::PropValue::Text("l".into())))].into() }]);
        let deleted = edit(&base, vec![Operation::InstanceDelete { id: "nested".into() }]);
        for (main, branch) in [(&deleted, &set), (&set, &deleted)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, [format!("instance:{nested}:$")]);
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!(doc.nodes.contains_key("three-badge"), *side == set);
                assert_eq!(doc.nodes.contains_key("badge"), *side == set);
            }
        }
    }

    #[test]
    fn a_nested_instance_deleted_from_a_slot_stays_deleted() {
        let base = board_with_badges();
        let root = base.bound_clone("one-use", "badge").expect("copy");
        let nested = base.instance_rooted_at(&root).expect("nested instance").id.clone();
        let deleted = edit(&edit(&base, vec![slots("p", &["b"])]), vec![Operation::InstanceDelete { id: nested }]);
        let edited = edit(&base, vec![retext("label")]);
        for (main, branch) in [(&deleted, &edited), (&edited, &deleted)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_eq!((&merged.document.nodes, &merged.document.instances), (&edit(&deleted, vec![retext("label")]).nodes, &deleted.instances));
        }
    }

    #[test]
    fn what_a_side_made_of_a_copy_in_its_slot_survives_the_other_sides_slots() {
        let some = |key: &str, value: Option<&str>| std::collections::BTreeMap::from([(key.to_owned(), value.map(str::to_owned))]);
        let titled = |title: &str| Operation::InstanceSetOverride {
            instance_id: "one-use".into(), id: "one-a".into(), value: crate::Override::Attributes { attributes: some("title", Some(title)), properties: Default::default() },
        };
        // Another tag is nothing an override can say, so the layer stays the instance's own.
        let base = board_with_panels();
        let main = edit(&base, vec![slots("p", &["tray", "b"])]);
        let section = NodePatch::Element { tag: Some("section".into()), attributes: Default::default(), styles: Default::default() };
        let branch = edit(&base, vec![slots("p", &["t"]), Operation::NodePatch { id: "one-a".into(), patch: section }]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            every_mix(&base, main, branch, |merged, _| {
                assert_sound(&merged.document);
                assert_eq!(merged.document.element("one-a").map(|e| e.tag.as_str()), Some("section"));
            });
        }
        // Taking an attribute off leaves an attribute override, so the other side's value can be picked.
        let base = edit(&base, vec![titled("First")]);
        let main = edit(&base, vec![slots("p", &["tray", "b"]), titled("Second")]);
        let bare = NodePatch::Element { tag: None, attributes: some("title", None), styles: some("--ink", Some("n")).into_iter().map(|(k, v)| (k.into(), v)).collect() };
        let branch = edit(&base, vec![slots("p", &["t"]), Operation::NodePatch { id: "one-a".into(), patch: bare }]);
        for (main, branch, ours) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let e = merged.document.element("one-a").expect("layer");
                assert_eq!(e.styles.get("--ink").map(String::as_str), Some("n"), "{picks:?}");
                let second = picks["instance:one-use:overrides.one-a.attributes.title"] == ours;
                assert_eq!(e.attributes.get("title").map(String::as_str), second.then_some("Second"), "{picks:?}");
            });
            assert_eq!(review.unresolved.len(), 2, "{:?}", review.unresolved);
        }
    }

    #[test]
    fn a_nested_instance_both_sides_removed_comes_back_where_a_kept_one_needs_it() {
        let base = board_with_badges();
        let root = base.bound_clone("one-use", "badge").expect("copy");
        let nested = base.instance_rooted_at(&root).expect("nested instance").id.clone();
        let text = |id: &str, live: String, text: &str| Operation::InstanceSetOverride { instance_id: id.into(), id: live, value: crate::Override::Text { text: text.into() } };
        let base = edit(&base, vec![text(&nested, format!("{root}-word"), "First")]);
        let ink = crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some("m".to_owned()))].into() };
        let styled = edit(&base, vec![Operation::InstanceSetOverride { instance_id: "nested".into(), id: "badge".into(), value: ink }]);
        let detached = detach(&detach(&styled, "one-use"), &nested);
        let deleted = edit(&base, vec![Operation::InstanceDelete { id: "nested".into() }, text("one-use", "one-text".into(), "Mine")]);
        for (main, branch, theirs) in [(&detached, &deleted, Side::Branch), (&deleted, &detached, Side::Main)] {
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_sound(doc);
                if picks["instance:one-use:$"] == theirs && picks["instance:nested:$"] != theirs {
                    assert_instances_mirror(doc);
                    assert_eq!(doc.instance_rooted_at(&root).map(|inst| &inst.id), Some(&nested));
                    assert!(doc.node_html(&root).contains("First"), "with what was set on it before: {}", doc.node_html(&root));
                }
            });
        }
    }

    #[test]
    fn a_kept_instance_leaves_what_nobody_changed_to_the_other_side() {
        let text = |id: &str, text: &str| Operation::InstanceSetOverride { instance_id: "one-use".into(), id: id.into(), value: crate::Override::Text { text: text.into() } };
        let base = edit(&board_with_panels(), vec![text("one-note", "First")]);
        let edited = edit(&base, vec![text("one-text", "Mine")]);
        let deleted = edit(&base, vec![Operation::InstanceDelete { id: "one-use".into() }, delete("b")]);
        for (main, branch) in [(&deleted, &edited), (&edited, &deleted)] {
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            let doc = if *main == edited { &kept_main.document } else { &took_branch.document };
            assert_instances_mirror(doc);
            assert!(doc.node_html("one").contains("Mine"));
            assert!(!doc.nodes.contains_key("b"), "the override on the note is no edit, so the deletion of its frame stands");
        }
    }

    #[test]
    fn a_parent_choice_cannot_hide_a_nested_instance_replacement_conflict() {
        let base = board_with_badges();
        let replaced = edit(&edit(&base, vec![to("badge", Some("a")), slots("p", &["tray", "a"])]), vec![
            Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some("a"), 3.0)),
        ]);
        let used = edit(&base, vec![to("badge", Some("t")), panel("three", "home", 9.0)]);
        let nested = used.instance_rooted_at("three-badge").expect("nested instance").id.clone();
        let mine = crate::Override::Text { text: "Mine".into() };
        let used = edit(&used, vec![Operation::InstanceSetOverride { instance_id: nested.clone(), id: "three-badge-word".into(), value: mine }]);
        let choice = format!("instance:{nested}:$");
        for (main, branch, theirs) in [(&replaced, &used, Side::Branch), (&used, &replaced, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                if picks[&choice] == theirs { assert!(doc.node_html("three-badge").contains("Mine"), "{picks:?}"); }
                let frame = if picks["node:badge:parentId"] == theirs { "t" } else { "a" };
                assert_eq!(parent(doc, "badge").as_deref(), Some(frame), "{picks:?}");
                for root in ["one", "two", "three"] {
                    let inside = if frame == "t" { root.to_owned() } else { format!("{root}-a") };
                    let known = [format!("{root}-a"), format!("{root}-b"), format!("{root}-tray")];
                    let badges = doc.nodes.values().filter(|node| node.parent_id() == Some(&inside) && matches!(node, Node::Element(_)) && !known.contains(&node.id().to_owned())).count();
                    assert_eq!(badges, 1, "one badge in `{inside}`, where the template has it: {picks:?} {}", doc.node_html(root));
                }
            });
            let listed: std::collections::BTreeSet<String> = review.unresolved.into_iter().collect();
            assert_eq!(listed, ["node:badge:parentId".to_owned(), choice.clone()].into(), "one template move is one choice, not one for each instance");
        }
    }

    #[test]
    fn a_layer_moved_in_a_template_is_one_choice_whatever_slots_the_sides_add() {
        let base = board_with_panels();
        let slotted = edit(&base, vec![to("note", Some("a")), slots("p", &["tray", "a"])]);
        let moved = edit(&base, vec![to("note", Some("t"))]);
        let owned = |doc: &Document| edit(doc, vec![to("one-note", Some("one-tray"))]);
        for (slotted, own) in [(&slotted, false), (&owned(&slotted), true)] {
            for (main, branch, theirs) in [(slotted, &moved, Side::Branch), (&moved, slotted, Side::Main)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let bound = picks["node:note:parentId"] == theirs;
                    // The one the side moved itself keeps that place while it is the instance's own.
                    assert_eq!(parent(doc, "one-note").as_deref(), Some(if bound { "one" } else if own { "one-tray" } else { "one-a" }), "{picks:?}");
                    assert_eq!(parent(doc, "two-note").as_deref(), Some(if bound { "two" } else { "two-a" }), "{picks:?}");
                });
                assert_eq!(review.unresolved, ["node:note:parentId"]);
            }
        }
    }

    /// Makes the layers of instance `id` layers of their own.
    fn detach(doc: &Document, id: &str) -> Document {
        let layers = clipboard::Layers::standalone(doc, std::slice::from_ref(&doc.instances[id].root_id), Some(id)).expect("layers");
        edit(doc, vec![Operation::InstanceDelete { id: id.into() }, layers.into_operation()])
    }

    /// Sets the text of layer `id` in the instance that binds it.
    /// `doc` with the ids that Sheet gave until copies were named after their template layers, which
    /// designs from then still have: ones that say nothing, for the copies of what was `added` to a
    /// template in the instances that `was` had, and for every record of a nested instance.
    fn named_by_chance(was: &Document, doc: &Document, added: &[&str]) -> Document {
        let (mut doc, mut layers) = (doc.clone(), std::collections::HashMap::new());
        let index = doc.index();
        for inst in doc.instances.values().filter(|inst| was.instances.contains_key(&inst.id)) {
            for (live, _) in inst.bindings.iter().filter(|(live, of)| **live != inst.root_id && added.contains(&of.as_str())) {
                let name = crate::new_id("element");
                for id in std::iter::once(live.clone()).chain(doc.descendants(&index, live)) {
                    if let Some(rest) = id.strip_prefix(live.as_str()).filter(|rest| rest.is_empty() || rest.starts_with('-')) {
                        layers.insert(id.clone(), format!("{name}{rest}"));
                    }
                }
            }
        }
        let records = doc.instances.keys().filter(|id| id.ends_with("-instance")).map(|id| (id.clone(), crate::new_id("instance"))).collect();
        doc.rename_layers(&layers, &records);
        doc
    }

    fn says(doc: &Document, id: &str, text: &str) -> Document {
        let inst = doc.instances.values().find(|inst| inst.bindings.contains_key(id)).expect("a copy").id.clone();
        edit(doc, vec![Operation::InstanceSetOverride { instance_id: inst, id: id.into(), value: crate::Override::Text { text: text.into() } }])
    }

    fn inks(doc: &Document, id: &str, ink: &str) -> Document {
        let inst = doc.instances.values().find(|inst| inst.bindings.contains_key(id)).expect("a copy").id.clone();
        let value = crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some(ink.to_owned()))].into() };
        edit(doc, vec![Operation::InstanceSetOverride { instance_id: inst, id: id.into(), value }])
    }

    #[test]
    fn a_template_layer_put_back_is_the_same_layer_in_every_instance() {
        use crate::interactions::{Action, Interaction, Trigger};
        let base = board_with_panels();
        let edited = says(&base, "one-text", "Mine");
        let again = edit(&edit(&base, vec![delete("a")]), vec![insert(layer("a", Some("t"), 1.0)), insert(words("text", "a", 1.0)), retext("text")]);
        let hidden = |again: &Document| {
            let two = again.bound_clone("two-use", "a").expect("copy");
            let hide = Action::SetAttribute { target: two.clone(), name: "hidden".into(), value: None };
            edit(again, vec![
                Operation::LayerSetState { id: two, state: crate::LayerState { locked: false, hidden: true } },
                Operation::InteractionAdd { id: "card".into(), interaction: Interaction { id: "hide".into(), trigger: Trigger::Click, action: hide } },
            ])
        };
        let older = named_by_chance(&base, &again, &["a", "text"]);
        assert!(!base.nodes.contains_key(&older.bound_clone("two-use", "a").expect("copy")), "its copies have other ids");
        let [again, older] = [&again, &older].map(hidden);
        for (main, branch) in [(&edited, &again), (&again, &edited), (&edited, &older), (&older, &edited)] {
            let (merged, _) = both_ways(&base, main, branch);
            let doc = &merged.document;
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(doc);
            let two = doc.bound_clone("two-use", "a").expect("copy");
            assert_eq!(main.bound_clone("two-use", "a").as_ref(), Some(&two), "a copy keeps the name it has on Main");
            assert!(doc.node_html("one").contains("Mine"), "{}", doc.node_html("one"));
            assert!(doc.layer_state(&two).hidden, "what a side set on its copy is kept under that name");
            assert!(matches!(&doc.interactions("card")[..], [Interaction { action: Action::SetAttribute { target, .. }, .. }] if *target == two));
        }
    }

    #[test]
    fn a_nested_instance_put_back_is_the_same_instance_in_every_other() {
        let base = board_with_badges();
        let [one, two] = ["one-use", "two-use"].map(|id| base.bound_clone(id, "badge").expect("copy"));
        let edited = says(&base, &format!("{one}-word"), "Mine");
        let again = edit(&edit(&base, vec![Operation::InstanceDelete { id: "nested".into() }]), vec![Operation::InstanceCreate {
            id: Some("again".into()), root_id: Some("badge".into()), component_id: "q".into(), parent_id: Some("b".into()),
            order: 3.0, props: Default::default(), slots: Default::default(),
        }]);
        let older = named_by_chance(&base, &again, &["badge"]);
        assert_ne!(older.bound_clone("two-use", "badge").expect("copy"), two);
        let [again, older] = [&again, &older].map(|again| says(again, &format!("{}-word", again.bound_clone("two-use", "badge").expect("copy")), "Theirs"));
        for (main, branch) in [(&edited, &again), (&again, &edited), (&edited, &older), (&older, &edited)] {
            let (merged, _) = both_ways(&base, main, branch);
            let doc = &merged.document;
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(doc);
            assert_eq!(doc.instances.len(), base.instances.len());
            for (root, text) in [("one", "Mine"), ("two", "Theirs")] {
                assert!(doc.node_html(root).contains(text), "{}", doc.node_html(root));
            }
        }
    }

    #[test]
    fn what_was_put_in_a_plain_layer_goes_next_to_the_instance_that_comes_back_there() {
        let base = board_with_badges();
        let one = base.bound_clone("one-use", "badge").expect("copy");
        let edited = says(&base, &format!("{one}-word"), "Mine");
        let plain = edit(&edit(&base, vec![Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some("b"), 3.0))]), vec![
            insert(layer("extra", Some("badge"), 1.0)), to("note", Some("badge")),
        ]);
        let own = plain.bound_clone("one-use", "badge").expect("copy");
        let plain = inks(&plain, &own, "red");
        let choice = format!("instance:{}:$", base.instance_rooted_at(&one).expect("nested instance").id);
        for (main, branch, theirs) in [(&edited, &plain, Side::Main), (&plain, &edited, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let kept = picks[&choice] == theirs;
                let badge = doc.bound_clone("one-use", "badge").expect("copy");
                assert_eq!(doc.nodes[&badge].as_element().and_then(|e| e.styles.get("--ink")).map(String::as_str), Some("red"), "the look of the plain copy stays with it");
                assert_eq!(doc.node_html(&badge).contains("Mine"), kept);
                for id in ["extra", "note"] {
                    assert_eq!(parent(doc, id).as_deref(), Some(if kept { "b" } else { "badge" }), "`{id}`");
                    assert!(!kept || doc.nodes[id].order() > doc.nodes["badge"].order(), "`{id}` goes after the instance it was in");
                }
                assert_eq!(doc.instance_rooted_at(&doc.bound_clone("two-use", "badge").expect("copy")).is_some(), kept);
            });
            assert_eq!(review.unresolved, std::slice::from_ref(&choice));
        }
    }

    #[test]
    fn a_nested_instance_holds_what_its_own_component_lets_it_hold() {
        let panels = |base: &Document| base.bound_clone("one-use", "badge").expect("copy");
        // The panel's slot is the plain layer that took the badge's place, so it goes with that.
        let base = board_with_badges();
        let one = panels(&base);
        let nested = base.instance_rooted_at(&one).expect("nested instance").id.clone();
        let edited = says(&base, &format!("{one}-word"), "Mine");
        let plain = edit(&base, vec![Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some("b"), 3.0)), slots("p", &["tray", "badge"])]);
        let plain = edit(&plain, vec![insert(layer("extra", Some(&panels(&plain)), 1.0))]);
        let open = edit(&inks(&base, &one, "red"), vec![slots("q", &["q-t"])]);
        for (edited, open) in [(&edited, false), (&open, true)] {
            for (main, branch, theirs) in [(edited, &plain, Side::Main), (&plain, edited, Side::Branch)] {
                every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept = picks[&format!("instance:{nested}:$")] == theirs;
                    assert_eq!(parent(doc, "extra"), if kept && !open { Some("home".into()) } else { Some(panels(doc)) });
                });
            }
        }
        // The badge's own slot stays.
        let base = edit(&board_with_badges(), vec![slots("q", &["q-t"])]);
        let filled = edit(&base, vec![insert(layer("extra", Some(&panels(&base)), 1.0))]);
        let edited = edit(&base, vec![retext("note")]);
        for (main, branch) in [(&filled, &edited), (&edited, &filled)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_eq!(parent(&merged.document, "extra"), Some(panels(&base)));
        }
    }

    #[test]
    fn an_instance_kept_after_a_side_detached_it_has_that_side_s_layers_next_to_it() {
        for frame in [Some("home"), None] {
            let base = edit(&board_with_panels(), vec![to("one", frame)]);
            let detached = edit(&detach(&base, "one-use"), vec![insert(layer("extra", Some("one-a"), 5.0))]);
            let edited = says(&base, "one-text", "Mine");
            for (main, branch, theirs) in [(&detached, &edited, Side::Branch), (&edited, &detached, Side::Main)] {
                every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept = picks["instance:one-use:$"] == theirs;
                    assert_eq!(parent(doc, "extra").as_deref(), if kept { frame } else { Some("one-a") });
                    assert_eq!(doc.roots.contains(&"extra".to_owned()), kept && frame.is_none());
                    assert_eq!(parent(doc, "chip").as_deref(), Some("one-tray"), "a slot holds the instance's own layers");
                });
            }
        }
    }

    #[test]
    fn a_detached_instance_does_not_undo_a_move_of_a_layer_that_was_its_own() {
        let base = board_with_panels();
        let detached = detach(&base, "one-use");
        let moved = edit(&edit(&base, vec![slots("p", &["tray", "a"])]), vec![to("one-text", Some("one-tray"))]);
        for (main, branch) in [(&detached, &moved), (&moved, &detached)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_eq!(parent(&merged.document, "one-text").as_deref(), Some("one-tray"));
        }
        // The template moving it on the other side is no move of that one, detached or not.
        let moved = edit(&base, vec![to("text", Some("b"))]);
        let placed = edit(&detached, vec![to("one-text", Some("card"))]);
        for (main, branch) in [(&placed, &moved), (&moved, &placed)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_eq!(parent(&merged.document, "one-text").as_deref(), Some("card"));
            assert_eq!(parent(&merged.document, "two-text").as_deref(), Some("two-b"));
        }
    }

    #[test]
    fn a_nested_instance_a_side_took_out_is_not_put_back_into_the_one_it_was_in() {
        let base = board_with_badges();
        let one = base.bound_clone("one-use", "badge").expect("copy");
        let nested = base.instance_rooted_at(&one).expect("nested instance").id.clone();
        let out = detach(&base, "one-use");
        let out = says(&edit(&out, vec![to(&one, Some("home"))]), &format!("{one}-word"), "Mine");
        assert!(out.instances.contains_key(&nested));
        let plain = edit(&base, vec![Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some("b"), 3.0))]);
        let plain = says(&plain, "one-text", "Theirs");
        for (main, branch, theirs) in [(&out, &plain, Side::Main), (&plain, &out, Side::Branch)] {
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert!(doc.node_html("home").contains("Theirs"));
                if picks[&format!("instance:{nested}:$")] == theirs { assert!(doc.node_html("home").contains("Mine"), "{picks:?} {}", doc.node_html("home")); }
            });
        }
    }

    #[test]
    fn what_a_side_put_in_a_copy_stays_there_when_the_template_goes_the_other_way() {
        let base = board_with_panels();
        let put = edit(&edit(&base, vec![slots("p", &["t"])]), vec![to("one-a", Some("one-b"))]);
        let moved = edit(&base, vec![to("b", Some("a"))]);
        for (main, branch) in [(&put, &moved), (&moved, &put)] {
            let (merged, _) = both_ways(&base, main, branch);
            let doc = &merged.document;
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(doc);
            assert_eq!([parent(doc, "one-b"), parent(doc, "one-a")].map(Option::unwrap_or_default), ["one", "one-b"], "as the side put them");
            assert_eq!([parent(doc, "two-b"), parent(doc, "two-a")].map(Option::unwrap_or_default), ["two-a", "two"], "as the template has them");
        }
    }

    #[test]
    fn a_layer_whose_template_frame_is_a_nested_instance_here_goes_next_to_that() {
        let base = board_with_badges();
        let plain = edit(&edit(&base, vec![to("badge", Some("a")), slots("p", &["tray", "a"])]), vec![
            Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some("a"), 3.0)), to("text", Some("badge")),
        ]);
        let used = edit(&base, vec![panel("three", "home", 9.0)]);
        for (main, branch) in [(&plain, &used), (&used, &plain)] {
            let (merged, _) = both_ways(&base, main, branch);
            let doc = &merged.document;
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(doc);
            assert_eq!(parent(doc, "three-text").as_deref(), Some("three-a"));
            assert!(doc.instance_rooted_at("three-badge").is_some());
        }
    }

    #[test]
    fn a_new_instance_in_a_deleted_frame_brings_nothing_back() {
        let base = board_with_badges();
        let used = says(&edit(&base, vec![panel("three", "card", 9.0)]), "three-badge-word", "Mine");
        let deleted = edit(&base, vec![delete("card"), Operation::InstanceDelete { id: "nested".into() }]);
        for (main, branch) in [(&deleted, &used), (&used, &deleted)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_eq!((&merged.document.nodes, &merged.document.instances), (&deleted.nodes, &deleted.instances));
        }
    }

    #[test]
    fn what_is_set_on_the_root_of_a_new_nested_instance_is_one_choice() {
        let base = board_with_badges();
        let used = inks(&edit(&base, vec![panel("three", "home", 9.0)]), "three-badge", "red");
        let nested = used.instance_rooted_at("three-badge").expect("nested instance").id.clone();
        let gone = Operation::InstanceDelete { id: "nested".into() };
        for ops in [vec![delete("b")], vec![gone.clone()], vec![gone.clone(), insert(layer("badge", Some("b"), 3.0))], vec![gone, insert(words("badge", "b", 3.0))]] {
            let removed = edit(&base, ops);
            for (main, branch, theirs) in [(&used, &removed, Side::Main), (&removed, &used, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept = picks[&format!("instance:{nested}:$")] == theirs;
                    let shown = doc.nodes.contains_key("three-badge").then(|| ink(doc, "three-badge")).flatten();
                    assert_eq!(shown.as_deref(), kept.then_some("red"), "{picks:?}: {}", doc.node_html("three"));
                });
                let text = removed.nodes.get("badge").is_some_and(|badge| badge.as_element().is_none());
                assert_eq!(review.unresolved, [format!("instance:{nested}:$")].into_iter().chain(text.then(|| "node:badge:$".to_owned())).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn an_edit_in_a_deleted_frame_is_a_choice_where_the_frame_can_come_back() {
        let base = board_with_badges();
        let used = says(&edit(&base, vec![panel("three", "card", 9.0), to("title", Some("card"))]), "three-badge-word", "Mine");
        let nested = used.instance_rooted_at("three-badge").expect("nested instance").id.clone();
        let deleted = edit(&base, vec![delete("card"), Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some("b"), 3.0))]);
        let ink = NodePatch::Element { tag: None, attributes: Default::default(), styles: [("--ink".to_owned(), Some("red".to_owned()))].into() };
        let deleted = edit(&deleted, vec![Operation::NodePatch { id: "badge".into(), patch: ink }]);
        for (main, branch, theirs) in [(&deleted, &used, Side::Branch), (&used, &deleted, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                if picks[&format!("instance:{nested}:$")] == theirs {
                    assert!(doc.node_html("three-badge").contains("Mine"));
                } else {
                    assert!(doc.node_html("badge").contains("red"), "{picks:?}: {}", doc.node_html("badge"));
                }
            });
            assert_eq!(review.unresolved, ["node:title:parentId".to_owned(), format!("instance:{nested}:$")]);
        }
    }

    /// `board_with_badges` once one side has put a plain layer in the badge's place.
    fn plain_badge(doc: &Document, frame: &str) -> Document {
        edit(doc, vec![Operation::InstanceDelete { id: "nested".into() }, insert(layer("badge", Some(frame), 3.0))])
    }

    /// The badge in the panel rooted at `one`, and the record of that instance.
    fn badge_in_one(doc: &Document) -> (String, String) {
        let root = doc.bound_clone("one-use", "badge").expect("copy");
        let nested = doc.instance_rooted_at(&root).expect("nested instance").id.clone();
        (root, nested)
    }

    fn ink(doc: &Document, id: &str) -> Option<String> {
        doc.nodes[id].as_element()?.styles.get("--ink").cloned()
    }

    #[test]
    fn an_edit_is_a_choice_even_if_only_a_mix_of_places_makes_its_layer_a_copy() {
        let base = edit(&board_with_badges(), vec![insert(layer("wrap", Some("t"), 4.0))]);
        let (one, nested) = badge_in_one(&base);
        // The badge is in slot `a` on both sides, but not where one moved it and the other its frame.
        let plain = edit(&base, vec![to("wrap", Some("a")), to("badge", Some("wrap")), slots("p", &["tray", "a"])]);
        let plain = plain_badge(&plain, "wrap");
        let edited = edit(&base, vec![to("wrap", Some("b")), to("badge", Some("a")), slots("p", &["tray", "a"])]);
        let edited = says(&edited, &format!("{one}-word"), "Mine");
        for (main, branch, theirs) in [(&plain, &edited, Side::Branch), (&edited, &plain, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                assert_instances_mirror(&merged.document);
                if picks[&format!("instance:{nested}:$")] == theirs { assert!(merged.document.node_html("one").contains("Mine"), "{picks:?}"); }
            });
            let listed: BTreeSet<String> = review.unresolved.into_iter().collect();
            assert_eq!(listed, ["node:badge:parentId".to_owned(), "node:wrap:parentId".to_owned(), format!("instance:{nested}:$")].into());
        }
    }

    #[test]
    fn a_layer_deleted_from_a_template_is_the_instance_s_own_where_a_side_edited_it_in_a_slot() {
        let base = board_with_panels();
        let deleted = edit(&base, vec![delete("text")]);
        let own = |doc: &Document| edit(doc, vec![slots("p", &["tray", "a"])]);
        let edited = edit(&own(&base), vec![retext("one-text")]);
        for (main, branch, theirs) in [(&deleted, &edited, Side::Branch), (&edited, &deleted, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(doc.nodes.contains_key("one-text"), picks["node:one-text:$"] == theirs);
                assert!(!doc.nodes.contains_key("text") && !doc.nodes.contains_key("two-text"));
            });
            assert_eq!(review.unresolved, ["node:one-text:$"]);
        }
        // An edit of the template layer is one choice, and nothing the instances did.
        let edited = own(&edit(&base, vec![retext("text")]));
        for (main, branch, theirs) in [(&deleted, &edited, Side::Branch), (&edited, &deleted, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                for id in ["text", "one-text", "two-text"] { assert_eq!(doc.nodes.contains_key(id), picks["node:text:$"] == theirs, "`{id}`"); }
            });
            assert_eq!(review.unresolved, ["node:text:$"]);
        }
    }

    #[test]
    fn a_nested_instance_taken_apart_in_its_slot_stays_there() {
        let base = board_with_badges();
        let (one, nested) = badge_in_one(&base);
        let apart = edit(&detach(&edit(&base, vec![slots("p", &["tray", "b"])]), &nested), vec![retext(&format!("{one}-word"))]);
        let moved = edit(&base, vec![to("badge", Some("t"))]);
        for (main, branch) in [(&apart, &moved), (&moved, &apart)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert!(review.conflicts.is_empty(), "{:?}", review.unresolved);
            assert_eq!(parent(&review.document, &one).as_deref(), Some("one-b"));
            assert!(review.document.node_html(&one).contains("edited"));
        }
        // It has a place to choose once its frame is gone, and does not go into what the template says.
        let gone = edit(&moved, vec![delete("b")]);
        for (main, branch, theirs) in [(&apart, &gone, Side::Branch), (&gone, &apart, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(parent(doc, &one).as_deref(), Some(if picks[&format!("node:{one}:parentId")] == theirs { "home" } else { "one-b" }));
                assert!(doc.node_html(&one).contains("edited"));
            });
            assert!(review.unresolved.contains(&format!("node:{one}:parentId")), "{:?}", review.unresolved);
        }
    }

    #[test]
    fn a_nested_instance_taken_apart_keeps_its_edits_when_a_pick_brings_the_template_s_back() {
        let base = board_with_badges();
        let (one, nested) = badge_in_one(&base);
        let main = detach(&detach(&edit(&base, vec![slots("p", &["tray", "b"])]), &nested), "nested");
        let main = edit(&main, vec![Operation::NodePatch { id: format!("{one}-word"), patch: NodePatch::Text { text: "Mine".into() } }]);
        let branch = edit(&base, vec![to("badge", Some("t")), panel("three", "home", 9.0)]);
        let branch = says(&branch, "three-badge-word", "Theirs");
        for (main, branch, theirs) in [(&main, &branch, Side::Branch), (&branch, &main, Side::Main)] {
            let mut back = 0;
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert!(doc.node_html("home").contains("Mine"), "{picks:?}: {}", doc.node_html("home"));
                assert_eq!(doc.node_html("home").contains("Theirs"), picks.values().all(|side| *side == theirs), "{picks:?}");
                back += usize::from(doc.instances.contains_key("nested"));
            });
            assert_eq!(back, 1);
        }
    }

    #[test]
    fn a_copy_that_takes_its_old_name_back_leaves_the_layer_that_has_it_now() {
        let base = board_with_panels();
        let own = edit(&edit(&base, vec![slots("p", &["tray", "a"])]), vec![retext("one-text"), delete("text")]);
        let again = edit(&edit(&own, vec![slots("p", &["tray"])]), vec![insert(words("text", "a", 1.0))]);
        assert!(again.nodes.contains_key("one-text") && !again.is_bound("one-text"));
        let edited = edit(&base, vec![retext("note")]);
        for (main, branch) in [(&edited, &again), (&again, &edited)] {
            let (merged, _) = both_ways(&base, main, branch);
            let doc = &merged.document;
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_sound(doc);
            let mut said: Vec<&str> = doc.nodes.values().filter(|node| node.parent_id() == Some("one-a")).filter_map(|node| match node { Node::Text(text) => Some(text.text.as_str()), _ => None }).collect();
            said.sort_unstable();
            assert_eq!(said, ["edited", "text"]);
        }
    }

    #[test]
    fn an_instance_has_one_badge_whichever_kind_a_pick_keeps() {
        let base = board_with_badges();
        let (one, nested) = badge_in_one(&base);
        let plain = says(&plain_badge(&base, "b"), "one-text", "Theirs");
        // In a slot, or in an instance taken apart, a copy has no template layer to know it by.
        let slotted = edit(&base, vec![slots("p", &["tray", "b"])]);
        for other in [slotted, detach(&base, "one-use")] {
            let other = says(&other, &format!("{one}-word"), "Mine");
            for (main, branch, theirs) in [(&other, &plain, Side::Main), (&plain, &other, Side::Branch)] {
                every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let badges = doc.nodes.values().filter(|node| node.parent_id() == Some("one-b") && matches!(node, Node::Element(_))).count();
                    assert_eq!(badges, 1, "{picks:?}: {}", doc.node_html("one"));
                    assert_eq!(doc.node_html("one").contains("Mine"), picks[&format!("instance:{nested}:$")] == theirs, "{picks:?}");
                });
            }
        }
    }

    #[test]
    fn a_copy_in_a_template_keeps_the_name_other_things_know_it_by() {
        let base = edit(&board_with_panels(), vec![Operation::ComponentDefine {
            component: Component { id: "w".into(), name: "Wrap".into(), template_root_ids: vec!["w-t".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: vec![layer("w-t", None, 1.0)], stylesheet: None,
        }]);
        let copy = clipboard::Layers::standalone(&base, &["one".into()], None).expect("layers").plan_copy(&base, Some("w-t".into())).expect("copy");
        let base = edit(&base, copy.operations);
        let filled = base.instances.values().find(|inst| inst.populated).expect("an instance in the template").id.clone();
        let named = |doc: &Document| edit(doc, vec![Operation::ComponentSetProps { id: "w".into(), props: vec![PropDef { name: "note".into(), kind: PropKind::Text { target: doc.bound_clone(&filled, "note").expect("copy") } }] }]);
        let base = edit(&named(&base), vec![Operation::InstanceCreate {
            id: Some("wrap-use".into()), root_id: Some("wrap".into()), component_id: "w".into(), parent_id: Some("home".into()), order: 9.0, props: Default::default(), slots: Default::default(),
        }]);
        let nested = base.instances.values().find(|inst| parent(&base, &inst.root_id).as_deref() == Some("wrap")).expect("nested instance");
        let main = says(&base, &base.bound_clone(&nested.id, "note").expect("copy"), "Mine");
        let branch = named(&edit(&base, vec![delete("note"), insert(words("note", "b", 1.0))]));
        assert_ne!(main.bound_clone(&filled, "note"), branch.bound_clone(&filled, "note"));
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            let doc = &review.document;
            assert!(review.conflicts.is_empty(), "{:?}", review.unresolved);
            assert!(doc.node_html("wrap").contains("Mine"));
            let PropKind::Text { target } = &doc.components["w"].props[0].kind else { panic!("a text prop") };
            assert_eq!(doc.bound_clone(&filled, "note").as_ref(), Some(target));
        }
    }

    /// `board_with_badges` and a component `r`, which nothing uses yet.
    fn board_with_marks() -> Document {
        edit(&board_with_badges(), vec![Operation::ComponentDefine {
            component: Component { id: "r".into(), name: "Mark".into(), template_root_ids: vec!["r-t".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: vec![layer("r-t", None, 1.0), words("sign", "r-t", 1.0)], stylesheet: None,
        }])
    }

    /// Puts an instance of `component` where layer `id` is, under its id.
    fn swap(doc: &Document, id: &str, component: &str) -> Document {
        let node = &doc.nodes[id];
        let remove = match doc.instance_rooted_at(id) {
            Some(inst) => Operation::InstanceDelete { id: inst.id.clone() },
            None => delete(id),
        };
        edit(doc, vec![remove, Operation::InstanceCreate {
            id: Some(format!("{component}-at-{id}")), root_id: Some(id.into()), component_id: component.into(), parent_id: node.parent_id().map(Into::into),
            order: node.order(), props: Default::default(), slots: Default::default(),
        }])
    }

    #[test]
    fn a_nested_instance_replaced_by_something_else_is_a_choice() {
        let base = board_with_marks();
        let (one, nested) = badge_in_one(&base);
        let edited = inks(&says(&base, &format!("{one}-word"), "Mine"), &one, "red");
        let taken = edit(&base, vec![Operation::InstanceDelete { id: "nested".into() }]);
        let mark = |id: &str| Operation::InstanceCreate {
            id: Some("mark".into()), root_id: Some(id.into()), component_id: "r".into(), parent_id: Some("b".into()),
            order: 3.0, props: Default::default(), slots: Default::default(),
        };
        for (what, op) in [("badge", insert(words("badge", "b", 3.0))), ("sign", mark("badge")), ("sign", mark("other"))] {
            let replaced = edit(&taken, vec![op]);
            for (main, branch, theirs) in [(&edited, &replaced, Side::Main), (&replaced, &edited, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept = picks[&format!("instance:{nested}:$")] == theirs;
                    assert_eq!(doc.node_html("home").contains("Mine"), kept, "{what}: {picks:?} {}", doc.node_html("home"));
                    // The words are a choice of their own, and can be there next to the edits. The names
                    // of the badges have the word in them too, before a quote.
                    let put = ["one", "two"].map(|root| doc.node_html(root).contains(if what == "badge" { "badge<" } else { what }));
                    match picks.get("node:badge:$") {
                        Some(side) => assert_eq!(put, [*side != theirs; 2], "{what}: {picks:?} {}", doc.node_html("home")),
                        None => assert!(kept || put == [true; 2], "{what}: {picks:?} {}", doc.node_html("home")),
                    }
                });
                let asked = [format!("instance:{nested}:$")].into_iter().chain((what == "badge").then(|| "node:badge:$".to_owned()));
                assert_eq!(review.unresolved, asked.collect::<Vec<_>>(), "{what}");
            }
        }
    }

    #[test]
    fn a_layer_that_each_side_made_something_else_is_one_choice() {
        let base = board_with_marks();
        let patch = |id: &str| Operation::NodePatch { id: id.into(), patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [("--ink".to_owned(), Some("red".to_owned()))].into() } };
        let words_at = |id: &str| { let node = &base.nodes[id]; edit(&base, vec![delete(id), insert(words(id, node.parent_id().expect("frame"), node.order()))]) };
        let shows = |doc: &Document, id: &str| (doc.nodes[id].as_element().is_some(), doc.instance_rooted_at(id).map(|inst| inst.component_id.clone()), ink(doc, id));
        // On the canvas, and in a template: a plain layer, one with an edit, text, and an instance.
        for id in ["card", "b"] {
            let sides = [edit(&base, vec![patch(id)]), words_at(id), swap(&base, id, "r"), swap(&base, id, "q")];
            for (i, main) in sides.iter().enumerate() {
                for branch in sides.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, side)| side) {
                    let review = every_mix(&base, main, branch, |merged, picks| {
                        let doc = &merged.document;
                        assert_instances_mirror(doc);
                        let side = if picks[&format!("node:{id}:$")] == Side::Main { main } else { branch };
                        assert_eq!(shows(doc, id), shows(side, id), "{picks:?}");
                    });
                    assert_eq!(review.unresolved, [format!("node:{id}:$")]);
                }
            }
            // One a side only moved is no choice: it is what the other made of it, in its new place.
            let moved = edit(&base, vec![to(id, Some(if id == "b" { "a" } else { "spare" }))]);
            for side in &sides {
                for (main, branch) in [(side, &moved), (&moved, side)] {
                    let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
                    assert!(review.conflicts.is_empty(), "{:?}", review.unresolved);
                    assert_eq!((shows(&review.document, id), parent(&review.document, id)), (shows(side, id), parent(&moved, id)));
                }
            }
        }
    }

    #[test]
    fn an_override_on_a_copy_whose_layer_became_something_else_is_a_choice() {
        let base = board_with_marks();
        let edited = edit(&says(&base, "one-note", "Mine"), vec![panel("three", "home", 9.0)]);
        let edited = says(&edited, "three-note", "Mine too");
        let changed = edit(&base, vec![delete("note"), insert(layer("note", Some("b"), 1.0))]);
        for (main, branch, theirs) in [(&edited, &changed, Side::Main), (&changed, &edited, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let kept = ["one", "three"].map(|root| picks[&format!("instance:{root}-use:overrides.{root}-note")] == theirs);
                assert_eq!([">Mine<", ">Mine too<"].map(|text| doc.node_html("home").contains(text)), kept, "{picks:?}: {}", doc.node_html("home"));
                assert_eq!(doc.nodes["note"].as_element().is_none(), kept.contains(&true));
            });
            assert_eq!(review.unresolved, ["instance:one-use:overrides.one-note", "instance:three-use:overrides.three-note"]);
        }
        // An instance in its place takes over what was set on the copy, unless both sides set that.
        let (swapped, styled) = (swap(&base, "b", "r"), inks(&base, "one-b", "red"));
        let own = inks(&swapped, &swapped.bound_clone("one-use", "b").expect("copy"), "blue");
        for (swapped, asked) in [(&swapped, false), (&own, true)] {
            for (main, branch, theirs) in [(&styled, swapped, Side::Main), (swapped, &styled, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let red = !asked || picks.values().all(|side| *side == theirs);
                    assert_eq!(ink(doc, &doc.bound_clone("one-use", "b").expect("copy")).as_deref(), Some(if red { "red" } else { "blue" }));
                });
                let one = review.document.bound_clone("one-use", "b").expect("copy");
                assert_eq!(review.unresolved, if asked { vec![format!("instance:one-use:overrides.{one}")] } else { Vec::new() });
            }
        }
    }

    #[test]
    fn picks_that_keep_two_instances_in_one_place_keep_both() {
        let base = board_with_marks();
        let (one, nested) = badge_in_one(&base);
        let mine = says(&base, &format!("{one}-word"), "Mine");
        let marked = swap(&base, "badge", "r");
        let edited = |marked: &Document| {
            let mark = marked.instance_rooted_at(&marked.bound_clone("one-use", "badge").expect("copy")).expect("nested instance");
            (says(marked, &format!("{}-sign", mark.root_id), "Theirs"), mark.id.clone())
        };
        let (theirs, mark) = edited(&marked);
        assert_eq!(mark, nested, "it is named after its place, as the one that was there");
        let (older, chance) = edited(&named_by_chance(&base, &marked, &["badge"]));
        let mark = format!("{nested}-2");
        for (main, branch, side, mark) in [(&mine, &theirs, Side::Main, &mark), (&theirs, &mine, Side::Branch, &mark), (&mine, &older, Side::Main, &chance), (&older, &mine, Side::Branch, &chance)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(doc.node_html("home").contains("Mine"), picks[&format!("instance:{nested}:$")] == side, "{picks:?} {}", doc.node_html("home"));
                assert_eq!(doc.node_html("home").contains("Theirs"), picks[&format!("instance:{mark}:$")] != side, "{picks:?} {}", doc.node_html("home"));
                assert!(doc.nodes.values().filter(|node| node.parent_id() == Some("one-b")).count() <= 2, "the note and one badge: {}", doc.node_html("one"));
                // The one that no pick keeps leaves nothing behind.
                assert!(picks.values().any(|pick| *pick != side) || !doc.node_html("home").contains("sign"), "{picks:?} {}", doc.node_html("home"));
            });
            assert_eq!(review.unresolved.len(), 2, "{:?}", review.unresolved);
        }
    }

    #[test]
    fn a_new_nested_instance_does_not_bring_its_own_layer_back() {
        let base = board_with_badges();
        let main = swap(&base, "tray", "q");
        let main = inks(&main, &main.bound_clone("two-use", "tray").expect("copy"), "red");
        let branch = edit(&base, vec![Operation::InstanceDelete { id: "two-use".into() }, insert(words("two", "spare", 8.0))]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert!(review.conflicts.is_empty(), "{:?}", review.unresolved);
            assert_eq!(review.document.node_html("spare"), "<div data-sheet-node=\"spare\">two</div>");
        }
    }

    #[test]
    fn a_nested_instance_is_there_once_whichever_component_a_pick_keeps() {
        let base = board_with_marks();
        let main = edit(&swap(&base, "badge", "r"), vec![slots("p", &["tray", "badge"])]);
        let (one, nested) = badge_in_one(&base);
        let branch = says(&edit(&base, vec![slots("p", &["tray", "b"])]), &format!("{one}-word"), "Mine");
        for (main, branch, theirs) in [(&main, &branch, Side::Branch), (&branch, &main, Side::Main)] {
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(doc.node_html("one").contains("Mine"), picks[&format!("instance:{nested}:$")] == theirs, "{picks:?}");
                // In a slot both are the instance's own, the one that was edited and the one that took its place.
                let badges = doc.nodes.values().filter(|node| node.parent_id() == Some("one-b") && node.as_element().is_some()).count();
                assert!(badges == 1 || picks["component:p:props"] == theirs, "{picks:?}: {}", doc.node_html("one"));
            });
        }
    }

    #[test]
    fn an_instance_a_pick_keeps_in_the_place_of_a_plain_layer_and_of_text_is_there() {
        let base = board_with_badges();
        let main = inks(&plain_badge(&base, "b"), "one", "red");
        let branch = inks(&edit(&base, vec![to("badge", Some("t"))]), "badge", "blue");
        let branch = edit(&branch, vec![Operation::InstanceDelete { id: "one-use".into() }, insert(words("one", "home", 7.0))]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, ["instance:nested:$", "instance:one-use:$"]);
        }
    }

    #[test]
    fn an_edit_in_an_instance_both_sides_put_there_is_a_choice() {
        let base = board_with_badges();
        let main = says(&swap(&base, "title", "q"), "title-word", "Mine");
        for ops in [vec![delete("word")], vec![delete("word"), insert(layer("word", Some("q-t"), 1.0))]] {
            let branch = swap(&edit(&base, ops), "title", "q");
            for (main, branch, theirs) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    assert_eq!(doc.node_html("title").contains("Mine"), picks.values().all(|side| *side == theirs), "{picks:?}");
                });
                assert_eq!(review.unresolved, ["instance:q-at-title:overrides.title-word"]);
            }
        }
    }

    #[test]
    fn an_instance_a_pick_keeps_has_its_layers_as_they_were_there() {
        let base = board_with_badges();
        let main = says(&base, "two-note", "Mine");
        // The branch has something else where the copy was, in an instance it took apart, and in the template.
        let branch = edit(&base, vec![delete("note"), insert(layer("note", Some("b"), 1.0))]);
        let note = branch.bound_clone("two-use", "note").expect("copy");
        let branch = detach(&branch, "two-use");
        let branch = edit(&branch, vec![delete(&note), insert(layer("two-note", Some("two-b"), 1.0)), Operation::NodePatch { id: "two-note".into(), patch: NodePatch::Element {
            tag: None, attributes: Default::default(), styles: [("--ink".to_owned(), Some("red".to_owned()))].into(),
        } }]);
        for (main, branch, theirs) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert!(picks["instance:two-use:$"] != theirs || doc.node_html("two").contains("Mine"), "{picks:?}: {}", doc.node_html("two"));
            });
            assert_eq!(review.unresolved, ["node:two-note:$", "instance:two-use:$"]);
        }
    }

    #[test]
    fn two_instances_under_one_id_are_one_choice() {
        let base = board_with_marks();
        let (one, nested) = badge_in_one(&base);
        let mine = says(&base, &format!("{one}-word"), "Mine");
        // On a canvas layer, and on what was a copy in an instance that a side took apart.
        for apart in [false, true] {
            let base = if apart { base.clone() } else { swap(&base, "card", "q") };
            let (id, record, main) = if apart { (one.as_str(), nested.clone(), mine.clone()) } else { ("card", "q-at-card".into(), says(&base, "card-word", "Mine")) };
            let taken = || edit(&detach(&detach(&base, "one-use"), "two-use"), vec![Operation::ComponentDelete { id: "p".into() }]);
            let branch = swap(&if apart { taken() } else { base.clone() }, id, "r");
            let branch = says(&branch, &format!("{id}-sign"), "Theirs");
            for (main, branch, side) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept = ["Mine", "Theirs"].map(|text| doc.node_html("home").contains(text));
                    assert_eq!(kept, if picks.values().all(|pick| *pick == side) { [true, false] } else { [false, true] }, "{picks:?}");
                });
                assert_eq!(review.unresolved, [format!("instance:{record}:$")]);
            }
        }
    }

    #[test]
    fn an_instance_put_in_a_slot_that_goes_is_next_to_the_copy_there() {
        let base = board_with_marks();
        let (one, _) = badge_in_one(&base);
        let main = inks(&swap(&edit(&base, vec![slots("p", &["tray", "b"])]), &one, "r"), &one, "red");
        let branch = edit(&base, vec![slots("p", &["tray", "badge"])]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(ink(doc, &one).as_deref(), Some("red"), "{picks:?}: {}", doc.node_html("home"));
            });
        }
    }

    #[test]
    fn what_a_slot_holds_outlives_what_the_template_has_there() {
        let base = board_with_badges();
        let (one, _) = badge_in_one(&base);
        let slot = edit(&base, vec![slots("p", &["tray", "b"]), Operation::InstanceDelete { id: "nested".into() }, insert(words("badge", "b", 3.0))]);
        let branch = edit(&base, vec![to("badge", Some("t"))]);
        // Where it was, edited, and out of the instance.
        for main in [says(&slot, &format!("{one}-word"), "Mine"), says(&edit(&slot, vec![to(&one, Some("spare"))]), &format!("{one}-word"), "Mine")] {
            for (main, branch, theirs) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    assert_instances_mirror(&merged.document);
                    assert_eq!(merged.document.nodes.get(&format!("{one}-word")).is_some_and(|_| merged.document.node_html(&one).contains("Mine")), picks.values().all(|side| *side == theirs), "{picks:?}");
                });
                assert!(review.conflicts.len() < 2, "{:?}", review.unresolved);
            }
        }
    }

    #[test]
    fn a_nested_instance_kept_from_a_slot_leaves_the_text_a_side_put_in_the_template() {
        let base = board_with_marks();
        let (one, nested) = badge_in_one(&base);
        let main = edit(&swap(&base, "badge", "r"), vec![slots("p", &["tray", "badge"])]);
        let branch = edit(&base, vec![slots("p", &["t"]), Operation::InstanceDelete { id: "nested".into() }, insert(words("badge", "b", 3.0))]);
        let branch = says(&branch, &format!("{one}-word"), "Mine");
        for (main, branch, theirs) in [(&main, &branch, Side::Branch), (&branch, &main, Side::Main)] {
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_sound(doc);
                assert_eq!(doc.node_html("one").contains("Mine"), picks[&format!("instance:{nested}:$")] == theirs, "{picks:?}");
                // Nothing brings back the instance the template had, which neither side has there.
                assert!(!doc.instances.contains_key("nested"), "{picks:?}");
                if picks["component:p:props"] != theirs {
                    assert!(["badge<", "sign<"].iter().any(|text| doc.node_html("one").contains(text)), "{picks:?}: {}", doc.node_html("one"));
                }
            });
        }
    }

    #[test]
    fn a_copy_both_sides_have_is_what_its_template_layer_became() {
        let base = board_with_badges();
        let side = swap(&base, "title", "q");
        let changed = swap(&edit(&base, vec![delete("word"), insert(layer("word", Some("q-t"), 1.0))]), "title", "q");
        assert!(changed.nodes.contains_key("title-word"), "the copies have one name");
        for (main, branch) in [(&side, &changed), (&changed, &side)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert!(review.conflicts.is_empty(), "{:?}", review.unresolved);
            assert_eq!(review.document.node_html("title"), changed.node_html("title"));
        }
    }

    #[test]
    fn a_layer_lifted_out_of_an_instance_in_a_template_is_the_copy_again() {
        let base = board_with_badges();
        let main = edit(&swap(&base, "a", "q"), vec![slots("p", &["tray", "b"])]);
        let branch = edit(&base, vec![to("note", Some("a")), slots("p", &["tray", "a"])]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                for id in ["one", "two"] {
                    assert_eq!(doc.node_html(id).matches(">note<").count(), 1, "{picks:?}: {}", doc.node_html(id));
                }
            });
        }
    }

    #[test]
    fn a_choice_about_a_layer_is_the_one_about_the_instance_there() {
        let base = board_with_badges();
        let main = edit(&detach(&detach(&base, "one-use"), "two-use"), vec![Operation::ComponentDelete { id: "p".into() }]);
        let main = says(&swap(&main, "one-b", "q"), "one-b-word", "Mine");
        let branch = inks(&base, "one-b", "red");
        for (main, branch, theirs) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                // In `one`, or next to it when that is an instance and has its own copy there.
                assert_eq!(doc.node_html("home").contains("Mine"), picks["node:one-b:$"] == theirs, "{picks:?}: {}", doc.node_html("home"));
            });
            assert!(!review.unresolved.contains(&"instance:q-at-one-b:$".to_owned()), "{:?}", review.unresolved);
        }
    }

    #[test]
    fn what_was_put_in_an_instance_that_a_pick_drops_is_in_the_layer_there() {
        let base = board_with_badges();
        let main = edit(&swap(&base, "card", "p"), vec![to("chip", Some("card-tray"))]);
        let outer = main.instance_rooted_at("card").expect("outer instance").id.clone();
        let badge = main.bound_clone(&outer, "badge").expect("nested badge copy");
        let nested = main.instance_rooted_at(&badge).expect("nested instance").id.clone();
        let badge_word = main.bound_clone(&nested, "word").expect("nested badge word");
        let branch = edit(&base, vec![Operation::NodePatch { id: "card".into(), patch: NodePatch::Element {
            tag: None, attributes: Default::default(), styles: [("--ink".to_owned(), Some("red".to_owned()))].into(),
        } }]);
        for (main, branch, theirs) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let kept = picks["node:card:$"] == theirs;
                assert_eq!(parent(doc, "chip").as_deref(), Some(if kept { "card-tray" } else { "card" }));
                assert_eq!(doc.nodes.contains_key("card-tray"), kept);
                assert_eq!(doc.nodes.contains_key(&badge), kept);
                assert_eq!(doc.nodes.contains_key(&badge_word), kept);
            });
            assert_eq!(review.unresolved, ["node:card:$"]);
        }
    }

    #[test]
    fn a_frame_a_pick_brings_back_is_where_a_side_moved_it() {
        let base = board_with_panels();
        let main = edit(&base, vec![delete("b"), insert(words("b", "a", 9.0))]);
        let branch = says(&base, "one-note", "Mine");
        for (main, branch, theirs) in [(&main, &branch, Side::Branch), (&branch, &main, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let [set, frame] = ["instance:one-use:overrides.one-note", "node:b:$"].map(|id| picks[id] == theirs);
                assert_eq!((parent(doc, "b").as_deref(), doc.element("b").is_some()), (Some("a"), frame));
                // Next to the words, the note is in `a` as well.
                assert_eq!(doc.nodes.get("note").map(|note| note.parent_id()), if frame { Some(Some("b")) } else { set.then_some(Some("a")) });
                assert_eq!(doc.node_html("one").contains("Mine"), set, "{picks:?}: {}", doc.node_html("one"));
            });
            assert_eq!(review.unresolved, ["instance:one-use:overrides.one-note", "node:b:$"]);
        }
    }

    #[test]
    fn an_instance_a_side_put_somewhere_goes_with_its_component() {
        let base = edit(&board_with_marks(), vec![]);
        let used = swap(&base, "caption", "r");
        let deleted = edit(&base, vec![Operation::ComponentDelete { id: "r".into() }]);
        for (main, branch, theirs) in [(&used, &deleted, Side::Main), (&deleted, &used, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let kept = picks["component:r:$"] == theirs;
                assert_eq!((doc.components.contains_key("r"), doc.instance_rooted_at("caption").is_some()), (kept, kept));
                assert_eq!(doc.nodes["caption"].as_element().is_none(), !kept, "the text is back");
            });
            assert_eq!(review.unresolved, ["component:r:$"]);
        }
        // Where the other side deleted the layer too, that is the choice, and it brings the component back.
        let deleted = edit(&deleted, vec![delete("caption")]);
        for (main, branch, theirs) in [(&used, &deleted, Side::Main), (&deleted, &used, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!((doc.components.contains_key("r"), doc.nodes.contains_key("caption")), (picks["node:caption:$"] == theirs, picks["node:caption:$"] == theirs));
            });
            assert_eq!(review.unresolved, ["node:caption:$"]);
        }
    }

    #[test]
    fn a_kept_layer_has_a_frame_whatever_else_is_picked() {
        let base = board_with_badges();
        let (one, nested) = badge_in_one(&base);
        let own = says(&edit(&base, vec![slots("p", &["t"])]), &format!("{one}-word"), "Mine");
        let own = inks(&own, "one", "red");
        // The other side has text where the panel was, and no such component.
        let gone = edit(&base, vec![
            Operation::InstanceDelete { id: "one-use".into() }, Operation::InstanceDelete { id: "two-use".into() },
            Operation::ComponentDelete { id: "p".into() }, Operation::ComponentDelete { id: "q".into() }, insert(words("one", "home", 7.0)),
        ]);
        for (main, branch, theirs) in [(&own, &gone, Side::Main), (&gone, &own, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(doc.node_html("home").contains("Mine"), picks[&format!("instance:{nested}:$")] == theirs, "{picks:?}: {}", doc.node_html("home"));
            });
            assert_eq!(review.unresolved.len(), 3, "{:?}", review.unresolved);
        }
    }

    /// `doc` with text where layer `id` is, under its id.
    fn worded(doc: &Document, id: &str) -> Document {
        let node = &doc.nodes[id];
        edit(doc, vec![delete(id), insert(words(id, node.parent_id().expect("frame"), node.order()))])
    }

    #[test]
    fn text_where_a_frame_was_is_a_choice_when_a_layer_is_kept_in_it() {
        let base = board();
        let text = worded(&base, "card");
        for (ops, kept) in [
            (vec![to("spare", Some("card"))], "node:spare:parentId"), (vec![retext("label")], "node:label:$"),
            (vec![insert(layer("group", Some("card"), 5.0)), to("spare", Some("group"))], "node:spare:parentId"),
        ] {
            let layer = kept.split(':').nth(1).expect("layer");
            let filled = edit(&base, ops);
            for (main, branch, filler) in [(&filled, &text, Side::Main), (&text, &filled, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_sound(doc);
                    let [frame, held] = ["node:card:$", kept].map(|id| picks[id] == filler);
                    match (frame, held) {
                        (true, true) => assert_eq!(doc.nodes, filled.nodes),
                        (false, false) => assert_eq!(doc.nodes, text.nodes),
                        // The frame comes back with what nobody touched in it.
                        (true, false) => assert!(doc.nodes["card"] == base.nodes["card"] && (layer == "label" || doc.nodes["label"] == base.nodes["label"])),
                        // Next to the words, which hold nothing.
                        (false, true) => {
                            assert_eq!((&doc.nodes["card"], doc.nodes["card"].as_element()), (&text.nodes["card"], None));
                            let outer = parent(doc, layer).filter(|frame| frame == "group").unwrap_or(layer.to_owned());
                            assert_eq!(parent(doc, &outer).as_deref(), Some("home"), "{}", doc.to_json());
                        }
                    }
                });
                assert_eq!(review.unresolved.iter().map(String::as_str).collect::<BTreeSet<_>>(), ["node:card:$", kept].into());
            }
        }
        // A new layer still follows the frame out, and one that was taken out of it needs no frame.
        for (ops, asked) in [(vec![insert(layer("new", Some("card"), 5.0))], None), (vec![to("card", Some("spare"))], None), (vec![to("label", Some("spare"))], Some("node:label:$"))] {
            let (_, other) = both_ways(&base, &text, &edit(&base, ops));
            assert_eq!(other.conflicts.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), Vec::from_iter(asked));
            assert!(other.document.nodes["card"].as_element().is_none());
        }
    }

    #[test]
    fn text_where_a_template_frame_was_outlives_a_badge_that_is_not_in_it() {
        let base = board_with_badges();
        let (one, _) = badge_in_one(&base);
        // Main has text where frame `a` was, and an edit to the badge. The branch has a slot there and
        // the badge in it, but no longer in the template.
        let text = inks(&worded(&base, "a"), "badge", "red");
        let slotted = edit(&base, vec![to("badge", Some("a")), slots("p", &["tray", "a"])]);
        let slotted = edit(&slotted, vec![Operation::InstanceDelete { id: "nested".into() }]);
        assert_eq!(parent(&slotted, &one).as_deref(), Some("one-a"));
        for (main, branch, words) in [(&text, &slotted, Side::Main), (&slotted, &text, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let is_text = doc.nodes["a"].as_element().is_none();
                assert_eq!(is_text, picks["node:a:$"] == words, "{picks:?}: {}", doc.to_json());
                let held = picks[&format!("node:{one}:parentId")] != words && !doc.nodes.contains_key("badge");
                assert_eq!(doc.nodes[&one].parent_id() == Some("one-a"), !is_text && held, "{picks:?}: {}", doc.to_json());
            });
            assert!(review.unresolved.contains(&"node:a:$".to_owned()), "{:?}", review.unresolved);
        }
    }

    #[test]
    fn what_a_side_let_a_badge_hold_is_there_when_the_badge_is_a_plain_layer() {
        let base = board_with_badges();
        let (one, _) = badge_in_one(&base);
        // One side makes what is in a badge its own, and the other the badge a plain layer in a slot.
        let own = edit(&base, vec![slots("q", &["q-t"]), to("badge", Some("t")), panel("new", "bin", 9.0)]);
        let plain = plain_badge(&edit(&base, vec![to("badge", Some("a")), slots("p", &["tray", "a"])]), "a");
        for (main, branch) in [(&own, &plain), (&plain, &own)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                for word in [format!("{one}-word"), "new-badge-word".to_owned()] {
                    assert!(doc.nodes.contains_key(&word), "`{word}`: {picks:?}: {}", doc.to_json());
                }
            });
            assert!(review.unresolved.contains(&"node:badge:parentId".to_owned()), "{:?}", review.unresolved);
        }
    }

    #[test]
    fn a_layer_a_side_took_out_of_an_instance_keeps_its_words_when_that_comes_back() {
        let base = board_with_badges();
        let word = format!("{}-word", base.bound_clone("two-use", "badge").expect("copy"));
        let taken = edit(&base, vec![slots("q", &["q-t"]), retext(&word), to(&word, Some("bin")), Operation::InstanceDelete { id: "two-use".into() }]);
        let kept = edit(&detach(&base, "two-use"), vec![paint("two", "red")]);
        for (main, branch, keeper) in [(&taken, &kept, Side::Branch), (&kept, &taken, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(doc.nodes[&word], taken.nodes[&word], "{picks:?}: {}", doc.to_json());
                assert_eq!(doc.nodes.contains_key("two"), picks.get("node:two:$") == Some(&keeper), "{picks:?}");
            });
            assert_eq!(review.unresolved, ["node:two:$"]);
        }
    }

    #[test]
    fn a_layer_kept_from_a_frame_that_became_an_instance_goes_next_to_it() {
        for open in [false, true] {
            let base = if open { edit(&board_with_marks(), vec![slots("r", &["r-t"])]) } else { board_with_marks() };
            let (edited, swapped) = (edit(&base, vec![retext("note")]), swap(&base, "b", "r"));
            for (main, branch, theirs) in [(&edited, &swapped, Side::Main), (&swapped, &edited, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept = picks["node:note:$"] == theirs;
                    assert_eq!(doc.nodes.contains_key("note"), kept);
                    if kept { assert_eq!(parent(doc, "note").as_deref(), Some("t"), "a template's instance holds nothing of the template's"); }
                });
                assert_eq!(review.unresolved, ["node:note:$"]);
            }
        }
    }

    #[test]
    fn a_plain_layer_that_becomes_an_instance_again_keeps_its_look() {
        let base = board_with_badges();
        let (one, nested) = badge_in_one(&base);
        let edited = says(&base, &format!("{one}-word"), "Mine");
        let plain = edit(&plain_badge(&base, "b"), vec![panel("three", "home", 9.0)]);
        let plain = inks(&inks(&plain, "three-badge", "red"), &plain.bound_clone("one-use", "badge").expect("copy"), "red");
        // The instance's own look wins, since that is what was picked.
        for (edited, own) in [(&edited, "red"), (&inks(&edited, &one, "blue"), "blue")] {
            for (main, branch, theirs) in [(edited, &plain, Side::Main), (&plain, edited, Side::Branch)] {
                every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept = picks[&format!("instance:{nested}:$")] == theirs;
                    assert_eq!(doc.instance_rooted_at("three-badge").is_some(), kept);
                    assert_eq!(ink(doc, "three-badge").as_deref(), Some("red"));
                    assert_eq!(ink(doc, &doc.bound_clone("one-use", "badge").expect("copy")).as_deref(), Some(if kept { own } else { "red" }));
                });
            }
        }
    }

    #[test]
    fn a_look_goes_with_a_nested_instance_that_a_side_took_out() {
        let base = board_with_badges();
        let (one, nested) = badge_in_one(&base);
        let out = says(&edit(&detach(&base, "one-use"), vec![to(&one, Some("home"))]), &format!("{one}-word"), "Mine");
        let plain = says(&plain_badge(&base, "b"), "one-text", "Theirs");
        let plain = inks(&plain, &plain.bound_clone("one-use", "badge").expect("copy"), "red");
        for (main, branch, theirs) in [(&out, &plain, Side::Main), (&plain, &out, Side::Branch)] {
            every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                if picks[&format!("instance:{nested}:$")] == theirs && picks["instance:one-use:$"] != theirs {
                    let out = &doc.instances[&nested].root_id;
                    assert_eq!((parent(doc, out).as_deref(), ink(doc, out).as_deref()), (Some("home"), Some("red")), "{picks:?}");
                }
            });
        }
    }

    #[test]
    fn a_layer_moved_into_a_nested_instance_outlives_it() {
        let base = edit(&board_with_badges(), vec![slots("q", &["q-t"])]);
        let (one, _) = badge_in_one(&base);
        let moved = edit(&base, vec![to("card", Some(&one))]);
        for (main, branch) in [(&moved, &plain_badge(&base, "b")), (&plain_badge(&base, "b"), &moved)] {
            every_mix(&base, main, branch, |merged, _| {
                assert_instances_mirror(&merged.document);
                assert_eq!(parent(&merged.document, "label").as_deref(), Some("card"));
            });
        }
    }

    #[test]
    fn what_a_side_put_in_a_copy_goes_out_of_it_when_that_is_no_slot() {
        let base = edit(&board_with_panels(), vec![insert(layer("wrap", Some("a"), 5.0))]);
        let wrap = base.bound_clone("one-use", "wrap").expect("copy");
        let put = edit(&edit(&base, vec![slots("p", &["tray", "a"])]), vec![to("one-text", Some(&wrap))]);
        let moved = edit(&base, vec![to("wrap", Some("t"))]);
        for (main, branch) in [(&put, &moved), (&moved, &put)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(&merged.document);
            assert_eq!(parent(&merged.document, "one-text").as_deref(), Some("one-a"));
        }
    }

    #[test]
    fn an_interaction_on_a_copy_follows_the_copy_it_targets() {
        use crate::interactions::{ATTRIBUTE, Action, Interaction, Trigger};
        let base = board_with_panels();
        let again = edit(&edit(&base, vec![delete("a")]), vec![insert(layer("a", Some("t"), 1.0)), insert(words("text", "a", 1.0))]);
        let two = again.bound_clone("two-use", "a").expect("copy");
        let hide = Interaction { id: "hide".into(), trigger: Trigger::Click, action: Action::SetAttribute { target: two, name: "hidden".into(), value: None } };
        let raw = serde_json::to_string(&[hide]).expect("json");
        let value = crate::Override::Attributes { attributes: [(ATTRIBUTE.to_owned(), Some(raw))].into(), properties: Default::default() };
        let again = edit(&again, vec![Operation::InstanceSetOverride { instance_id: "two-use".into(), id: "two-b".into(), value }]);
        let edited = says(&base, "one-text", "Mine");
        for (main, branch) in [(&edited, &again), (&again, &edited)] {
            let (merged, _) = both_ways(&base, main, branch);
            let doc = &merged.document;
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            let two = doc.bound_clone("two-use", "a").expect("copy");
            assert!(matches!(&doc.interactions("two-b")[..], [Interaction { action: Action::SetAttribute { target, .. }, .. }] if *target == two), "{:?} {two}", doc.interactions("two-b"));
        }
    }

    #[test]
    fn a_plain_layer_in_the_place_of_an_instance_does_not_need_its_component() {
        let base = board_with_badges();
        let plain = edit(&plain_badge(&base, "b"), vec![Operation::ComponentDelete { id: "q".into() }]);
        let edited = edit(&base, vec![retext("note")]);
        for (main, branch) in [(&edited, &plain), (&plain, &edited)] {
            let (merged, _) = both_ways(&base, main, branch);
            let doc = &merged.document;
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(doc);
            assert!(!doc.components.contains_key("q") && !doc.nodes.contains_key("q-t"));
        }
    }

    #[test]
    fn a_new_nested_instance_follows_out_the_frame_it_was_added_to() {
        let base = board_with_badges();
        let added = edit(&base, vec![Operation::InstanceCreate {
            id: Some("extra".into()), root_id: Some("extra-badge".into()), component_id: "q".into(), parent_id: Some("a".into()),
            order: 3.0, props: Default::default(), slots: Default::default(),
        }]);
        let copy = added.bound_clone("one-use", "extra-badge").expect("copy");
        let added = edit(&added, vec![Operation::InstanceSetOverride {
            instance_id: added.instance_rooted_at(&copy).expect("nested instance").id.clone(), id: format!("{copy}-word"), value: crate::Override::Text { text: "Mine".into() },
        }]);
        let deleted = edit(&base, vec![delete("a"), delete("word")]);
        for (main, branch) in [(&deleted, &added), (&added, &deleted)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_eq!((&merged.document.nodes, &merged.document.instances), (&deleted.nodes, &deleted.instances));
        }
    }

    #[test]
    fn a_new_instance_takes_a_layer_into_the_slot_its_template_layer_went_into() {
        let base = board_with_panels();
        let moved = edit(&base, vec![insert(layer("wrap", Some("b"), 5.0)), to("text", Some("wrap"))]);
        let used = edit(&base, vec![slots("p", &["tray", "b"]), panel("three", "home", 9.0)]);
        for (main, branch) in [(&moved, &used), (&used, &moved)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(&merged.document);
            assert_eq!(parent(&merged.document, "three-text").as_deref(), Some("three-b"), "`wrap` is no part of the new instance");
        }
    }

    #[test]
    fn a_detached_instance_keeps_its_layers_where_they_are() {
        let base = board_with_panels();
        let detached = edit(&detach(&base, "one-use"), vec![to("one-text", Some("one-b")), retext("one-note")]);
        let edited = edit(&base, vec![retext("label")]);
        for (main, branch) in [(&detached, &edited), (&edited, &detached)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert!(review.conflicts.is_empty(), "{:?}", review.unresolved);
            assert_eq!(review.document.nodes, edit(&detached, vec![retext("label")]).nodes);
            assert_eq!(review.document.instances, detached.instances);
        }
    }

    #[test]
    fn a_new_instance_of_a_component_the_other_side_deleted_is_a_choice() {
        let base = board_with_a_button();
        let unused = edit(&base, vec![Operation::InstanceDelete { id: "i".into() }]);
        let used = edit(&unused, vec![Operation::InstanceCreate {
            id: Some("j".into()), root_id: Some("fresh".into()), component_id: "c".into(), parent_id: Some("home".into()),
            order: 5.0, props: Default::default(), slots: Default::default(),
        }]);
        let deleted = edit(&unused, vec![Operation::ComponentDelete { id: "c".into() }]);
        for (main, branch) in [(&deleted, &used), (&used, &deleted)] {
            let (kept_main, took_branch) = both_ways(&unused, main, branch);
            assert_eq!(kept_main.unresolved, ["component:c:$"]);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!((&doc.nodes, &doc.instances, &doc.components), (&side.nodes, &side.instances, &side.components));
                assert_eq!(doc.stylesheets, side.stylesheets);
            }
        }
    }

    #[test]
    fn a_layer_moved_into_what_became_a_slot_is_the_instance_s_own() {
        let base = board_with_panels();
        let main = edit(&base, vec![
            Operation::InstanceSetOverride { instance_id: "one-use".into(), id: "one-text".into(), value: crate::Override::Text { text: "Mine".into() } },
            to("a", Some("b")),
        ]);
        let branch = edit(&base, vec![slots("p", &["tray", "b"])]);
        for (main, branch) in [(&main, &branch), (&branch, &main)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
            assert_instances_mirror(&merged.document);
            assert_eq!(parent(&merged.document, "one-a").as_deref(), Some("one-b"));
            assert!(!merged.document.is_bound("one-a"));
            assert!(merged.document.node_html("one").contains("Mine"), "the layer keeps the text it had in the instance");
        }
    }

    #[test]
    fn a_layer_moved_into_a_new_instance_s_slot_keeps_the_slot() {
        let base = board_with_panels();
        let moved = edit(&base, vec![
            panel("three", "home", 9.0),
            to("card", Some("three-tray")),
        ]);
        let deleted = edit(&base, vec![delete("tray")]);
        for (main, branch) in [(&moved, &deleted), (&deleted, &moved)] {
            let review = every_mix(&base, main, branch, |merged, _| assert_instances_mirror(&merged.document));
            assert_eq!(review.unresolved, ["node:card:parentId"]);
            let (kept_main, took_branch) = both_ways(&base, main, branch);
            for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
                assert_eq!(parent(doc, "card"), parent(side, "card"));
                assert_eq!(doc.nodes.contains_key("tray"), side.nodes.contains_key("tray"));
            }
        }
    }

    #[test]
    fn a_merge_leaves_an_instance_the_engine_left_short_as_it_was() {
        // What a slot held by default joins the template when the slot goes, but not the instances.
        let filled = edit(&board_with_panels(), vec![insert(words("hint", "tray", 1.0))]);
        let base = edit(&filled, vec![Operation::ComponentSetProps { id: "p".into(), props: Vec::new() }]);
        let main = edit(&base, vec![retext("label")]);
        let branch = edit(&base, vec![retext("text")]);
        let (merged, _) = both_ways(&base, &main, &branch);
        assert!(merged.conflicts.is_empty(), "{:?}", merged.unresolved);
        assert_eq!(ids(&merged.document), ids(&base));
    }

    #[test]
    fn components_nested_in_each_other_say_what_to_undo() {
        let base = edit(&board_with_panels(), vec![Operation::ComponentDefine {
            component: Component { id: "q".into(), name: "Badge".into(), template_root_ids: vec!["q-t".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: vec![layer("q-t", None, 1.0)], stylesheet: None,
        }]);
        let nest = |id: &str, component: &str, parent: &str| edit(&base, vec![Operation::InstanceCreate {
            id: Some(id.into()), root_id: Some(format!("{id}-root")), component_id: component.into(), parent_id: Some(parent.into()),
            order: 9.0, props: Default::default(), slots: Default::default(),
        }]);
        let error = merge(&base, &nest("in-panel", "q", "b"), &nest("in-badge", "p", "q-t"), &BTreeMap::new()).expect_err("a loop").to_string();
        assert!(error.contains("“Panel” and “Badge” would end up inside each other. Take one of them out"), "{error}");
    }

    fn rule(id: &str, order: f64) -> StyleRule {
        StyleRule { id: id.into(), selector: format!(".{id}"), declarations: Default::default(), conditions: Vec::new(), order }
    }
    fn sheet(id: &str) -> StyleSheet {
        let root = StyleRule {
            id: format!("{id}-root"), selector: ":root".into(), conditions: Vec::new(), order: 1.0,
            declarations: serde_json::from_value(serde_json::json!({ "--ink": "black" })).expect("declarations"),
        };
        let plain = rule(&format!("{id}-plain"), 2.0);
        StyleSheet {
            id: id.into(), name: id.into(), order: 1.0,
            rule_order: vec![root.id.clone(), plain.id.clone()],
            rules: [root, plain].into_iter().map(|r| (r.id.clone(), r)).collect(),
        }
    }

    #[test]
    fn deleting_a_stylesheet_the_other_side_edited_is_a_conflict() {
        let base = edit(&board(), vec![Operation::StylesheetInsert { stylesheet: sheet("theme") }]);
        let deleted = edit(&base, vec![Operation::StylesheetDelete { id: "theme".into() }]);
        let token = base.variable_ops(&[("ink".to_owned(), Some("blue".to_owned()))].into()).expect("token edit");
        let edits = [
            token,
            vec![Operation::RuleInsert { stylesheet_id: "theme".into(), rule: rule("added", 3.0) }],
            vec![Operation::RuleDelete { stylesheet_id: "theme".into(), id: "theme-plain".into() }],
            vec![Operation::RuleMove { stylesheet_id: "theme".into(), id: "theme-plain".into(), order: 0.5 }],
            vec![Operation::StylesheetPatch { id: "theme".into(), patch: ops::StylesheetPatch { name: Some("Brand".into()), order: None } }],
        ];
        for edited in edits.map(|ops| edit(&base, ops)) {
            for (main, branch) in [(&deleted, &edited), (&edited, &deleted)] {
                let (kept_main, took_branch) = both_ways(&base, main, branch);
                assert_eq!(kept_main.unresolved, ["stylesheet:theme:$"]);
                let conflict = &kept_main.conflicts[0];
                assert_eq!((conflict.scope, conflict.target_id.as_str()), (Scope::Stylesheet, "theme"));
                assert_eq!((conflict.main.is_none(), conflict.draft.is_none()), (main == &deleted, branch == &deleted));
                // The survivor keeps every rule, the untouched ones too; the deletion leaves none.
                assert_eq!(kept_main.document.stylesheets, main.stylesheets);
                assert_eq!(kept_main.document.stylesheet_order, main.stylesheet_order);
                assert_eq!(took_branch.document.stylesheets, branch.stylesheets);
                assert_eq!(took_branch.document.stylesheet_order, branch.stylesheet_order);
            }
        }
        for (main, branch) in [(&deleted, &base), (&base, &deleted)] {
            let (merged, _) = both_ways(&base, main, branch);
            assert!(merged.conflicts.is_empty() && merged.document.stylesheets.is_empty(), "an untouched stylesheet just goes");
        }
    }

    /// Small random edits on both sides, merged under every mix of picks: whatever the shape,
    /// no layer goes missing unless a side deleted it and the person agreed.
    #[test]
    fn no_mix_of_moves_deletes_and_picks_loses_a_layer() {
        let base = edit(&Document::empty("d", "D", 0.0), vec![
            insert(layer("a", None, 1.0)), insert(layer("b", Some("a"), 1.0)), insert(layer("c", Some("b"), 1.0)),
            insert(layer("d", Some("b"), 2.0)), insert(layer("e", Some("a"), 2.0)), insert(layer("f", None, 2.0)),
            insert(layer("g", Some("f"), 1.0)), insert(layer("h", None, 3.0)),
        ]);
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let mut conflicted = 0;
        for case in 0..1500 {
            let mut side = |prefix: &str| {
                let mut doc = base.clone();
                for step in 0..1 + below(4) {
                    let mut known: Vec<String> = doc.nodes.keys().cloned().collect();
                    known.sort();
                    if known.is_empty() { break; }
                    let id = known[below(known.len())].clone();
                    let target = (below(5) > 0).then_some(&known[below(known.len())]).map(String::as_str);
                    let fresh = format!("{prefix}{step}");
                    let ops = match below(8) {
                        0..=3 => vec![to(&id, target)],
                        4 | 5 => vec![delete(&id)],
                        6 => vec![insert(layer(&fresh, target, 5.0)), to(&id, Some(&fresh))],
                        _ => vec![Operation::NodePatch { id, patch: NodePatch::Element { tag: Some(fresh), attributes: Default::default(), styles: Default::default() } }],
                    };
                    // A move into its own subtree is refused, as in the editor.
                    if let Ok(next) = doc.apply(&Transaction::new("Edit", ops)) { doc = next.document; }
                }
                doc
            };
            let (main, branch) = (side("m"), side("n"));
            let review = merge(&base, &main, &branch, &BTreeMap::new()).expect("review merges");
            conflicted += usize::from(!review.conflicts.is_empty());
            let mixes = 1_usize << review.conflicts.len().min(5);
            for mix in 0..mixes {
                let picks: BTreeMap<_, _> = review.conflicts.iter().enumerate()
                    .map(|(i, c)| (c.id.clone(), if mix >> (i % 5) & 1 == 1 { Side::Branch } else { Side::Main })).collect();
                let merged = merge(&base, &main, &branch, &picks).expect("picked merges");
                let context = || format!("case {case}, picks {picks:?}\nmain {}\nbranch {}\nmerged {}", main.to_json(), branch.to_json(), merged.document.to_json());
                assert_eq!(merged.conflicts, review.conflicts, "{}", context());
                assert!(merged.unresolved.is_empty(), "{}", context());
                assert_sound(&merged.document);
                let has = |id: &str| merged.document.nodes.contains_key(id);
                for id in main.nodes.keys().chain(branch.nodes.keys()).collect::<BTreeSet<_>>() {
                    match (base.nodes.get(id), main.nodes.get(id), branch.nodes.get(id)) {
                        (_, Some(m), Some(b)) => {
                            assert!(has(id), "`{id}` is on both sides and was lost: {}", context());
                            let place = merged.document.nodes[id].parent_id();
                            assert!(place == m.parent_id() || place == b.parent_id(), "`{id}` went somewhere new: {}", context());
                            // Both moves are taken, or the layer is listed: as itself or in its loop.
                            let was = base.nodes[id].parent_id();
                            let expected = if m.parent_id() == was { b.parent_id() } else { m.parent_id() };
                            let listed = review.conflicts.iter().any(|c| c.path == "parentId"
                                && (c.target_id == *id || c.main.as_ref().is_some_and(|v| v.get(id).is_some())));
                            assert!(listed || place == expected, "`{id}` lost its move without a conflict: {}", context());
                        }
                        // One side deleted it: gone unless it was edited and picked, or is needed.
                        (Some(was), Some(now), None) | (Some(was), None, Some(now)) => {
                            let picked = picks.get(&format!("node:{id}:$"));
                            assert_eq!(picked.is_some(), was != now, "`{id}` was edited and deleted: {}", context());
                            let keeper = if main.nodes.contains_key(id) { Side::Main } else { Side::Branch };
                            assert!(picked != Some(&keeper) || has(id), "`{id}` was picked and lost: {}", context());
                            assert!(!review.conflicts.is_empty() || !has(id), "`{id}` came back without a conflict: {}", context());
                            // Whatever nobody touched goes or stays with its frame.
                            let frame = was.parent_id().filter(|frame| main.nodes.contains_key(frame) != branch.nodes.contains_key(frame));
                            assert!(was != now || frame.is_none_or(|frame| has(id) == has(frame)), "`{id}` left its frame: {}", context());
                        }
                        // New: there exactly while the frame it was made in is.
                        (None, Some(new), None) | (None, None, Some(new)) => {
                            assert_eq!(has(id), new.parent_id().is_none_or(has), "`{id}` left its frame: {}", context());
                        }
                        _ => {}
                    }
                }
            }
        }
        assert!(conflicted > 300, "the cases reach the conflicts they are for: {conflicted}");
    }

    /// The same for components: whatever two people do to templates, instances, slots and what is
    /// in them, every mix of picks leaves each instance an exact copy of its template.
    #[test]
    fn no_mix_of_component_edits_and_picks_breaks_an_instance() {
        for older in [false, true] {
            mix_component_edits(0x9E37_79B9_7F4A_7C15, 600, "", older);
        }
    }

    /// And the same while Main links layers and instances to components, some of them ones the
    /// branch has never seen.
    #[test]
    fn no_link_on_main_breaks_a_mix_of_component_edits_and_picks() {
        for older in [false, true] {
            mix_component_edits(0x9E37_79B9_7F4A_7C15, 400, "m", older);
        }
    }

    /// In a Git merge either side can, and both at once: the same layers to the same component or to
    /// another one.
    #[test]
    fn no_links_on_both_sides_break_a_mix_of_component_edits_and_picks() {
        for older in [false, true] {
            mix_component_edits(0x9E37_79B9_7F4A_7C15, 400, "mn", older);
        }
    }

    /// `linkers` has the prefix of each side that links: Main's is `m`, the branch's `n`. The design is
    /// an `older` one if its copies have ids that say nothing (see `named_by_chance`).
    fn mix_component_edits(seed: u64, cases: usize, linkers: &str, older: bool) {
        let links = !linkers.is_empty();
        seed_ids(seed);
        let component = |id: &str, name: &str, root: &str| Component { id: id.into(), name: name.into(), template_root_ids: vec![root.into()], stylesheet_id: None, description: None, props: Vec::new(), program: None };
        let base = edit(&board_with_panels(), vec![
            Operation::ComponentDefine { component: component("r", "Mark", "r-t"), template: vec![layer("r-t", None, 1.0), words("sign", "r-t", 1.0)], stylesheet: None },
            Operation::ComponentDefine { component: component("q", "Badge", "q-t"), template: vec![layer("q-t", None, 1.0), words("word", "q-t", 1.0), layer("dot", Some("q-t"), 2.0)], stylesheet: None },
            Operation::InstanceCreate {
                id: Some("nested".into()), root_id: Some("badge".into()), component_id: "q".into(), parent_id: Some("b".into()),
                order: 3.0, props: Default::default(), slots: Default::default(),
            },
        ]);
        let base = if older { named_by_chance(&board_with_panels(), &base, &["badge"]) } else { base };
        let badge = |id: &str| {
            let [root, word, dot] = ["t", "word", "dot"].map(|part| format!("{id}-{part}"));
            vec![
                Operation::ComponentDefine { component: component(id, "Badge", &root), template: vec![layer(&root, None, 1.0), words(&word, &root, 1.0), layer(&dot, Some(&root), 2.0)], stylesheet: None },
                Operation::NodePatch { id: word, patch: NodePatch::Text { text: "word".into() } },
            ]
        };
        let spot = |id: &str| {
            let root = format!("{id}-t");
            Operation::ComponentDefine { component: component(id, "Spot", &root), template: vec![layer(&root, None, 1.0), layer(&format!("{id}-d"), Some(&root), 1.0)], stylesheet: None }
        };
        let kit = |id: &str, frame: &str| Operation::InstanceCreate {
            id: Some(format!("{id}-use")), root_id: Some(id.into()), component_id: "k".into(), parent_id: Some(frame.into()), order: 6.0, props: Default::default(), slots: Default::default(),
        };
        let base = if links {
            edit(&base, [badge("q2"), vec![
                spot("s"), insert(layer("wrap", Some("home"), 8.0)), insert(layer("cs", Some("wrap"), 1.0)), insert(layer("cs-d", Some("cs"), 1.0)),
                // As `wrap` is, so that one side can link that and the other what is in it.
                Operation::ComponentDefine { component: component("w", "Wrap", "w-t"), template: vec![layer("w-t", None, 1.0), layer("w-s", Some("w-t"), 1.0), layer("w-d", Some("w-s"), 1.0)], stylesheet: None },
                // Nothing in a component with a slot can be linked, and the panel has one.
                Operation::ComponentDefine { component: component("k", "Kit", "k-t"), template: vec![layer("k-t", None, 1.0), layer("sp", Some("k-t"), 1.0), layer("sp-d", Some("sp"), 1.0)], stylesheet: None },
                kit("kit", "card"), kit("tool", "spare"),
                Operation::InstanceCreate { id: Some("lone".into()), root_id: Some("lonely".into()), component_id: "q".into(), parent_id: Some("spare".into()), order: 1.0, props: Default::default(), slots: Default::default() },
            ]].concat())
        } else { base };
        // Links some of the two pairs of plain layers, what is around one of them, and the lone badge.
        let mut nested = 0;
        let mut link = |doc: &mut Document, some: usize, new: Option<[&'static str; 2]>| {
            if let Some([new_spot, new_badge]) = new {
                *doc = edit(doc, [badge(new_badge), vec![spot(new_spot)]].concat());
            }
            let [to_spot, to_badge] = new.unwrap_or(["s", "q2"]);
            let mut made = false;
            for (bit, root, to) in [(1, "sp", to_spot), (8, "wrap", "w"), (2, "cs", to_spot), (4, "lone", to_badge)] {
                let plan = if root == "lone" { doc.plan_relink(root, &[to.into()]) } else { crate::relink::LayerIndex::new(doc).plan(doc, root, to) };
                if some & bit != 0 && let Ok(op) = plan && let Ok(done) = doc.apply(&Transaction::new("Link", vec![op])) {
                    (*doc, made) = (done.document, true);
                    nested += usize::from(root == "sp");
                }
            }
            made
        };
        // The engine can also leave a component that no instance of is sound.
        let works = |doc: &Document| {
            let uses = doc.components.keys().map(|id| Operation::InstanceCreate {
                id: None, root_id: None, component_id: id.clone(), parent_id: None, order: 9.0, props: Default::default(), slots: Default::default(),
            }).collect();
            doc.apply(&Transaction::new("Use", uses)).is_ok_and(|used| check_instances(&used.document).is_ok())
        };
        let mut state = seed;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let (mut checked, mut conflicted, mut linked, mut mixes, mut unsound, mut reused) = (0, 0, 0, 0, 0, 0);
        for case in 0..cases {
            // Half of the cases start from a shape a plain mix is rarely in: an override in a new
            // instance of a panel the other side deletes a part of, a new slot on each side, or a
            // nested instance that a side moves into a new slot and makes a plain layer there,
            // while the other moves it elsewhere and has an override on a new copy.
            type Edits = &'static [(usize, &'static str)];
            let (with_use, with_deletion, with_slot): (Edits, Edits, Edits) = (&[(9, "part"), (11, "part")], &[(4, "part")], &[(14, "part")]);
            let (replaced, moved): (Edits, Edits) = (&[(0, "badge"), (14, "frame"), (16, "badge")], &[(0, "badge"), (9, "part"), (11, "part")]);
            let (main_first, branch_first): (Edits, Edits) = match case % 10 {
                1 => (with_use, with_deletion),
                2 => (with_deletion, with_use),
                3 => (with_slot, with_slot),
                4 => (replaced, moved),
                5 => (moved, replaced),
                _ => (&[], &[]),
            };
            let mut side = |prefix: &str, first: Edits| {
                let frame = ["a", "b", "t"][below(3)];
                let (mut doc, mut edits) = (base.clone(), first.len() + 1 + below(4));
                // One that the other side can link to, which is no use to anyone yet.
                if links && below(3) == 0 {
                    doc = edit(&doc, vec![Operation::ComponentDelete { id: ["s", "q2", "w"][below(3)].into() }]);
                }
                let links_at = if linkers.contains(prefix) { below(4) } else { usize::MAX };
                for step in 0..24 {
                    if step == links_at {
                        // Two sides can have the same new component, as after a cherry-pick, or each its own.
                        let some = 1 + below(15);
                        let new = (below(2) == 0).then(|| if prefix == "n" && below(2) == 0 { ["s8", "q8"] } else { ["s9", "q9"] });
                        linked += usize::from(link(&mut doc, some, new));
                    }
                    let mut known: Vec<String> = doc.nodes.keys().cloned().collect();
                    if edits == 0 || known.is_empty() { break; }
                    known.sort();
                    let mut uses: Vec<Instance> = doc.instances.values().cloned().collect();
                    uses.sort_by(|a, b| a.id.cmp(&b.id));
                    let mut pick = || known[below(known.len())].clone();
                    let (mut id, mut target, fresh) = (pick(), pick(), format!("{prefix}{step}"));
                    let mut component = if below(3) > 0 { "p" } else { "q" };
                    let mut edit = below(19);
                    if let Some((first, on)) = first.get(step) {
                        let part = match *on { "part" => ["a", "b", "text", "note", "badge"][below(5)], "frame" => frame, on => on };
                        (edit, id, target, component) = (*first, part.into(), if *first == 0 { frame } else { "home" }.into(), "p");
                        uses.retain(|inst| if edit == 16 { inst.root_id == id } else { !base.instances.contains_key(&inst.id) });
                    }
                    let ops = match edit {
                        0..=3 => vec![to(&id, Some(&target))],
                        // The engine lets a template root go without its component.
                        4 | 5 if !matches!(id.as_str(), "t" | "q-t" | "r-t") => vec![delete(&id)],
                        6 | 7 => vec![insert(layer(&fresh, Some(&target), 5.0)), to(&id, Some(&fresh))],
                        8 => {
                            let styles = [("--ink".to_owned(), Some(fresh.clone()))].into();
                            let patch = match &doc.nodes[&id] {
                                Node::Text(_) => NodePatch::Text { text: fresh },
                                Node::Element(_) if below(3) > 0 => NodePatch::Element { tag: None, attributes: Default::default(), styles },
                                Node::Element(_) => NodePatch::Element { tag: Some(fresh), attributes: Default::default(), styles: Default::default() },
                            };
                            vec![Operation::NodePatch { id, patch }]
                        }
                        // Nesting goes one way here; `components_nested_in_each_other…` has the other.
                        9 | 10 if component == "q" && doc.template_owner(&target).as_deref() != Some("r") || !matches!(doc.template_owner(&target).as_deref(), Some("q" | "r")) => vec![Operation::InstanceCreate {
                            id: Some(format!("{fresh}-use")), root_id: Some(fresh), component_id: component.into(), parent_id: Some(target),
                            order: 4.0, props: Default::default(), slots: Default::default(),
                        }],
                        11 | 12 if !uses.is_empty() => {
                            let inst = &uses[below(uses.len())];
                            let live = inst.bindings.keys().nth(below(inst.bindings.len())).expect("binding").clone();
                            let value = if matches!(doc.nodes[&live], Node::Text(_)) { crate::Override::Text { text: fresh } } else {
                                crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some(fresh))].into() }
                            };
                            vec![Operation::InstanceSetOverride { instance_id: inst.id.clone(), id: live, value }]
                        }
                        13 if !uses.is_empty() => {
                            let inst = &uses[below(uses.len())];
                            let layers = clipboard::Layers::standalone(&doc, std::slice::from_ref(&inst.root_id), Some(&inst.id)).expect("layers");
                            let mut ops = vec![Operation::InstanceDelete { id: inst.id.clone() }];
                            if below(2) == 0 { ops.push(layers.into_operation()); }
                            ops
                        }
                        // Something else where an instance was, under its id.
                        16 if !uses.is_empty() => {
                            let inst = &uses[below(uses.len())];
                            let node = &doc.nodes[&inst.root_id];
                            let plain = insert(layer(node.id(), node.parent_id(), node.order()));
                            vec![Operation::InstanceDelete { id: inst.id.clone() }, match (below(4), node.parent_id()) {
                                (0, Some(frame)) => insert(words(node.id(), frame, node.order())),
                                (1, Some(frame)) if doc.template_owner(frame).as_deref() != Some("r") => Operation::InstanceCreate {
                                    id: Some(format!("{fresh}-use")), root_id: Some(inst.root_id.clone()), component_id: "r".into(), parent_id: Some(frame.into()),
                                    order: node.order(), props: Default::default(), slots: Default::default(),
                                },
                                _ => plain,
                            }]
                        }
                        // Text where an element was, or the other way around.
                        17 if doc.nodes[&id].parent_id().is_some() => {
                            let node = &doc.nodes[&id];
                            let frame = node.parent_id().unwrap_or_default();
                            vec![delete(&id), insert(if node.as_element().is_none() { layer(&id, Some(frame), node.order()) } else { words(&id, frame, node.order()) })]
                        }
                        // An instance where a plain layer was.
                        18 if doc.nodes[&id].parent_id().is_some() && !matches!(doc.template_owner(&id).as_deref(), Some("q" | "r")) => {
                            let node = &doc.nodes[&id];
                            vec![delete(&id), Operation::InstanceCreate {
                                id: Some(format!("{fresh}-use")), root_id: Some(id.clone()), component_id: "q".into(), parent_id: node.parent_id().map(Into::into),
                                order: node.order(), props: Default::default(), slots: Default::default(),
                            }]
                        }
                        14 => {
                            // One more slot, or this one instead of the others.
                            let mut props = doc.components.get(component).map(|c| c.props.clone()).filter(|_| below(3) > 0).unwrap_or_default();
                            props.push(PropDef { name: fresh, kind: PropKind::Slot { target: id } });
                            vec![Operation::ComponentSetProps { id: component.into(), props }]
                        }
                        _ => uses.iter().filter(|i| i.component_id == component && doc.template_owner(&i.root_id).is_none() && doc.parent_instance(i).is_none())
                            .map(|i| Operation::InstanceDelete { id: i.id.clone() }).chain([Operation::ComponentDelete { id: component.into() }]).collect(),
                    };
                    // What the engine refuses is no edit; what it leaves broken on its own is not the merge's.
                    let edits_made = Transaction::new("Edit", ops);
                    if let Ok(next) = doc.apply(&edits_made) {
                        let mut next = next.document;
                        if older {
                            let added: Vec<&str> = edits_made.operations.iter().filter_map(|op| match op {
                                Operation::NodeInsert { node } => Some(node.id()),
                                Operation::InstanceCreate { root_id, .. } => root_id.as_deref(),
                                _ => None,
                            }).collect();
                            next = named_by_chance(&doc, &next, &added);
                        }
                        for inst in next.instances.values_mut() { inst.overrides.retain(|live, _| inst.bindings.contains_key(live)); }
                        if works(&next) {
                            doc = next;
                            edits -= 1;
                        }
                    }
                }
                doc
            };
            let sides = [side("m", main_first), side("n", branch_first)];
            // What a side put in the place of something else has copies with the ids of the ones that were
            // there. The checks below know a layer by its id, so they need those to have names of their own.
            let ([main, branch], ids) = merge::name_replaced_apart(&base, &sides[0], &sides[1]);
            let (main, branch) = (main.into_owned(), branch.into_owned());
            assert!(!older || ids.0.is_empty() && ids.1.is_empty(), "case {case}: {ids:?}");
            reused += usize::from(sides != [main.clone(), branch.clone()]);
            checked += 1;
            let review = every_mix(&base, &main, &branch, |merged, picks| {
                let doc = &merged.document;
                // The sides as they are merge to the same, and with the ids that the picked side has.
                let as_it_is = merge(&base, &sides[0], &sides[1], picks).expect("merges with the ids as they are");
                let mut named_back = doc.clone();
                merge::name_replaced_back(&mut named_back, &ids);
                assert!(as_it_is.document == named_back && as_it_is.conflicts == merged.conflicts && as_it_is.unresolved.is_empty(), "case {case}, picks {picks:?}");
                let listed = || merged.conflicts.iter().map(|c| c.id.as_str()).collect::<Vec<_>>();
                let context = || format!("case {case}, picks {picks:?} of {:?}\nmain {}\nbranch {}\nmerged {}", listed(), main.to_json(), branch.to_json(), doc.to_json());
                assert_sound(doc);
                // The engine fills in what an instance linked inside a component holds twice, once it
                // holds an instance itself: a new instance of the outer component is wrong without any merge.
                let inside = |id: &str, root: &str| std::iter::successors(doc.nodes[id].parent_id(), |at| doc.nodes[*at].parent_id()).any(|at| at == root);
                if doc.instances.values().filter(|inst| inst.populated).any(|outer| doc.instances.values().any(|inner| inside(&inner.root_id, &outer.root_id))) {
                    unsound += 1;
                    return;
                }
                mixes += 1;
                // Content outlives a slot that is taken away, as in the engine, which will not
                // duplicate such an instance. Check it without that content, which must not be
                // something the instance around it also has a copy of. A copy given another tag is a
                // layer of its own, and so is a nested instance taken apart: no override says that.
                let holder = |doc: &Document, id: &str| doc.instances.values().find(|inst| inst.root_id != id && inst.bindings.contains_key(id)).cloned();
                // A copy is known by its instance and template layer: the merge can use the other side's name.
                let named = |id: &str| -> Vec<String> {
                    let mut names = vec![id.to_owned()];
                    let versions = [&base, &main, &branch, doc];
                    for inst in versions.iter().flat_map(|doc| doc.instances.values()) {
                        let Some(template) = inst.bindings.get(id).filter(|_| inst.root_id != id) else { continue };
                        // So is an instance by its root and component: each side can have linked the same layers.
                        let alike = |doc: &'_ Document| doc.instance_rooted_at(&inst.root_id).filter(|twin| twin.component_id == inst.component_id).map(|twin| twin.id.clone());
                        let twins = versions.iter().filter_map(|doc| doc.instances.get(&inst.id).or_else(|| doc.instances.get(&alike(doc)?)).or_else(|| {
                            let (outer, copied) = versions.iter().find_map(|doc| holder(doc, &inst.root_id).map(|outer| (outer.id.clone(), outer.bindings[&inst.root_id].clone())))?;
                            let root = doc.instances.get(&outer)?.bindings.iter().find(|(_, template)| **template == copied)?.0;
                            doc.instance_rooted_at(root)
                        }));
                        // The badges have the same layers but for their ids.
                        let part = |of: &str| match of.split_once('-') { Some(("q" | "q2" | "q8" | "q9", part)) => format!("q-{part}"), _ if ["word", "dot"].contains(&of) => format!("q-{of}"), _ => of.to_owned() };
                        names.extend(twins.flat_map(|inst| inst.bindings.iter().filter(|(_, of)| part(of) == part(template)).map(|(live, _)| live.clone())));
                    }
                    names
                };
                fn parent_of<'a>(doc: &'a Document, id: &str) -> Option<&'a str> { doc.nodes.get(id)?.parent_id() }
                let guests: Vec<&Node> = doc.nodes.values().filter(|node| holder(doc, node.id()).is_none()
                    && node.parent_id().is_some_and(|frame| !doc.accepts_children(frame))
                    && [&main, &branch].iter().any(|side| named(node.id()).iter().any(|id| parent_of(side, id).is_some_and(|frame| named(frame).iter().any(|id| Some(id.as_str()) == node.parent_id())) && holder(side, id).is_none()))).collect();
                let mut rest = doc.clone();
                for guest in guests {
                    // What it was a copy of, which for the default content of a slot only its name says.
                    let was = [&base, &main, &branch].into_iter().find_map(|side| holder(side, guest.id()))
                        .map(|inst| (inst.id.clone(), inst.bindings[guest.id()].clone()))
                        .or_else(|| doc.instances.values().find_map(|inst| Some((inst.id.clone(), guest.id().strip_prefix(&format!("{}-", inst.root_id))?.to_owned()))));
                    if let Some((id, template)) = &was
                        && let Some(now) = doc.instances.get(id)
                        && std::iter::successors(guest.parent_id(), |at| parent_of(doc, at)).any(|at| at == now.root_id)
                    {
                        let made = |id: &str| (doc.element(id).map(|e| e.tag.clone()), doc.instance_rooted_at(id).map(|inst| inst.component_id.clone()));
                        // One taken apart holds layers of the instance's own, which no copy does.
                        let apart = doc.instance_rooted_at(guest.id()).is_none() && [&base, &main, &branch].iter().filter_map(|side| side.instance_rooted_at(guest.id()))
                            .flat_map(|was| was.bindings.keys()).any(|part| part != guest.id() && doc.nodes.contains_key(part));
                        assert!(apart || made(guest.id()) != made(template) || !now.bindings.values().any(|t| t == template), "`{}` is there twice: {}", guest.id(), context());
                    }
                    for id in std::iter::once(guest.id().to_owned()).chain(doc.descendants(&doc.index(), guest.id())) { rest.nodes.remove(&id); }
                }
                let left = rest.nodes.clone();
                rest.instances.retain(|_, inst| left.contains_key(&inst.root_id));
                check_instances(&rest).unwrap_or_else(|e| panic!("{e}: {}", context()));

                let bound = [&base, &main, &branch].map(Document::bound_index);
                // Whether what is around it in an instance is a plain layer after the merge, which has no other contents.
                let plain = |id: &str| [&main, &branch].iter().filter_map(|side| side.instance_rooted_at(side.nodes[id].parent_id()?)).any(|nested|
                    doc.nodes.contains_key(&nested.root_id) && doc.instance_rooted_at(&nested.root_id).is_none());
                for id in main.nodes.keys().filter(|id| branch.nodes.contains_key(id)) {
                    let own = !bound[1].contains_key(id) || !bound[2].contains_key(id);
                    let there = || named(id).iter().any(|id| doc.nodes.contains_key(id));
                    assert!(there() || bound.iter().any(|bound| bound.contains_key(id)) && !(own && plain(id)), "`{id}` is on both sides and was lost: {}", context());
                }
                // Text where a frame was is there if it was picked, and else it was a choice, which names it.
                for (side, other, keeper) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
                    for node in side.nodes.values().filter(|node| node.as_element().is_none() && !bound.iter().any(|bound| bound.contains_key(node.id()))) {
                        let id = node.id();
                        if base.element(id).is_none() || other.element(id).is_none() || doc.nodes.get(id).is_some_and(|now| now.as_element().is_none()) { continue; }
                        let root = |value: &Option<serde_json::Value>| value.as_ref().is_some_and(|value| value["rootId"] == id);
                        let instead = merged.conflicts.iter().any(|c| c.scope == Scope::Instance && c.path.is_empty() && [&c.base, &c.main, &c.draft].into_iter().any(root));
                        let pick = picks.get(&format!("node:{id}:$"));
                        assert!(instead || pick.is_some_and(|pick| *pick != keeper), "the text `{id}` was lost: {}", context());
                    }
                }
                let mark = |node: &Node| match node {
                    Node::Text(t) => Some(t.text.clone()),
                    Node::Element(e) => e.styles.get("--ink").cloned(),
                };
                // What was set on a part that the component it was linked to has no place for is a layer next to it.
                let beside = |id: &str| if links { format!("{id}-lone") } else { id.to_owned() };
                let shows = |id: &str, text: &str| named(id).iter().any(|id| [id, &beside(id)].iter().any(|id| doc.nodes.get(*id).and_then(mark).as_deref() == Some(text)));
                let listed = |ids: &[&str]| merged.conflicts.iter().any(|c| ids.iter().any(|id| named(id).iter().any(|id| *id == c.target_id || c.path.split('.').nth(1) == Some(id))));
                // Whether the layer itself is a choice, and not only what is set on it.
                let moved = |id: &str| merged.conflicts.iter().any(|c| c.scope == Scope::Node && named(id).contains(&c.target_id));
                // Whether the sides have different things under this id, and a choice was about one of them:
                // about the layer, what is in it, or an instance with a copy of any of that.
                let traded = |id: &str| {
                    let made = |doc: &Document| named(id).iter().find_map(|id| Some((doc.nodes.get(id)?.as_element().is_some(), doc.instance_rooted_at(id).map(|inst| inst.component_id.clone()))));
                    let versions = [&base, &main, &branch];
                    let mut about: BTreeSet<String> = named(id).into_iter().collect();
                    let instances = || versions.iter().flat_map(|doc| doc.instances.values());
                    for _ in 0..2 {
                        let inside: Vec<String> = versions.iter().flat_map(|doc| { let index = doc.index(); about.iter().flat_map(|id| doc.descendants(&index, id)).collect::<Vec<_>>() }).collect();
                        about.extend(inside);
                        let copies: Vec<String> = instances().flat_map(|inst| &inst.bindings).filter(|(_, of)| about.contains(*of)).map(|(live, _)| live.clone()).collect();
                        about.extend(copies);
                    }
                    let records: Vec<String> = instances().filter(|inst| inst.bindings.keys().any(|live| about.contains(live))).map(|inst| inst.id.clone()).collect();
                    about.extend(records);
                    made(&main) != made(&branch) && merged.conflicts.iter().any(|c| about.contains(&c.target_id))
                };
                for (side, other, keeper) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
                    // The other side alone has a nested instance there, whose edits were a choice. Where it took
                    // that out of the instance around it, both can be picked, and the layer shows one of them.
                    let swapped = |id: &str| named(id).iter().any(|id| side.instance_rooted_at(id).is_none()
                        && other.instance_rooted_at(id).and_then(|inst| picks.get(&format!("instance:{}:$", inst.id))).is_some_and(|pick| holder(other, id).is_some() || *pick != keeper));
                    // Whether `id` was added inside something the other side deleted: it follows that out.
                    let follows_out = |id: &str| {
                        let mut next: Vec<&str> = side.nodes[id].parent_id().into_iter().collect();
                        while let Some(at) = next.pop() {
                            if base.nodes.contains_key(at) || other.nodes.contains_key(at) {
                                if other.element(at).is_none() { return true; }
                            } else {
                                next.extend(side.nodes[at].parent_id());
                                next.extend(side.instances.values().filter_map(|inst| inst.bindings.get(at)).map(String::as_str));
                            }
                        }
                        false
                    };
                    for inst in side.instances.values() {
                        // The instance on the canvas this one is nested in, and what each layer on the way copies.
                        let (mut outer, mut copied, mut relinked) = (inst.clone(), Vec::new(), false);
                        while let Some(next) = holder(side, &outer.root_id) {
                            copied.push(next.bindings[&outer.root_id].clone());
                            // It is not in the component that the other side linked that to.
                            relinked |= picks.get(&format!("instance:{}:componentId", next.id)).is_some_and(|pick| *pick != keeper);
                            outer = next;
                        }
                        for (live, value) in &inst.overrides {
                            if base.instances.get(&inst.id).is_some_and(|was| was.overrides.get(live) == Some(value)) { continue; }
                            let text = match value {
                                crate::Override::Text { text } => text.clone(),
                                crate::Override::CustomProperties { properties } | crate::Override::Attributes { properties, .. } => properties["--ink"].clone().expect("ink"),
                            };
                            let kept = shows(live, &text);
                            // A template layer is text or an element, whatever is picked in two instances.
                            let other_kind = std::iter::once(&inst.bindings[live]).chain(&copied)
                                .any(|template| doc.nodes.get(template).zip(side.nodes.get(template)).is_some_and(|(now, was)| now.as_element().is_some() != was.as_element().is_some()))
                                // Nor in the component that the instance was linked to.
                                || doc.instances.get(&inst.id).filter(|now| now.component_id != inst.component_id).is_some_and(|now| {
                                    let part = now.bindings.iter().find(|(own, _)| named(live).contains(own));
                                    part.is_some_and(|(own, _)| doc.nodes[own].as_element().is_some() != side.nodes[live].as_element().is_some())
                                });
                            // The merge can use the other side's name for an instance too.
                            let roots = named(&inst.root_id);
                            let mut about: Vec<&str> = [&base, &main, &branch].iter().flat_map(|doc| doc.instances.values())
                                .filter(|own| own.component_id == inst.component_id && roots.contains(&own.root_id)).map(|own| own.id.as_str()).collect();
                            // A copy of linked layers in an instance the linking side does not have is named after its root.
                            let around: Vec<String> = std::iter::successors(Some(live.as_str()), |at| parent_of(side, at)).map(|at| format!("-{at}")).collect();
                            about.extend(merged.conflicts.iter().filter(|c| links && c.scope == Scope::Instance && around.iter().any(|at| c.target_id.ends_with(at))).map(|c| c.target_id.as_str()));
                            let choice: Vec<String> = about.iter().flat_map(|id| [format!("instance:{id}:$"), format!("instance:{id}:overrides.{live}")]).collect();
                            // A link gives the copy a record of its own, which can be a choice too, and what is set on it.
                            let own = |target: &str| around.iter().any(|at| target.ends_with(at)) || [&main, &branch].iter().filter_map(|doc| doc.instances.get(target)).any(|own| own.id != inst.id && own.bindings.contains_key(live));
                            let other_pick = links && merged.conflicts.iter().filter(|c| c.scope == Scope::Instance && picks.get(&c.id) != Some(&keeper))
                                .any(|c| c.path.starts_with(&format!("overrides.{live}")) || c.path.is_empty() && own(&c.target_id));
                            assert!(kept || other_pick || !choice.iter().any(|id| picks.get(id) == Some(&keeper)) || moved(live) || swapped(live) || other_kind || relinked, "the override on `{live}` was picked and lost: {}", context());
                            copied.push(inst.bindings[live].clone());
                            let added = |id: &str| !base.nodes.contains_key(id) && !other.nodes.contains_key(id);
                            let gone = (added(&outer.root_id) && follows_out(&outer.root_id))
                                || (!base.instances.contains_key(&inst.id) && base.nodes.contains_key(&outer.root_id) && other.element(&outer.root_id).is_none())
                                || (!base.instances.contains_key(&inst.id) && base.instances.contains_key(&outer.id) && !other.instances.contains_key(&outer.id) && !named(&inst.root_id).iter().any(|id| other.nodes.contains_key(id)))
                                || copied.iter().any(|template| added(template) && follows_out(template));
                            copied.pop();
                            let instead = || std::iter::once(&inst.root_id).chain(&copied).chain([&outer.root_id, &inst.bindings[live]]).any(|id| traded(id));
                            about.extend([live.as_str(), &outer.id, &outer.component_id]);
                            assert!(kept || gone || swapped(live) || instead() || listed(&about), "the override on `{live}` was lost: {}", context());
                        }
                    }
                    for node in side.nodes.values().filter(|node| !side.is_bound(node.id())) {
                        let Some(was) = base.nodes.get(node.id()) else { continue };
                        let Some(text) = mark(node).filter(|text| mark(was).as_ref() != Some(text)) else { continue };
                        // The instances it was in: a side that detached them edits their layers. And its
                        // template layer, when the edit was to that before the side freed the copy. An
                        // override of the other side goes over such an edit. And the instances with a copy of
                        // the one it was in the template, whose edits bring that one back.
                        let (mut held, mut overridden) = (vec![node.id().to_owned()], false);
                        held.extend([&base, &main, &branch].into_iter().flat_map(|doc| doc.instances.values().filter(|inst| {
                            holder(doc, &inst.root_id).is_some_and(|outer| outer.bindings[&inst.root_id] == node.id())
                        })).map(|inst| inst.id.clone()));
                        held.extend(base.instance_rooted_at(node.id()).map(|inst| inst.id.clone()));
                        if links {
                            held.extend([&main, &branch].iter().flat_map(|doc| doc.instances.values()).filter(|inst| inst.bindings.contains_key(node.id())).map(|inst| inst.id.clone()));
                            // The other side's link gave the copy here a record, named after it where that has none.
                            held.extend(merged.conflicts.iter().filter(|c| c.scope == Scope::Instance && c.target_id.ends_with(&format!("-{}", node.id()))).map(|c| c.target_id.clone()));
                        }
                        let mut at = node.id().to_owned();
                        while let Some(inst) = holder(&base, &at) {
                            let template = &inst.bindings[&at];
                            if side.nodes.get(template).and_then(mark).as_ref() == Some(&text) {
                                held.push(template.clone());
                                overridden |= other.instances.values().any(|inst| inst.overrides.contains_key(node.id()));
                            }
                            held.push(inst.id);
                            at = inst.root_id;
                        }
                        // Text where a frame was takes out what is in that, so a choice about any of it is one about this.
                        if node.as_element().is_none() && was.as_element().is_some() {
                            for id in doc.descendants(&doc.index(), node.id()) {
                                held.extend(doc.instance_rooted_at(&id).map(|inst| inst.id.clone()));
                                held.push(id);
                            }
                        }
                        let held: Vec<&str> = held.iter().map(String::as_str).collect();
                        assert!(shows(node.id(), &text) || overridden || listed(&held) || traded(node.id()), "the edit to `{}` was lost: {}", node.id(), context());
                    }
                }
            });
            // What a copy is, and where, is up to its template layer. It is a choice only once a side has
            // it as a layer of its own, and its place once that side put it elsewhere itself.
            let versions = [&base, &main, &branch];
            for (id, path) in review.conflicts.iter().filter(|c| c.scope == Scope::Node).map(|c| (c.target_id.as_str(), &c.path)) {
                let Some((inst, template)) = versions.iter().find_map(|doc| doc.instances.values()
                    .find(|inst| inst.root_id != id && inst.bindings.contains_key(id)).map(|inst| (&inst.id, &inst.bindings[id]))) else { continue };
                // The versions can have it under other names. Nor is one a side took apart a copy.
                let names: BTreeSet<&str> = versions.iter().filter_map(|doc| doc.instances.get(inst)).flat_map(|inst| &inst.bindings)
                    .filter(|(_, of)| *of == template).map(|(live, _)| live.as_str()).collect();
                let free = |side: &Document| side.instances.get(inst).is_none_or(|inst| names.iter().any(|id| side.nodes.contains_key(id) && !inst.bindings.contains_key(*id)));
                assert!(free(&main) || free(&branch), "case {case}: `{template}` is a choice for its copy `{id}` too\nmain {}\nbranch {}", main.to_json(), branch.to_json());
                if path != "parentId" { continue; }
                let nested = |doc: &Document| names.iter().any(|id| doc.instance_rooted_at(id).is_some());
                let put = |side: &Document| !side.instances.contains_key(inst) || !nested(side) && versions.iter().any(|doc| nested(doc)) || names.iter().filter(|id| !side.instances[inst].bindings.contains_key(**id)).filter_map(|id| side.nodes.get(id)).any(|node| {
                    let copied = node.parent_id().and_then(|frame| versions.iter().find_map(|doc| doc.instances.get(inst)?.bindings.get(frame)));
                    side.nodes.get(template).is_none_or(|source| source.parent_id() != copied.map(String::as_str) || source.as_element().is_some() != node.as_element().is_some())
                });
                assert!(put(&main) || put(&branch), "case {case}: the move of `{template}` is a choice for its copy `{id}` too\nmain {}\nbranch {}", main.to_json(), branch.to_json());
            }
            conflicted += usize::from(!review.conflicts.is_empty());
        }
        assert!(conflicted > checked / 5, "the cases reach the conflicts they are for: {conflicted} of {checked}");
        assert!(older || reused > checked / 10, "some of the sides reuse the ids of what they replaced: {reused} of {checked}");
        assert!(!links || linked > checked / 2 && nested > checked / 5, "the cases have links, and some in a component: {linked} and {nested} of {checked}");
        assert!(unsound <= if links { mixes / 20 } else { 0 }, "nearly all of the mixes are checked: {unsound} were not, next to {mixes}");
    }

    #[test]
    fn the_look_of_a_copy_is_one_choice_when_an_instance_took_its_place() {
        let define = |id: &str, name: &str, template: Vec<Node>| Operation::ComponentDefine {
            component: Component { id: id.into(), name: name.into(), template_root_ids: vec![format!("{id}-t")], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template, stylesheet: None,
        };
        let place = |id: &str, root: &str, component: &str, frame: &str| Operation::InstanceCreate {
            id: Some(id.into()), root_id: Some(root.into()), component_id: component.into(), parent_id: Some(frame.into()), order: 1.0, props: Default::default(), slots: Default::default(),
        };
        let set = |doc: &Document, root: &str, value: &str| {
            let own = doc.instance_rooted_at(root).or(doc.instances.values().find(|inst| inst.bindings.contains_key(root))).expect("an instance").id.clone();
            let look = crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some(value.to_owned()))].into() };
            edit(doc, vec![Operation::InstanceSetOverride { instance_id: own, id: root.into(), value: look }])
        };
        let copy = |doc: &Document| doc.instances["use"].bindings.iter().find(|(_, of)| *of == "part").expect("a copy").0.clone();
        let base = edit(&board(), vec![
            define("a", "Spot", vec![layer("a-t", None, 1.0), layer("a-d", Some("a-t"), 1.0)]),
            define("k", "Kit", vec![layer("k-t", None, 1.0), layer("part", Some("k-t"), 1.0)]),
            place("use", "kit", "k", "home"),
        ]);
        // One side has an instance where the part was, and the other throws its component away.
        let nested = edit(&base, vec![delete("part"), place("inner", "part", "a", "k-t")]);
        let nested = set(&nested, &copy(&nested), "blue");
        let without = set(&edit(&base, vec![Operation::ComponentDelete { id: "a".into() }]), &copy(&base), "red");
        for (main, branch, nester) in [(&without, &nested, Side::Branch), (&nested, &without, Side::Main)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let shown = ink(doc, &copy(doc));
                let pick = picks.iter().find(|(id, _)| id.contains(":overrides.")).map(|(_, pick)| *pick);
                assert_eq!(shown.as_deref(), Some(if pick == Some(nester) { "blue" } else { "red" }), "{picks:?}");
            });
            assert_eq!(review.conflicts.iter().filter(|c| c.path.starts_with("overrides.")).count(), 1, "{:?}", review.conflicts.iter().map(|c| &c.id).collect::<Vec<_>>());
        }
    }

    #[test]
    fn words_set_on_a_copy_go_when_it_is_no_text_after_the_merge() {
        let define = |id: &str, name: &str, template: Vec<Node>| Operation::ComponentDefine {
            component: Component { id: id.into(), name: name.into(), template_root_ids: vec![format!("{id}-t")], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template, stylesheet: None,
        };
        let place = |id: &str, root: &str, component: &str, frame: &str| Operation::InstanceCreate {
            id: Some(id.into()), root_id: Some(root.into()), component_id: component.into(), parent_id: Some(frame.into()), order: 1.0, props: Default::default(), slots: Default::default(),
        };
        let copy = |doc: &Document, inst: &str| doc.instances[inst].bindings.iter().find(|(_, of)| *of == "part").expect("a copy").0.clone();
        let base = edit(&board(), vec![
            define("a", "Spot", vec![layer("a-t", None, 1.0), layer("a-d", Some("a-t"), 1.0)]),
            define("k", "Kit", vec![layer("k-t", None, 1.0)]), place("inner", "part", "a", "k-t"), place("use", "kit", "k", "home"),
        ]);
        // One side has words where the nested instance was, and other words in one of its copies.
        let worded = edit(&base, vec![Operation::InstanceDelete { id: "inner".into() }, insert(words("part", "k-t", 1.0))]);
        let set = Operation::InstanceSetOverride { instance_id: "use".into(), id: copy(&worded, "use"), value: crate::Override::Text { text: "mine".into() } };
        let worded = edit(&worded, vec![set]);
        // The other took that copy apart and has words there too, and has edits in a new nested instance.
        let part = copy(&base, "use");
        let layers = clipboard::Layers::standalone(&base, &["kit".into()], Some("use")).expect("layers");
        let freed = edit(&base, vec![Operation::InstanceDelete { id: "use".into() }, layers.into_operation()]);
        let copied = Operation::InstanceDelete { id: freed.instance_rooted_at(&part).expect("nested").id.clone() };
        let nested = edit(&freed, vec![copied, insert(words(&part, "kit", 1.0)), place("new", "kit2", "k", "bin")]);
        let own = copy(&nested, "new");
        let look = crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some("red".to_owned()))].into() };
        let nested = edit(&nested, vec![Operation::InstanceSetOverride { instance_id: nested.instance_rooted_at(&own).expect("nested").id.clone(), id: own.clone(), value: look }]);
        for (main, branch) in [(&nested, &worded), (&worded, &nested)] {
            let mut both = 0;
            every_mix(&base, main, branch, |merged, _| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                both += usize::from(ink(doc, &own).as_deref() == Some("red") && doc.instances.contains_key("use"));
            });
            assert!(both > 0, "some picks keep both");
        }
    }

    /// A board with a `Spot`, and two pairs of plain layers like it: `sp` in a `Kit`, which has two
    /// instances, and `cs` on the canvas.
    fn board_with_spots() -> Document {
        let define = |id: &str, name: &str, template: Vec<Node>| Operation::ComponentDefine {
            component: Component { id: id.into(), name: name.into(), template_root_ids: vec![format!("{id}-t")], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template, stylesheet: None,
        };
        let kit = |id: &str, frame: &str| Operation::InstanceCreate {
            id: Some(format!("{id}-use")), root_id: Some(id.into()), component_id: "k".into(), parent_id: Some(frame.into()), order: 7.0, props: Default::default(), slots: Default::default(),
        };
        edit(&board(), vec![
            define("s", "Spot", vec![layer("s-t", None, 1.0), layer("s-d", Some("s-t"), 1.0)]),
            define("k", "Kit", vec![layer("k-t", None, 1.0), layer("sp", Some("k-t"), 1.0), layer("sp-d", Some("sp"), 1.0)]),
            kit("one", "home"), kit("two", "spare"), insert(layer("cs", Some("home"), 8.0)), insert(layer("cs-d", Some("cs"), 1.0)),
        ])
    }
    fn link(doc: &Document, root: &str) -> Document {
        link_to(doc, root, "s")
    }
    fn link_to(doc: &Document, root: &str, component: &str) -> Document {
        edit(doc, vec![crate::relink::LayerIndex::new(doc).plan(doc, root, component).expect("a link")])
    }
    /// Sets `--<key>` on layer `id`, in the instance whose record has it.
    fn set_on(doc: &Document, id: &str, key: &str, value: &str) -> Document {
        let own = doc.instance_rooted_at(id).or(doc.instances.values().find(|inst| inst.bindings.contains_key(id))).expect("an instance").id.clone();
        let look = crate::Override::CustomProperties { properties: [(key.to_owned(), Some(value.to_owned()))].into() };
        edit(doc, vec![Operation::InstanceSetOverride { instance_id: own, id: id.into(), value: look }])
    }
    fn has(doc: &Document, id: &str, key: &str) -> Option<String> {
        doc.element(id)?.styles.get(key).cloned()
    }
    fn paint(id: &str, value: &str) -> Operation {
        Operation::NodePatch { id: id.into(), patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [("--ink".to_owned(), Some(value.to_owned()))].into() } }
    }
    /// The layer and the copies of it in the instances of `of`.
    fn everywhere(doc: &Document, id: &str) -> Vec<String> {
        let copies = doc.instances.values().filter(|inst| doc.template_owner(&inst.root_id).is_none()).flat_map(|inst| &inst.bindings);
        std::iter::once(id.to_owned()).chain(copies.filter(|(_, of)| *of == id).map(|(live, _)| live.clone())).collect()
    }

    #[test]
    fn linking_layers_loses_nothing_the_other_side_did_meanwhile() {
        let base = board_with_spots();
        for (root, part) in [("sp", "sp-d"), ("cs", "cs-d")] {
            let linked = link(&base, root);
            // What does not touch the layers comes out as if it was done after the link.
            for ops in [vec![], vec![insert(layer("n", Some("bin"), 5.0))], vec![paint("s-d", "red")], vec![insert(layer("n", Some("s-t"), 5.0))]] {
                let after = edit(&linked, ops.clone());
                let edited = edit(&base, ops);
                for (main, branch) in [(&linked, &edited), (&edited, &linked)] {
                    let review = every_mix(&base, main, branch, |merged, _| {
                        assert_instances_mirror(&merged.document);
                        let same = |id: &String| merged.document.nodes.get(id) == after.nodes.get(id);
                        assert!(after.nodes.keys().filter(|id| base.nodes.contains_key(id)).all(same), "{root}: {}", merged.document.to_json());
                        assert_eq!(merged.document.nodes.len(), after.nodes.len());
                        let links = |doc: &Document| doc.instances.values().map(|inst| (inst.root_id.clone(), inst.component_id.clone())).collect::<BTreeSet<_>>();
                        assert_eq!(links(&merged.document), links(&after));
                    });
                    assert!(review.conflicts.is_empty(), "{root}: {:?}", review.conflicts);
                }
            }
            // An edit to the layers is an override on the link.
            let edited = edit(&base, vec![paint(part, "red")]);
            for (main, branch) in [(&linked, &edited), (&edited, &linked)] {
                let review = every_mix(&base, main, branch, |merged, _| {
                    assert_instances_mirror(&merged.document);
                    let later = edit(&merged.document, vec![Operation::NodePatch { id: "s-d".into(), patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [("--ink".to_owned(), Some("blue".to_owned())), ("--fill".to_owned(), Some("blue".to_owned()))].into() } }]);
                    assert_eq!(later.instance_rooted_at(root).map(|inst| inst.component_id.as_str()), Some("s"));
                    assert_eq!((ink(&later, part).as_deref(), later.element(part).and_then(|e| e.styles.get("--fill")).map(String::as_str)), (Some("red"), Some("blue")), "{root}");
                });
                assert!(review.conflicts.is_empty(), "{root}: {:?}", review.conflicts);
            }
        }
        // And so is one that was an override already, on a copy of the layers in a kit.
        let copy = everywhere(&base, "sp-d").into_iter().find(|id| base.instances["one-use"].bindings.contains_key(id)).expect("a copy");
        let look = crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some("red".to_owned()))].into() };
        let set = edit(&base, vec![Operation::InstanceSetOverride { instance_id: "one-use".into(), id: copy.clone(), value: look }]);
        let review = every_mix(&base, &link(&base, "sp"), &set, |merged, _| {
            assert_instances_mirror(&merged.document);
            assert_eq!(everywhere(&merged.document, "sp").iter().filter(|id| merged.document.instance_rooted_at(id).is_some()).count(), 3);
            assert_eq!(ink(&merged.document, &copy).as_deref(), Some("red"));
            assert_eq!(ink(&merged.document, "sp-d").as_deref(), None);
        });
        assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
    }

    #[test]
    fn linked_layers_the_other_side_took_apart_are_one_choice() {
        let base = board_with_spots();
        for (root, part) in [("sp", "sp-d"), ("cs", "cs-d")] {
            // The link got a look of its own, and the other side set one where the link does not say.
            let linked = link(&base, root);
            let id = linked.instance_rooted_at(root).expect("linked").id.clone();
            let own = crate::Override::CustomProperties { properties: [("--fill".to_owned(), Some("blue".to_owned()))].into() };
            let linked = edit(&linked, vec![Operation::InstanceSetOverride { instance_id: id.clone(), id: root.into(), value: own }]);
            let apart = edit(&base, vec![delete(part), insert(layer("mine", Some(root), 1.0)), paint(root, "red")]);
            for (main, branch, linker) in [(&linked, &apart, Side::Main), (&apart, &linked, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let on = |id: &str, key: &str| doc.element(id).and_then(|e| e.styles.get(key)).cloned();
                    assert_eq!((on(root, "--ink").as_deref(), on(root, "--fill").as_deref()), (Some("red"), Some("blue")), "both looks are there");
                    let kept_link = picks.values().next().copied().unwrap_or(Side::Main) == linker;
                    assert_eq!((doc.instance_rooted_at(root).is_some(), doc.nodes.contains_key(part)), (kept_link, kept_link), "{root} {picks:?}");
                    let frame = base.nodes[root].parent_id();
                    assert_eq!(parent(doc, "mine").as_deref(), if kept_link { frame } else { Some(root) }, "what was put in a linked layer goes next to it");
                });
                assert_eq!(review.conflicts.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), [format!("instance:{id}:$")]);
                assert_eq!((review.conflicts[0].main.is_some(), review.conflicts[0].draft.is_some()), (linker == Side::Main, linker == Side::Branch));
            }
        }
        // A picked link does not take along a layer that its component no longer has.
        let moved = edit(&base, vec![to("cs-d", Some("bin")), paint("cs-d", "red"), delete("s-d")]);
        every_mix(&base, &link(&base, "cs"), &moved, |merged, _| {
            assert_instances_mirror(&merged.document);
            assert_eq!((ink(&merged.document, "cs-d").as_deref(), parent(&merged.document, "cs-d").as_deref()), (Some("red"), Some("bin")));
        });
    }

    #[test]
    fn an_instance_one_side_moved_and_the_other_deleted_is_a_choice() {
        let base = board_with_badges();
        let moved = edit(&base, vec![to("two", Some("bin"))]);
        let deleted = edit(&base, vec![Operation::InstanceDelete { id: "two-use".into() }]);
        for (main, branch, mover) in [(&moved, &deleted, Side::Main), (&deleted, &moved, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                assert_instances_mirror(&merged.document);
                let side = if picks["node:two:$"] == mover { &moved } else { &deleted };
                assert_eq!((&merged.document.nodes, &merged.document.instances), (&side.nodes, &side.instances));
            });
            assert_eq!(review.unresolved, ["node:two:$"]);
        }
    }

    #[test]
    fn layers_both_sides_linked_alike_are_linked_once() {
        let base = board_with_spots();
        for (root, part, copies) in [("sp", "sp-d", 3), ("cs", "cs-d", 1)] {
            // Each side has a record of its own for the same link, and set something in it.
            let (main, branch) = (set_on(&link(&base, root), root, "--fill", "m"), set_on(&link(&base, root), part, "--ink", "n"));
            assert_ne!(main.instance_rooted_at(root).expect("linked").id, branch.instance_rooted_at(root).expect("linked").id);
            for (main, branch) in [(&main, &branch), (&branch, &main)] {
                let review = every_mix(&base, main, branch, |merged, _| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    assert_eq!((has(doc, root, "--fill").as_deref(), has(doc, part, "--ink").as_deref()), (Some("m"), Some("n")), "{root}");
                    assert_eq!((doc.nodes.len(), doc.instances.len()), (base.nodes.len(), base.instances.len() + copies), "{root}");
                    let later = edit(doc, vec![Operation::NodePatch { id: "s-d".into(), patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [("--later".to_owned(), Some("x".to_owned()))].into() } }]);
                    assert!(everywhere(&base, part).iter().all(|id| has(&later, id, "--later").as_deref() == Some("x")), "every copy follows the component");
                });
                assert!(review.conflicts.is_empty(), "{root}: {:?}", review.conflicts);
            }
        }
        // Two links that have nothing to do with each other are both there.
        let review = every_mix(&base, &link(&base, "sp"), &link(&base, "cs"), |merged, _| {
            assert_instances_mirror(&merged.document);
            assert!(["sp", "cs"].iter().all(|root| merged.document.instance_rooted_at(root).is_some_and(|inst| inst.component_id == "s")));
            assert_eq!(merged.document.nodes, base.nodes);
        });
        assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
    }

    #[test]
    fn layers_each_side_linked_to_another_component_are_one_choice() {
        let base = edit(&board_with_spots(), vec![Operation::ComponentDefine {
            component: Component { id: "s2".into(), name: "Other".into(), template_root_ids: vec!["s2-t".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: vec![layer("s2-t", None, 1.0), layer("s2-d", Some("s2-t"), 1.0)], stylesheet: None,
        }]);
        for (root, part, copies) in [("sp", "sp-d", 3), ("cs", "cs-d", 1)] {
            // The one component has one more layer by now, and so has every copy of it.
            let ours = set_on(&link(&base, root), root, "--fill", "m");
            let theirs = edit(&set_on(&link_to(&base, root, "s2"), part, "--ink", "n"), vec![insert(layer("more", Some("s2-t"), 5.0))]);
            for (main, branch, grown) in [(&ours, &theirs, Side::Branch), (&theirs, &ours, Side::Main)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    assert_sound(doc);
                    let grown = picks.values().next() == Some(&grown);
                    assert_eq!(doc.instance_rooted_at(root).map(|inst| inst.component_id.as_str()), Some(if grown { "s2" } else { "s" }), "{root}: {picks:?}");
                    // Neither look goes with the link that was not picked, but what that one added does.
                    assert_eq!((has(doc, root, "--fill").as_deref(), has(doc, part, "--ink").as_deref()), (Some("m"), Some("n")), "{root}: {picks:?}");
                    assert_eq!(doc.nodes.len(), base.nodes.len() + 1 + if grown { copies } else { 0 }, "{root}: {picks:?}");
                    assert_eq!(doc.instances.len(), base.instances.len() + copies, "{root}: {picks:?}");
                });
                let id = &main.instance_rooted_at(root).expect("linked").id;
                assert_eq!(review.conflicts.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), [format!("instance:{id}:$")]);
                assert!(review.conflicts[0].main.is_some() && review.conflicts[0].draft.is_some());
            }
        }
        // What someone set on a layer the other component does not have stays, next to the instance.
        let theirs = link_to(&base, "cs", "s2");
        let theirs = edit(&theirs, vec![insert(layer("more", Some("s2-t"), 5.0))]);
        let more = theirs.instance_rooted_at("cs").and_then(|inst| inst.bindings.iter().find(|(_, of)| *of == "more")).expect("a copy").0.clone();
        every_mix(&base, &link(&base, "cs"), &set_on(&theirs, &more, "--ink", "n"), |merged, picks| {
            assert_instances_mirror(&merged.document);
            let frame = if picks.values().next() == Some(&Side::Branch) { "cs" } else { "home" };
            assert_eq!((has(&merged.document, &more, "--ink").as_deref(), parent(&merged.document, &more).as_deref()), (Some("n"), Some(frame)), "{picks:?}");
        });
    }

    #[test]
    fn a_link_of_a_frame_and_links_of_what_is_in_it_are_one_choice() {
        let spot = |id: &str, frame: &str, order: f64| [insert(layer(id, Some(frame), order)), insert(layer(&format!("{id}-d"), Some(id), 1.0))];
        let base = edit(&board_with_spots(), [vec![insert(layer("row", Some("home"), 9.0)), Operation::ComponentDefine {
            component: Component { id: "w".into(), name: "Row".into(), template_root_ids: vec!["w-t".into()], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: [("w-t", None, 1.0), ("w-a", Some("w-t"), 1.0), ("w-a-d", Some("w-a"), 1.0), ("w-b", Some("w-t"), 2.0), ("w-b-d", Some("w-b"), 1.0)].map(|(id, frame, order)| layer(id, frame, order)).into(), stylesheet: None,
        }], spot("ra", "row", 1.0).into(), spot("rb", "row", 2.0).into()].concat());
        let (whole, parts) = (link_to(&base, "row", "w"), set_on(&link(&link(&base, "ra"), "rb"), "rb-d", "--ink", "n"));
        for (main, branch, wide) in [(&whole, &parts, Side::Main), (&parts, &whole, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_sound(doc);
                let wide = picks.values().next() == Some(&wide);
                let linked = ["row", "ra", "rb"].map(|root| doc.instance_rooted_at(root).map(|inst| inst.component_id.as_str()));
                assert_eq!(linked, if wide { [Some("w"), None, None] } else { [None, Some("s"), Some("s")] }, "{picks:?}");
                assert_eq!((doc.nodes.len(), has(doc, "rb-d", "--ink").as_deref()), (base.nodes.len(), Some("n")), "{picks:?}");
            });
            assert_eq!(review.conflicts.len(), 1, "{:?}", review.conflicts);
            let [one, both] = if wide == Side::Main { [&review.conflicts[0].main, &review.conflicts[0].draft] } else { [&review.conflicts[0].draft, &review.conflicts[0].main] };
            assert!(one.as_ref().is_some_and(|link| link["rootId"] == "row") && both.as_ref().and_then(|links| links.as_array()).is_some_and(|links| links.len() == 2), "{:?}", review.conflicts);
        }
        // A link to a component the other side threw away leaves the layers to that side's.
        let without = edit(&parts, vec![Operation::ComponentDelete { id: "w".into() }]);
        for (main, branch) in [(&whole, &without), (&without, &whole)] {
            let review = every_mix(&base, main, branch, |merged, _| {
                assert_instances_mirror(&merged.document);
                assert_eq!((&merged.document.nodes, &merged.document.instances), (&without.nodes, &without.instances));
            });
            assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
        }
    }

    #[test]
    fn a_link_in_a_detached_instance_keeps_what_the_other_side_did_there() {
        let base = board_with_spots();
        let detached = |doc: &Document| {
            let layers = clipboard::Layers::standalone(doc, &["one".into()], Some("one-use")).expect("layers");
            edit(doc, vec![Operation::InstanceDelete { id: "one-use".into() }, layers.into_operation()])
        };
        let copy = |of: &str| everywhere(&base, of).into_iter().find(|id| base.instances["one-use"].bindings.contains_key(id)).expect("a copy");
        let (root, part) = (copy("sp"), copy("sp-d"));
        let (linked, plain) = (detached(&link(&base, "sp")), detached(&base));
        let id = linked.instance_rooted_at(&root).expect("linked").id.clone();
        for ops in [vec![delete(&part), insert(words(&part, &root, 1.0))], vec![delete(&part)], vec![to(&part, Some("bin"))], vec![insert(layer("mine", Some(&root), 5.0))]] {
            let edited = edit(&plain, ops);
            for (main, branch, linker) in [(&linked, &edited, Side::Main), (&edited, &linked, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept_link = picks.values().next() == Some(&linker);
                    assert_eq!(doc.instance_rooted_at(&root).is_some(), kept_link, "{picks:?}");
                    if !kept_link {
                        assert_eq!(doc.nodes.get(&part), edited.nodes.get(&part), "{picks:?}");
                    }
                    assert_eq!(doc.nodes.contains_key("mine"), edited.nodes.contains_key("mine"));
                });
                assert_eq!(review.conflicts.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), [format!("instance:{id}:$")]);
            }
        }
        // What an override can say is no reason to choose.
        let painted = edit(&plain, vec![paint(&part, "red")]);
        for (main, branch) in [(&linked, &painted), (&painted, &linked)] {
            let review = every_mix(&base, main, branch, |merged, _| {
                assert_instances_mirror(&merged.document);
                assert_eq!((merged.document.instance_rooted_at(&root).is_some(), ink(&merged.document, &part).as_deref()), (true, Some("red")));
            });
            assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
        }
        // Where the other side still has the instance, what each has set there is the only choice.
        let set = |doc: &Document, inst: &str, ink: &str| edit(doc, vec![Operation::InstanceSetOverride {
            instance_id: inst.into(), id: root.clone(), value: crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some(ink.to_owned()))].into() },
        }]);
        let (freed, held) = (set(&linked, &id, "red"), set(&base, "one-use", "blue"));
        for (main, branch, freer) in [(&freed, &held, Side::Main), (&held, &freed, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!((doc.instance_rooted_at(&root).map(|inst| inst.component_id.as_str()), doc.instances.contains_key("one-use")), (Some("s"), false));
                assert_eq!(ink(doc, &root).as_deref(), Some(if picks.values().next() == Some(&freer) { "red" } else { "blue" }));
            });
            assert_eq!(review.conflicts.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), [format!("instance:{id}:overrides.{root}.properties.--ink")]);
        }
    }

    #[test]
    fn a_link_goes_with_its_component_and_when_it_is_undone() {
        let base = board_with_spots();
        for (root, part) in [("sp", "sp-d"), ("cs", "cs-d")] {
            let done = base.apply(&Transaction::new("Link", vec![crate::relink::LayerIndex::new(&base).plan(&base, root, "s").expect("a link")])).expect("link");
            let linked = done.document;
            let without = edit(&base, vec![Operation::ComponentDelete { id: "s".into() }]);
            for (main, branch) in [(&linked, &without), (&without, &linked)] {
                let review = every_mix(&base, main, branch, |merged, _| {
                    assert_instances_mirror(&merged.document);
                    assert!(merged.document.nodes == without.nodes && merged.document.instances == without.instances, "{root}: the layers are plain ones again");
                });
                assert!(review.conflicts.is_empty(), "{root}: {:?}", review.conflicts);
            }
            // A branch made while the layers were linked, on the way back to plain ones.
            let undone = linked.apply(&done.inverse).expect("undo").document;
            assert_eq!(undone, base);
            for ops in [vec![], vec![paint("s-d", "red")], vec![insert(layer("n", Some("bin"), 5.0))]] {
                let edited = edit(&linked, ops);
                for (main, branch) in [(&undone, &edited), (&edited, &undone)] {
                    let review = every_mix(&linked, main, branch, |merged, _| {
                        assert_instances_mirror(&merged.document);
                        assert!(merged.document.instance_rooted_at(root).is_none());
                        assert_eq!(merged.document.nodes.len(), edited.nodes.len());
                        assert!(everywhere(&merged.document, part).len() == everywhere(&base, part).len());
                    });
                    assert!(review.conflicts.is_empty(), "{root}: {:?}", review.conflicts);
                }
            }
        }
    }

    fn badge(id: &str) -> Operation {
        Operation::ComponentDefine {
            component: Component { id: id.into(), name: "Badge".into(), template_root_ids: vec![format!("{id}-t")], stylesheet_id: None, description: None, props: Vec::new(), program: None },
            template: vec![layer(&format!("{id}-t"), None, 1.0), layer(&format!("{id}-d"), Some(&format!("{id}-t")), 1.0)], stylesheet: None,
        }
    }
    fn lone_badge(id: &str, root: &str) -> Operation {
        Operation::InstanceCreate {
            id: Some(id.into()), root_id: Some(root.into()), component_id: "q".into(), parent_id: Some("bin".into()), order: 1.0, props: Default::default(), slots: Default::default(),
        }
    }
    /// Two components that are the same but for their ids, and an instance of the first.
    fn board_with_a_lone_badge() -> Document {
        edit(&board(), vec![badge("q"), badge("q2"), lone_badge("lone", "lonely")])
    }
    fn relink(doc: &Document, to: &str) -> Document {
        edit(doc, vec![doc.plan_relink("lone", &[to.into()]).expect("a link")])
    }

    #[test]
    fn an_instance_linked_to_another_component_keeps_what_the_other_side_did() {
        let base = board_with_a_lone_badge();
        let part = everywhere(&base, "q-d").pop().expect("a copy");
        let set = |doc: &Document| edit(doc, vec![Operation::InstanceSetOverride {
            instance_id: "lone".into(), id: part.clone(), value: crate::Override::CustomProperties { properties: [("--ink".to_owned(), Some("red".to_owned()))].into() },
        }]);
        // To a component both have, to one only this side has, and with the old one thrown away.
        let old = relink(&base, "q2");
        let new = relink(&edit(&base, vec![badge("q9")]), "q9");
        let dropped = edit(&old, vec![Operation::ComponentDelete { id: "q".into() }]);
        for (linked, component) in [(&old, "q2"), (&new, "q9"), (&dropped, "q2")] {
            let edited = edit(&set(&base), vec![to("lonely", Some("home"))]);
            for (main, branch) in [(linked, &edited), (&edited, linked)] {
                let review = every_mix(&base, main, branch, |merged, _| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    assert_eq!((doc.instances["lone"].component_id.as_str(), parent(doc, "lonely").as_deref(), ink(doc, &part).as_deref()), (component, Some("home"), Some("red")));
                    let later = edit(doc, vec![paint(&format!("{component}-t"), "blue")]);
                    assert_eq!(ink(&later, "lonely").as_deref(), Some("blue"), "it follows the component it was linked to");
                });
                assert!(review.conflicts.is_empty(), "{component}: {:?}", review.conflicts);
            }
        }
        // It is the same instance where the other side put a new one of the old component in its place.
        let again = edit(&base, vec![Operation::InstanceDelete { id: "lone".into() }, lone_badge("new", "lonely")]);
        let edited = set(&old);
        for (main, branch) in [(&edited, &again), (&again, &edited)] {
            let review = every_mix(&base, main, branch, |merged, _| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!((doc.instance_rooted_at("lonely").map(|inst| inst.component_id.as_str()), ink(doc, &part).as_deref()), (Some("q2"), Some("red")));
            });
            assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
        }
        // The component it was linked to lost the part someone set: that stays, as a layer of its own.
        let edited = edit(&set(&base), vec![delete("q2-d")]);
        for (main, branch) in [(&old, &edited), (&edited, &old)] {
            let review = every_mix(&base, main, branch, |merged, _| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(doc.instances["lone"].component_id, "q2");
                let own: Vec<_> = doc.nodes.keys().filter(|id| ink(doc, id).as_deref() == Some("red")).collect();
                assert_eq!(own.len(), 1, "{}", doc.to_json());
                assert!(!doc.is_bound(own[0]) && parent(doc, own[0]).as_deref() == Some("bin"));
            });
            assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
        }
        // Each side linked it to another one, which is a choice.
        let base = edit(&base, vec![badge("q3")]);
        let (main, branch) = (relink(&base, "q2"), relink(&base, "q3"));
        let review = every_mix(&base, &main, &branch, |merged, picks| {
            assert_instances_mirror(&merged.document);
            let branch = picks.values().any(|pick| *pick == Side::Branch);
            assert_eq!(merged.document.instances["lone"].component_id, if branch { "q3" } else { "q2" });
            assert_eq!(merged.document.nodes.len(), base.nodes.len());
        });
        assert_eq!(review.conflicts.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["instance:lone:componentId"]);
        // What is a choice in only one of the two components is on the list whatever is picked.
        let (main, branch) = (edit(&main, vec![delete("q2-d")]), set(&relink(&edit(&base, vec![paint("q2-d", "blue")]), "q3")));
        for (main, branch, mine) in [(&main, &branch, Side::Main), (&branch, &main, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_sound(doc);
                let second = picks["instance:lone:componentId"] == mine;
                assert_eq!(doc.instances["lone"].component_id, if second { "q2" } else { "q3" });
                let red = doc.nodes.keys().any(|id| ink(doc, id).as_deref() == Some("red"));
                assert_eq!(red, !second || picks[&format!("instance:lone:overrides.{part}")] != mine, "{picks:?}: {}", doc.to_json());
            });
            let listed: BTreeSet<_> = review.conflicts.iter().map(|c| c.id.as_str()).collect();
            assert_eq!(listed, BTreeSet::from(["instance:lone:componentId", &format!("instance:lone:overrides.{part}"), "node:q2-d:$"]));
            assert_eq!(listed.len(), review.conflicts.len(), "each is there once");
        }
        // An instance that the old component got meanwhile goes with all that is in it, unless someone
        // set something there.
        let nested = edit(&base, vec![Operation::ComponentDefine {
            component: Component { id: "n".into(), name: "Note".into(), template_root_ids: vec!["n-t".into()], stylesheet_id: None, description: None, props: vec![PropDef { name: "body".into(), kind: PropKind::Slot { target: "n-s".into() } }], program: None },
            template: vec![layer("n-t", None, 1.0), layer("n-s", Some("n-t"), 1.0), layer("n-d", Some("n-s"), 1.0)], stylesheet: None,
        }, Operation::InstanceCreate {
            id: Some("inner".into()), root_id: Some("q-n".into()), component_id: "n".into(), parent_id: Some("q-t".into()), order: 4.0, props: Default::default(), slots: Default::default(),
        }]);
        let copy = everywhere(&nested, "q-n").pop().expect("a copy");
        let edited = set_on(&nested, &copy, "--ink", "green");
        let old = relink(&base, "q2");
        for (inside, stays) in [(&nested, false), (&edited, true)] {
            for (main, branch) in [(&old, inside), (inside, &old)] {
                let review = every_mix(&base, main, branch, |merged, _| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    assert_sound(doc);
                    assert_eq!(doc.instances["lone"].component_id, "q2");
                    let own = doc.nodes.keys().find(|id| ink(doc, id).as_deref() == Some("green"));
                    assert_eq!(own.map(|id| (doc.instance_rooted_at(id).map(|inst| inst.component_id.as_str()), parent(doc, id).as_deref() == Some("bin"))), stays.then_some((Some("n"), true)));
                    // The three layers of the note, its place in `q`, and the three of the one that stays.
                    assert_eq!(doc.nodes.len(), base.nodes.len() + if stays { 7 } else { 4 }, "{}", doc.to_json());
                });
                assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
            }
        }
    }

    fn listed(review: &Merged) -> Vec<&str> {
        review.conflicts.iter().map(|c| c.id.as_str()).collect()
    }

    /// The one choice is about the component, and each pick is that side's design, whole.
    fn assert_a_choice_about_the_component(base: &Document, main: &Document, branch: &Document) {
        let (kept_main, took_branch) = both_ways(base, main, branch);
        assert_eq!(listed(&kept_main), ["component:q2:$"]);
        let conflict = &kept_main.conflicts[0];
        assert_eq!([&conflict.base, &conflict.main, &conflict.draft].map(Option::is_some), [base, main, branch].map(|doc| doc.components.contains_key("q2")));
        for (doc, side) in [(&kept_main.document, main), (&took_branch.document, branch)] {
            assert_instances_mirror(doc);
            assert_eq!((&doc.nodes, &doc.instances, &doc.components), (&side.nodes, &side.instances, &side.components));
        }
    }

    #[test]
    fn an_instance_main_linked_to_a_component_the_branch_deleted_is_a_choice() {
        let base = board_with_a_lone_badge();
        assert_a_choice_about_the_component(&base, &relink(&base, "q2"), &edit(&base, vec![Operation::ComponentDelete { id: "q2".into() }]));
    }

    #[test]
    fn an_instance_the_branch_linked_to_a_component_main_deleted_is_a_choice() {
        let base = board_with_a_lone_badge();
        assert_a_choice_about_the_component(&base, &edit(&base, vec![Operation::ComponentDelete { id: "q2".into() }]), &relink(&base, "q2"));
    }

    #[test]
    fn a_pick_between_a_link_and_the_deletion_of_its_component_loses_nothing_else() {
        let throw_away = |doc: &Document, id: &str| edit(doc, vec![Operation::ComponentDelete { id: id.into() }]);
        let of = |doc: &Document, id: &str| doc.instances[id].component_id.clone();
        let base = board_with_a_lone_badge();
        let part = everywhere(&base, "q-d").pop().expect("a copy");
        // What both did meanwhile is there whatever is picked, and the instance follows the component it is of.
        let linked = set_on(&relink(&base, "q2"), &part, "--ink", "red");
        let deleted = edit(&throw_away(&base, "q2"), vec![to("lonely", Some("home")), paint("q-t", "blue")]);
        for (main, branch, mine) in [(&linked, &deleted, Side::Main), (&deleted, &linked, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let kept = picks["component:q2:$"] == mine;
                assert_eq!((of(doc, "lone").as_str(), doc.components.contains_key("q2")), if kept { ("q2", true) } else { ("q", false) });
                assert_eq!((parent(doc, "lonely").as_deref(), ink(doc, &part).as_deref()), (Some("home"), Some("red")));
                assert_eq!(ink(doc, "lonely").as_deref(), (!kept).then_some("blue"));
            });
            assert_eq!(listed(&review), ["component:q2:$"]);
        }
        // Linking set the old color on the instance to keep its look. That goes with the link,
        // even if the relinking side later edits q2's color to match q's base color.
        let color = |id: &str, value: &str| Operation::NodePatch { id: id.into(), patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [("color".to_owned(), Some(value.to_owned()))].into() } };
        let inked = edit(&base, vec![color("q-t", "navy"), color("q2-t", "teal")]);
        let linked = relink(&inked, "q2");
        assert!(!linked.instances["lone"].overrides.is_empty());
        for deleted in [throw_away(&inked, "q2"), edit(&throw_away(&inked, "q2"), vec![color("q-t", "gold")])] {
            for (main, branch, mine) in [(&linked, &deleted, Side::Main), (&deleted, &linked, Side::Branch)] {
                let review = every_mix(&inked, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    if picks["component:q2:$"] == mine {
                        assert_eq!((of(doc, "lone").as_str(), has(doc, "lonely", "color").as_deref()), ("q2", Some("navy")));
                    } else {
                        assert_eq!((&doc.nodes, &doc.instances), (&deleted.nodes, &deleted.instances));
                    }
                });
                assert_eq!(listed(&review), ["component:q2:$"]);
            }
        }
        let linked_recolored = edit(&linked, vec![color("q2-t", "navy")]);
        let deleted_gold = edit(&throw_away(&inked, "q2"), vec![color("q-t", "gold")]);
        for (main, branch, mine) in [(&linked_recolored, &deleted_gold, Side::Main), (&deleted_gold, &linked_recolored, Side::Branch)] {
            let review = every_mix(&inked, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                if picks["component:q2:$"] != mine {
                    assert_eq!((of(doc, "lone").as_str(), has(doc, "lonely", "color").as_deref()), ("q", Some("gold")), "automatic relink journal must be stripped {picks:?}");
                }
            });
            assert_eq!(listed(&review).into_iter().collect::<BTreeSet<_>>(), BTreeSet::from(["component:q2:$", "node:q2-t:$"]));
        }
        // An authored non-journal Override::Attributes value that happens to match base survives
        // unconditionally when the other side deletes the relink target and edits the old component.
        let inked = edit(&base, vec![paint("q-t", "red"), paint("q2-t", "red")]);
        let linked = edit(&relink(&inked, "q2"), vec![
            paint("q2-t", "green"),
            Operation::InstanceSetOverride {
                instance_id: "lone".into(),
                id: "lonely".into(),
                value: Override::Attributes {
                    attributes: Default::default(),
                    properties: [("--ink".to_owned(), Some("red".to_owned()))].into(),
                },
            },
        ]);
        assert!(matches!(linked.instances["lone"].overrides.get("lonely"), Some(Override::Attributes { .. })));
        let deleted = edit(&throw_away(&inked, "q2"), vec![paint("q-t", "blue")]);
        for (main, branch, mine) in [(&linked, &deleted, Side::Main), (&deleted, &linked, Side::Branch)] {
            let review = every_mix(&inked, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(has(doc, "lonely", "--ink").as_deref(), Some("red"), "authored --ink override must survive {picks:?}");
                assert_eq!(of(doc, "lone").as_str(), if picks["component:q2:$"] == mine { "q2" } else { "q" });
            });
            assert_eq!(listed(&review).into_iter().collect::<BTreeSet<_>>(), BTreeSet::from(["component:q2:$", "node:q2-t:$"]));
        }
        // When both templates started with the same `color` and the relinking side has `q2` recolored
        // plus a `color: red` override, relinking after recoloring produces the exact same snapshot as
        // relinking first and authoring `color: red`. Surface that ambiguity as an explicit conflict so
        // picking the relinking side preserves `red` while picking deletion lets `lone` inherit `blue`.
        let inked = edit(&base, vec![color("q-t", "red"), color("q2-t", "red")]);
        let linked_after = relink(&edit(&inked, vec![color("q2-t", "green")]), "q2");
        let linked_authored = edit(&relink(&inked, "q2"), vec![
            color("q2-t", "green"),
            Operation::InstanceSetOverride {
                instance_id: "lone".into(),
                id: "lonely".into(),
                value: Override::Attributes {
                    attributes: Default::default(),
                    properties: [("color".to_owned(), Some("red".to_owned()))].into(),
                },
            },
        ]);
        assert_eq!(linked_after, linked_authored, "both edit orders produce the same snapshot");
        // `q` turns blue whichever side recolored it, so it is the same choice on either.
        let deleted = throw_away(&inked, "q2");
        let blue = |doc: &Document| edit(doc, vec![color("q-t", "blue")]);
        let color_pick = "instance:lone:overrides.lonely.properties.color";
        for (linked, deleted) in [(&linked_authored, &blue(&deleted)), (&blue(&linked_authored), &deleted)] {
            for (main, branch, mine) in [(linked, deleted, Side::Main), (deleted, linked, Side::Branch)] {
                let review = every_mix(&inked, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept_link = picks["component:q2:$"] == mine;
                    let kept_red = kept_link || picks[color_pick] == mine;
                    assert_eq!(of(doc, "lone").as_str(), if kept_link { "q2" } else { "q" }, "{picks:?}");
                    assert_eq!(has(doc, "lonely", "color").as_deref(), Some(if kept_red { "red" } else { "blue" }), "{picks:?}");
                });
                assert_eq!(
                    listed(&review).into_iter().collect::<BTreeSet<_>>(),
                    BTreeSet::from(["component:q2:$", "node:q2-t:$", color_pick]),
                );
            }
        }
        // Where the deleting side set a color on `lone` too, the two overrides are the one choice.
        let gold = edit(&deleted, vec![Operation::InstanceSetOverride {
            instance_id: "lone".into(),
            id: "lonely".into(),
            value: Override::Attributes { attributes: Default::default(), properties: [("color".to_owned(), Some("gold".to_owned()))].into() },
        }]);
        let linked = blue(&linked_authored);
        for (main, branch, mine) in [(&linked, &gold, Side::Main), (&gold, &linked, Side::Branch)] {
            let review = every_mix(&inked, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!(has(doc, "lonely", "color").as_deref(), Some(if picks[color_pick] == mine { "red" } else { "gold" }), "{picks:?}");
            });
            let mut ids = listed(&review);
            ids.sort_unstable();
            assert_eq!(ids, ["component:q2:$", color_pick, "node:q2-t:$"]);
        }
        // Each side threw away the component that the other one has the instance of.
        let linked = throw_away(&relink(&base, "q2"), "q");
        let deleted = throw_away(&base, "q2");
        for (main, branch) in [(&linked, &deleted), (&deleted, &linked)] {
            assert_a_choice_about_the_component(&base, main, branch);
        }
        // All the instances linked to it are one choice, and so is a new one of it.
        let more = edit(&base, vec![lone_badge("other", "others")]);
        let linked = edit(&relink(&more, "q2"), vec![more.plan_relink("other", &["q2".into()]).expect("a link"), Operation::InstanceCreate {
            id: Some("new".into()), root_id: Some("fresh".into()), component_id: "q2".into(), parent_id: Some("home".into()), order: 5.0, props: Default::default(), slots: Default::default(),
        }]);
        let deleted = throw_away(&more, "q2");
        for (main, branch) in [(&linked, &deleted), (&deleted, &linked)] {
            assert_a_choice_about_the_component(&more, main, branch);
        }
        // What was done to the component is a choice as well. To keep a part of it is to keep the component.
        let linked = edit(&relink(&base, "q2"), vec![paint("q2-d", "green"), insert(layer("q2-e", Some("q2-t"), 2.0))]);
        let deleted = throw_away(&base, "q2");
        for (main, branch, mine) in [(&linked, &deleted, Side::Main), (&deleted, &linked, Side::Branch)] {
            let review = every_mix(&base, main, branch, |merged, picks| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                let [kept, painted] = ["component:q2:$", "node:q2-d:$"].map(|id| picks[id] == mine);
                assert_eq!((of(doc, "lone").as_str(), doc.components.contains_key("q2")), (if kept { "q2" } else { "q" }, kept || painted), "{picks:?}");
                assert_eq!(doc.nodes.contains_key("q2-d"), painted, "{picks:?}");
                assert_eq!((doc.nodes.contains_key("q2-e"), everywhere(doc, "q2-e").len()), (kept || painted, 1 + usize::from(kept)), "{picks:?}");
            });
            assert_eq!(listed(&review).into_iter().collect::<BTreeSet<_>>(), BTreeSet::from(["component:q2:$", "node:q2-d:$"]));
        }
        // The component has other layers under the same id by now, so the instance has those.
        let again = edit(&deleted, vec![Operation::ComponentDefine {
            component: Component { template_root_ids: vec!["x-t".into()], ..base.components["q2"].clone() }, template: vec![layer("x-t", None, 1.0), layer("x-d", Some("x-t"), 1.0)], stylesheet: None,
        }]);
        let linked = relink(&base, "q2");
        for (main, branch) in [(&linked, &again), (&again, &linked)] {
            let review = every_mix(&base, main, branch, |merged, _| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert_eq!((of(doc, "lone").as_str(), &doc.instances["lone"].bindings["lonely"], &doc.roots), ("q2", &"x-t".to_owned(), &base.roots));
            });
            assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
        }
        // The other side deleted the instance too, or linked it to another component: then that is the
        // choice, and it brings the component back.
        let base = edit(&base, vec![badge("q3")]);
        let linked = relink(&base, "q2");
        let gone = throw_away(&edit(&base, vec![Operation::InstanceDelete { id: "lone".into() }]), "q2");
        let crossed = throw_away(&relink(&base, "q3"), "q2");
        for (linked, other, choice, there) in [(&linked, &gone, "instance:lone:$", None), (&linked, &crossed, "instance:lone:componentId", Some("q3")), (&throw_away(&linked, "q3"), &crossed, "instance:lone:componentId", Some("q3"))] {
            for (main, branch, mine) in [(linked, other, Side::Main), (other, linked, Side::Branch)] {
                let review = every_mix(&base, main, branch, |merged, picks| {
                    let doc = &merged.document;
                    assert_instances_mirror(doc);
                    let kept = picks[choice] == mine;
                    assert_eq!(doc.instances.get("lone").map(|inst| inst.component_id.as_str()), if kept { Some("q2") } else { there }, "{picks:?}");
                    assert_eq!(doc.components.contains_key("q2"), kept, "{picks:?}");
                });
                assert_eq!(listed(&review), [choice]);
            }
        }
    }

    #[test]
    fn merge_rejects_depth_exceeded_after_template_reconciliation() {
        let mut ops = Vec::new();
        for depth in 0..126 {
            let parent = (depth > 0).then(|| format!("f{}", depth - 1));
            ops.push(insert(layer(&format!("f{depth}"), parent.as_deref(), 1.0)));
        }
        ops.push(Operation::ComponentDefine {
            component: Component {
                id: "c".into(),
                name: "Card".into(),
                template_root_ids: vec!["c-t".into()],
                stylesheet_id: None,
                description: None,
                props: Vec::new(),
                program: None,
            },
            template: vec![
                layer("c-t", None, 1.0),
                layer("c-a", Some("c-t"), 1.0),
                layer("c-b", Some("c-t"), 2.0),
            ],
            stylesheet: None,
        });
        ops.push(Operation::InstanceCreate {
            id: Some("inst".into()),
            root_id: Some("i-root".into()),
            component_id: "c".into(),
            parent_id: None,
            order: 2.0,
            props: Default::default(),
            slots: Default::default(),
        });
        let base = edit(&Document::empty("d", "Doc", 0.0), ops);
        let main = edit(&base, vec![to("i-root", Some("f125"))]);
        let branch = edit(&base, vec![to("c-b", Some("c-a"))]);
        assert!(base.validate_tree().is_ok());
        assert!(main.validate_tree().is_ok());
        assert!(branch.validate_tree().is_ok());
        for (left, right) in [(&main, &branch), (&branch, &main)] {
            let err = merge(&base, left, right, &Default::default()).expect_err("depth 129 must fail validation");
            assert!(matches!(err, crate::ParseError::TooDeep), "unexpected error: {err:?}");
        }
    }

    #[test]
    fn hypothetical_depth_overflow_does_not_reject_valid_selected_merge() {
        let mut ops = Vec::new();
        for depth in 0..126 {
            let parent = (depth > 0).then(|| format!("f{}", depth - 1));
            ops.push(insert(layer(&format!("f{depth}"), parent.as_deref(), 1.0)));
        }
        for cid in ["c1", "c2", "c3"] {
            ops.push(Operation::ComponentDefine {
                component: Component {
                    id: cid.into(),
                    name: "Card".into(),
                    template_root_ids: vec![format!("{cid}-t")],
                    stylesheet_id: None,
                    description: None,
                    props: Vec::new(),
                    program: None,
                },
                template: vec![
                    layer(&format!("{cid}-t"), None, 1.0),
                    layer(&format!("{cid}-a"), Some(&format!("{cid}-t")), 1.0),
                    layer(&format!("{cid}-b"), Some(&format!("{cid}-t")), 2.0),
                ],
                stylesheet: None,
            });
        }
        ops.push(Operation::InstanceCreate {
            id: Some("inst".into()),
            root_id: Some("i-root".into()),
            component_id: "c1".into(),
            parent_id: None,
            order: 2.0,
            props: Default::default(),
            slots: Default::default(),
        });
        let base = edit(&Document::empty("d", "Doc", 0.0), ops);
        let main = edit(&base, vec![
            to("i-root", Some("f125")),
            base.plan_relink("inst", &["c2".into()]).expect("relink c2"),
        ]);
        let branch = edit(&base, vec![
            base.plan_relink("inst", &["c3".into()]).expect("relink c3"),
            to("c3-b", Some("c3-a")),
        ]);
        assert!(base.validate_tree().is_ok());
        assert!(main.validate_tree().is_ok());
        assert!(branch.validate_tree().is_ok());

        let merged = merge(&base, &main, &branch, &Default::default())
            .expect("valid default Main pick (depth 128) must succeed");
        assert!(merged.document.validate_tree().is_ok());
        assert_eq!(merged.document.instances["inst"].component_id, "c2");
        assert!(merged.conflicts.iter().any(|c| c.id == "instance:inst:componentId"));

        let picks = BTreeMap::from([("instance:inst:componentId".to_owned(), Side::Branch)]);
        let err = merge(&base, &main, &branch, &picks)
            .expect_err("explicit Branch pick (depth 129) must still fail validation");
        assert!(matches!(err, crate::ParseError::TooDeep), "unexpected error: {err:?}");
    }

    #[test]
    fn retained_relink_layer_remaps_interactions_and_preserves_layer_state() {
        let base = edit(&board_with_a_lone_badge(), vec![insert(layer("q-e", Some("q-d"), 1.0)), insert(layer("q2-e", Some("q2-d"), 1.0))]);
        let part = everywhere(&base, "q-d").pop().expect("q-d copy");
        let child = everywhere(&base, "q-e").pop().expect("q-e copy");
        let linked = relink(&base, "q2");
        let raw = serde_json::to_string(&vec![
            crate::interactions::Interaction {
                id: "self".into(),
                trigger: crate::interactions::Trigger::Click,
                action: crate::interactions::Action::ToggleClass { target: part.clone(), class: "open".into() },
            },
            crate::interactions::Interaction {
                id: "child".into(),
                trigger: crate::interactions::Trigger::Click,
                action: crate::interactions::Action::ToggleClass { target: child.clone(), class: "active".into() },
            },
            crate::interactions::Interaction {
                id: "ext".into(),
                trigger: crate::interactions::Trigger::Click,
                action: crate::interactions::Action::Navigate { frame: "home".into(), transition: Default::default() },
            },
        ]).expect("encode interactions");
        let edited = edit(&base, vec![
            delete("q2-d"),
            Operation::InstanceSetOverride {
                instance_id: "lone".into(),
                id: part.clone(),
                value: Override::Attributes {
                    attributes: [(crate::interactions::ATTRIBUTE.to_owned(), Some(raw))].into(),
                    properties: Default::default(),
                },
            },
            Operation::LayerSetState { id: part.clone(), state: crate::LayerState { hidden: true, locked: false } },
            Operation::LayerSetState { id: child.clone(), state: crate::LayerState { hidden: false, locked: true } },
        ]);
        let retained = format!("{part}-lone");
        let retained_child = format!("{child}-lone");
        for (main, branch) in [(&linked, &edited), (&edited, &linked)] {
            let review = every_mix(&base, main, branch, |merged, _| {
                let doc = &merged.document;
                assert_instances_mirror(doc);
                assert!(doc.validate_tree().is_ok());
                assert!(!doc.is_bound(&retained) && doc.nodes.contains_key(&retained));
                assert_eq!(parent(doc, &retained_child).as_deref(), Some(retained.as_str()));
                let targets: Vec<String> = doc.interactions(&retained).into_iter().filter_map(|mut item| item.action.target_mut().cloned()).collect();
                assert_eq!(targets, vec![retained.clone(), retained_child.clone(), "home".to_owned()]);
                assert!(doc.layer_state(&retained).hidden, "retained hidden layer must stay hidden");
                assert!(doc.layer_state(&retained_child).locked, "retained locked descendant must stay locked");
                assert!(!doc.metadata.layer_states.contains_key(&part));
                assert!(!doc.metadata.layer_states.contains_key(&child));
            });
            assert!(review.conflicts.is_empty(), "{:?}", review.conflicts);
        }
    }
}

#[test]
fn a_layer_added_inside_a_deleted_frame_follows_the_frame_out_of_the_merge() {
    let base = sample();
    let deleted = |doc: &Document| {
        doc.apply(&Transaction::new("Delete", vec![Operation::NodeDelete { id: "b".into() }])).expect("delete").document
    };
    let added = |doc: &Document| {
        doc.apply(&Transaction::new("Add", vec![
            Operation::NodeInsert { node: Node::Element(ElementNode {
                id: "n".into(), parent_id: Some("b".into()), order: 2.0, namespace: Namespace::Html,
                tag: "em".into(), attributes: Default::default(), styles: Default::default(),
            }) },
            Operation::NodeInsert { node: Node::Text(TextNode { id: "g".into(), parent_id: Some("n".into()), order: 1.0, text: "new".into() }) },
        ])).expect("add").document
    };
    // Whichever side deletes `b`, a layer added inside it has nowhere to go: it follows `b`
    // out of the merge instead of stranding the whole draft on a broken parent.
    for (main, branch) in [(deleted(&base), added(&base)), (added(&base), deleted(&base))] {
        let merged = merge::merge(&base, &main, &branch, &BTreeMap::new())
            .expect("a merge never strands a layer on the parent the other side deleted");
        assert!(merged.unresolved.is_empty(), "{:?}", merged.conflicts);
        assert_eq!(merged.document.nodes.keys().cloned().collect::<Vec<_>>(), vec!["a"]);
        assert_eq!(merged.document.roots, vec!["a"]);
        assert_eq!(Document::parse(merged.document.to_json()).expect("the merged document reopens").roots, vec!["a"]);
    }
}

#[test]
fn rule_order_keeps_duplicates_skips_stale_ids_and_sorts_missing_rules() {
    let mut sheet = StyleSheet {
        id: "s".into(),
        name: "Imported".into(),
        order: 0.0,
        rules: Default::default(),
        rule_order: (0..32).map(|i| format!("r{i}")).collect(),
    };
    sheet.rule_order.push("r1".into());
    for i in [1, 0, 33, 32] {
        let id = format!("r{i}");
        sheet.rules.insert(
            id.clone(),
            StyleRule {
                id,
                selector: format!(".c{i}"),
                declarations: Props::default(),
                conditions: vec![],
                order: i as f64,
            },
        );
    }
    let ids: Vec<_> = sheet.ordered_rules().iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["r0", "r1", "r1", "r32", "r33"]);
}

#[test]
fn a_shader_picture_is_a_use_of_its_asset_however_its_json_is_written() {
    let base = Document::empty("d", "D", 0.0);
    for params in [r#"{"image":"/api/asset/asset_A"}"#, r#"{ "image" : " /api/asset/asset_A " }"#, r#"{"image":"\/api\/asset\/asset_\u0041"}"#] {
        let html = format!("<div data-shader=\"water\" data-shader-params='{params}'></div>");
        let plan = base.import_html(&html, crate::html::Target::Append { parent: None }).expect("import");
        let doc = base.apply(&Transaction::new("T", plan.operations)).expect("apply").document;
        assert_eq!(crate::assets::references(&doc).into_iter().collect::<Vec<_>>(), ["asset_A"], "{params}");
    }
}

#[test]
fn an_asset_named_with_spaces_or_in_a_variable_is_drawn() {
    let base = Document::empty("d", "D", 0.0);
    for html in ["<img src=' /api/asset/asset_A '>", "<div style='background-image:url(\" /api/asset/asset_A \")'></div>",
        "<div style=\"--photo:'/api/asset/asset_A';background-image:url(var(--photo))\"></div>", "<style>.a{--photo:' asset:asset_A '}</style><div class='a'></div>"] {
        let plan = base.import_html(html, crate::html::Target::Append { parent: None }).expect("import");
        let mut doc = base.apply(&Transaction::new("T", plan.operations)).expect("apply").document;
        assert!(crate::assets::draws(&doc, "asset_A"), "{html}");
        crate::assets::replace(&mut doc, "asset_A", "asset_B");
        assert!(crate::assets::draws(&doc, "asset_B") && !crate::assets::draws(&doc, "asset_A"), "{html}");
    }
}

/// One section as an agent sends it: ids from `getWebHTML` on the layers it means to keep.
fn section(ids: [&str; 3], title: &str, padding: u32) -> String {
    let [root, card, heading] = ids;
    format!(
        "<style>.card{{padding:{padding}px}}</style>\
         <section data-sheet-node='{root}' data-name='Plans'><div class='card' data-sheet-node='{card}'><h2 data-sheet-node='{heading}'>{title}</h2></div></section>"
    )
}

fn scoped_rules(doc: &Document, class: &str) -> Vec<String> {
    doc.stylesheets.values().flat_map(|s| s.rules.values()).filter(|r| r.selector.starts_with(class)).map(|r| r.selector.clone()).collect()
}

/// A page with an unrelated `aside`, and the section with its root, card and heading ids.
fn plans() -> (Document, [NodeId; 3]) {
    use crate::html::{CssScope, Target};
    let doc = Document::empty("d", "Plans", 0.);
    let aside = doc.import_html("<aside><b>Outside</b></aside>", Target::Append { parent: None }).expect("aside");
    let doc = doc.apply(&Transaction::new("Aside", aside.operations)).expect("apply").document;
    let plan = doc.import_html_with_scope(&section(["", "", ""], "Pro", 1), Target::Append { parent: None }, CssScope::Local).expect("section");
    let doc = doc.apply(&Transaction::new("Section", plan.operations)).expect("apply").document;
    let index = doc.index();
    let root = plan.roots[0].clone();
    let card = index.children(&root)[0].clone();
    let heading = index.children(&card)[0].clone();
    (doc, [root, card, heading])
}

fn replaced(doc: &Document, id: &str, html: &str) -> (TransactionResult, crate::html::Import) {
    use crate::html::{CssScope, Target};
    let plan = doc.import_html_with_scope(html, Target::Replace { id }, CssScope::Local).expect("replacement");
    let done = doc.apply(&Transaction::new("Replace", plan.operations.clone())).expect("apply");
    let reopened = Document::parse(done.document.to_json()).expect("the document reopens");
    assert_eq!(reopened, done.document);
    assert!(!done.document.nodes.values().filter_map(Node::as_element).any(|e| e.attributes.contains_key("data-sheet-node")), "node ids stay out of the attributes");
    let undone = done.document.apply(&done.inverse).expect("undo");
    assert_eq!(undone.document, *doc, "undo restores the exact layers, states and rules");
    assert_eq!(undone.document.apply(&undone.inverse).expect("redo").document, done.document);
    (done, plan)
}

#[test]
fn repeated_section_rewrites_keep_layer_ids_and_one_copy_of_the_scoped_rules() {
    let (original, ids) = plans();
    let [root, card, heading] = &ids;
    let text = original.index().children(heading)[0].clone();
    let refs = [root.as_str(), card.as_str(), heading.as_str()];
    let mut doc = original.clone();
    for edit in 2..=6 {
        let (done, plan) = replaced(&doc, root, &section(refs, &format!("Pro {edit}"), edit));
        assert_eq!(plan.roots, vec![root.clone()]);
        // The section's marker, the heading's words and the one rule swapped for its successor.
        let diff = doc.diff(&done.document);
        assert_eq!((diff.added, diff.removed, diff.changed), (1, 1, 2), "edit {edit}");
        doc = done.document;
        assert_eq!(scoped_rules(&doc, ".card").len(), 1, "edit {edit}: {:?}", scoped_rules(&doc, ".card"));
    }
    let before: std::collections::BTreeSet<_> = original.nodes.keys().collect();
    assert_eq!(doc.nodes.keys().collect::<std::collections::BTreeSet<_>>(), before);
    assert!(matches!(&doc.nodes[&text], Node::Text(t) if t.text == "Pro 6" && t.parent_id.as_ref() == Some(heading)));
    let marker = doc.element(root).expect("section").attributes.keys().find(|k| k.starts_with("data-scope_")).expect("marker");
    assert!(scoped_rules(&doc, ".card")[0].contains(marker.as_str()));

    // A draft that rewrote the section merges with an edit Main made to a layer inside it.
    let patch = Operation::NodePatch { id: card.clone(), patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [("color".to_owned(), Some("red".to_owned()))].into() } };
    let main = original.apply(&Transaction::new("Main", vec![patch])).expect("main").document;
    let merged = merge::merge(&original, &main, &doc, &BTreeMap::new()).expect("merge");
    assert!(merged.conflicts.is_empty(), "{:?}", merged.conflicts);
    assert_eq!(merged.document.element(card).expect("card").styles["color"], "red");
    assert!(merged.document.to_html().contains("Pro 6"));
}

#[test]
fn a_single_layer_replacement_is_the_same_layer_unless_its_id_moves() {
    let (doc, ids) = plans();
    let [root, card, heading] = &ids;
    // No ids given: the layer that takes the section's place keeps its id, the rest are new.
    let (bare, plan) = replaced(&doc, root, "\n  <article><p>New</p></article>\n");
    assert_eq!(plan.roots, vec![root.clone()]);
    assert_eq!(bare.document.element(root).expect("article").tag, "article");
    assert!(!bare.document.nodes.contains_key(card));
    // Wrapped: the section keeps its id inside a new wrapper.
    let (wrapped, plan) = replaced(&doc, root, &format!("<main><section data-sheet-node='{root}'></section></main>"));
    assert_ne!(plan.roots, vec![root.clone()]);
    assert_eq!(wrapped.document.element(root).expect("section").parent_id.as_ref(), Some(&plan.roots[0]));
    // Unwrapped: the card takes the section's place under its own id.
    let (unwrapped, plan) = replaced(&doc, root, &format!("<div data-sheet-node='{card}'></div>"));
    assert_eq!(plan.roots, vec![card.clone()]);
    assert!(!unwrapped.document.nodes.contains_key(root));
    // Two layers for one: neither is the section.
    let (_, plan) = replaced(&doc, root, "<i></i><b></b>");
    assert!(!plan.roots.contains(root));
    // Texts of a kept layer are matched by what they say, then by where they stand.
    let text = doc.index().children(heading)[0].clone();
    let (words, _) = replaced(&doc, heading, "<h2>New <b>and</b>Pro</h2>");
    assert!(matches!(&words.document.nodes[&text], Node::Text(t) if t.text == "Pro"));
    let (words, plan) = replaced(&doc, &text, "Max");
    assert_eq!((plan.roots, words.document.layer_name(&text).as_str()), (vec![text], "Max"));
}

#[test]
fn a_replacement_cannot_take_an_id_from_elsewhere_or_use_one_twice() {
    let (doc, ids) = plans();
    let [root, card, heading] = &ids;
    let aside = doc.roots.iter().find(|id| *id != root).expect("aside").clone();
    let outside = doc.index().children(&aside)[0].clone();
    let html = format!(
        "<section data-sheet-node='{aside}'><b data-sheet-node='{outside}'>Hijack</b>\
         <div data-sheet-node='{card}'>First</div><div data-sheet-node='{card}'>Second</div>\
         <h2 data-sheet-node='{heading}'>Kept</h2><i data-sheet-node='made-up'>Unknown</i></section>"
    );
    let (done, plan) = replaced(&doc, root, &html);
    let after = &done.document;
    for id in [&aside, &outside] {
        assert_eq!(after.nodes[id], doc.nodes[id], "a layer outside the section is untouched");
    }
    assert_eq!(plan.roots, vec![root.clone()]);
    let index = after.index();
    let children = index.children(root);
    assert_eq!(children.len(), 5);
    assert_eq!(children.iter().collect::<std::collections::HashSet<_>>().len(), 5);
    assert_eq!((&children[1], &children[3]), (card, heading));
    assert!(after.node_html(&children[1]).contains("First") && after.node_html(&children[2]).contains("Second"));
    for id in [&children[0], &children[2], &children[4]] {
        assert!(!doc.nodes.contains_key(id) && id.as_str() != "made-up", "{id} is fresh");
    }
    // Appended markup names no layer it replaces, so every id is new.
    let copy = doc.import_html(&doc.node_html(root), crate::html::Target::Append { parent: None }).expect("copy");
    let copied = doc.apply(&Transaction::new("Copy", copy.operations)).expect("apply").document;
    assert_eq!(copied.nodes.len(), doc.nodes.len() + 4);
}

#[test]
fn replacing_a_nested_list_preserves_inherited_visibility() {
    use crate::html::Target;
    let blank = Document::empty("d", "List", 0.);
    let outer = blank.import_html("<ul><li></li></ul>", Target::Append { parent: None }).expect("outer list");
    let doc = blank.apply(&Transaction::new("Import", outer.operations)).expect("apply").document;
    let root = &outer.roots[0];
    let parent = doc.index().children(root)[0].clone();
    // Append separately so only the replacement parses nested lists.
    let mut inner = doc.import_html("<ul><li>Private</li></ul>", Target::Append { parent: Some(&parent) }).expect("inner list");
    inner.operations.push(Operation::LayerSetState { id: parent.clone(), state: LayerState { hidden: true, locked: false } });
    let doc = doc.apply(&Transaction::new("Nest and hide", inner.operations)).expect("apply").document;
    let index = doc.index();
    let item = &index.children(&inner.roots[0])[0];
    let markup = doc.node_html(root);
    assert!(markup.contains("Private"));
    let (done, _) = replaced(&doc, root, &markup);
    assert_eq!(done.document.nodes[item].parent_id(), Some(inner.roots[0].as_str()));
    assert_eq!(done.document.hidden_by(item), Some(parent.as_str()));
    assert!(!done.document.portable_html().contains("Private"));
}

#[test]
fn layers_that_keep_their_id_keep_their_lock_and_visibility() {
    let (doc, ids) = plans();
    let [root, card, heading] = &ids;
    let set = |id: &NodeId, locked, hidden| Operation::LayerSetState { id: id.clone(), state: LayerState { locked, hidden } };
    let hidden = doc.apply(&Transaction::new("Hide", vec![set(card, false, true)])).expect("hide").document;
    let (done, _) = replaced(&hidden, root, &section([root, card, heading], "Pro", 2));
    assert_eq!(done.document.layer_state(card), LayerState { locked: false, hidden: true });
    // A locked layer sent back as it was stays locked; a changed one is refused.
    let locked = doc.apply(&Transaction::new("Lock", vec![set(heading, true, false)])).expect("lock").document;
    let (done, _) = replaced(&locked, root, &section([root, card, heading], "Pro", 2));
    assert!(done.document.layer_state(heading).locked);
    assert_eq!(scoped_rules(&done.document, ".card").len(), 1);
    let plan = locked.import_html(&section([root, card, heading], "Max", 2), crate::html::Target::Replace { id: root }).expect("plan");
    assert!(matches!(locked.apply(&Transaction::new("Replace", plan.operations)), Err(ApplyError::Locked { id }) if id == *heading));
}

#[test]
fn replacing_a_section_keeps_scoped_rules_that_can_still_match() {
    let (doc, ids) = plans();
    let [root, card, _] = &ids;
    let marker = doc.element(root).expect("section").attributes.keys().find(|k| k.starts_with("data-scope_")).expect("marker").clone();
    let sheet = doc.stylesheets.values().next().expect("stylesheet").id.clone();
    let rule = |id: &str, selector: String| Operation::RuleInsert {
        stylesheet_id: sheet.clone(),
        rule: StyleRule { id: id.into(), selector, declarations: [("color".into(), "red".to_owned())].into(), conditions: Vec::new(), order: 10. },
    };
    // The aside carries a marker of its own, which stays in use throughout.
    let aside = doc.roots.iter().find(|id| *id != root).expect("aside").clone();
    let mark = NodePatch::Element { tag: None, attributes: [("data-scope_aside".to_owned(), Some(String::new()))].into(), styles: Default::default() };
    let doc = doc.apply(&Transaction::new("Rules", vec![
        Operation::NodePatch { id: aside, patch: mark },
        rule("both", format!("[data-scope_aside] ~ [{marker}] .note")),
        rule("dead", format!("[{marker}] > .note, .tip:is([{marker}] *)")),
        rule("shared", format!("[{marker}] .note, .legal")),
        rule("negated", format!(".note:not([{marker}] *)")),
        rule("escaped", format!(".a\\:where([{marker}])")),
        rule("global", ".card".into()),
    ])).expect("rules").document;
    let left = |doc: &Document| {
        let mut ids: Vec<_> = doc.stylesheets[&sheet].rules.values().filter(|r| r.order == 10. || r.selector.contains(marker.as_str())).map(|r| r.id.clone()).collect();
        ids.retain(|id| !id.starts_with("rule_"));
        ids.sort();
        ids
    };
    let html = "<style>.card{padding:9px}</style><section><div class='card'></div></section>";

    // The only layer with the marker goes: rules that need it go, the others stay.
    let (done, _) = replaced(&doc, root, html);
    assert_eq!(left(&done.document), ["both", "escaped", "global", "negated", "shared"]);
    assert_eq!(scoped_rules(&done.document, ".card:where").len(), 1);

    // A duplicate still carries the marker, so every rule it needs stays.
    let copy = crate::clipboard::Layers::capture(&doc, std::slice::from_ref(root)).fresh_copy().expect("copy");
    let twin = copy.nodes[0].id().to_owned();
    let shared = doc.apply(&Transaction::new("Duplicate", vec![copy.into_operation()])).expect("duplicate").document;
    let (done, _) = replaced(&shared, root, html);
    assert_eq!(left(&done.document), ["both", "dead", "escaped", "global", "negated", "shared"]);
    assert_eq!(scoped_rules(&done.document, ".card:where").len(), 2);
    // Its last carrier takes them along.
    let (done, _) = replaced(&done.document, &twin, "<p>Gone</p>");
    assert_eq!(left(&done.document), ["both", "escaped", "global", "negated", "shared"]);
    assert_eq!(scoped_rules(&done.document, ".card:where").len(), 1);

    // Markup that carries the marker on keeps them, and so does replacing a layer below it.
    let (done, _) = replaced(&doc, root, &format!("<section {marker}=''></section>"));
    assert_eq!(left(&done.document).len(), 6);
    let (done, _) = replaced(&doc, card, "<div class='card'></div>");
    assert_eq!(left(&done.document).len(), 6);
}

#[test]
fn component_layers_never_lend_their_ids_to_a_replacement() {
    use crate::html::Target;
    let input = crate::jsx::Import {
        symbol: "Panel".into(), path: Some("Panel.tsx".into()),
        code: "function Panel({children}) {return <article><b>Label</b><div>{children}</div></article>}".into(), ..Default::default()
    };
    let blank = Document::empty("d", "Panels", 0.);
    let component = blank.import_component(&input).expect("component");
    let doc = blank.apply(&Transaction::new("Component", component.operations)).expect("apply").document;
    let plan = doc.import_html("<main><p>Intro</p><Panel><i>Slot</i></Panel></main>", Target::Append { parent: None }).expect("page");
    let doc = doc.apply(&Transaction::new("Page", plan.operations)).expect("apply").document;
    let main = &plan.roots[0];
    let instance = doc.instances.values().next().expect("instance");
    let slot = doc.nodes.values().filter_map(Node::as_element).find(|e| e.tag == "i" && !doc.is_bound(&e.id)).expect("slot layer").id.clone();

    // `getWebHTML` writes an instance as plain elements. Sent back, those are new layers: an
    // id the component's record answers for would no longer mean the same thing. The slot's
    // own layers belong to the page, so they keep theirs.
    let (done, _) = replaced(&doc, main, &doc.node_html(main));
    assert!(done.document.instances.is_empty());
    assert!(instance.bindings.keys().all(|id| !done.document.nodes.contains_key(id)));
    assert!(done.document.nodes.contains_key(main) && done.document.nodes.contains_key(&slot));
    let (swapped, plan) = replaced(&doc, &instance.root_id, "<article>Plain</article>");
    assert!(!plan.roots.contains(&instance.root_id) && swapped.document.instances.is_empty());

    // Template layers are cloned into every instance, so replacing one still makes new layers.
    let owner = &doc.components[&instance.component_id];
    let label = doc.index().children(&owner.template_root_ids[0])[0].clone();
    let plan = doc.import_html(&format!("<b data-sheet-node='{label}'>New</b>"), Target::Replace { id: &label }).expect("template");
    assert_ne!(plan.roots, vec![label]);
}

#[test]
fn a_merge_keeps_scoped_rules_a_duplicated_section_still_needs() {
    let (base, ids) = plans();
    let [root, card, heading] = &ids;
    let copy = crate::clipboard::Layers::capture(&base, std::slice::from_ref(root)).fresh_copy().expect("copy");
    let twin = copy.nodes[0].id().to_owned();
    let duplicated = base.apply(&Transaction::new("Duplicate", vec![copy.into_operation()])).expect("duplicate").document;
    let rewritten = replaced(&base, root, &section([root, card, heading], "Max", 9)).0.document;
    assert_eq!(scoped_rules(&rewritten, ".card").len(), 1);
    for (main, branch) in [(&duplicated, &rewritten), (&rewritten, &duplicated)] {
        let merged = merge::merge(&base, main, branch, &BTreeMap::new()).expect("merge");
        assert!(merged.conflicts.is_empty(), "{:?}", merged.conflicts);
        let marker = merged.document.element(&twin).expect("twin").attributes.keys().find(|k| k.starts_with("data-scope_")).expect("marker").clone();
        let rules = scoped_rules(&merged.document, ".card");
        assert!(rules.len() == 2 && rules.iter().any(|r| r.contains(marker.as_str())), "{rules:?}");
        assert_eq!(Document::parse(merged.document.to_json()).expect("reopens"), merged.document);
    }
    // A rule someone deleted while its layers were still there stays deleted.
    let (sheet, rule) = base.stylesheets.values().find_map(|s| Some((s.id.clone(), s.rules.keys().next()?.clone()))).expect("rule");
    let deleted = base.apply(&Transaction::new("Delete rule", vec![Operation::RuleDelete { stylesheet_id: sheet.clone(), id: rule }])).expect("delete").document;
    let merged = merge::merge(&base, &duplicated, &deleted, &BTreeMap::new()).expect("merge");
    assert!(scoped_rules(&merged.document, ".card").is_empty());

    // A mixed global+scoped rule explicitly deleted when its carrier was replaced stays deleted
    // even if the other side duplicated the carrier, because `dead_rules` never removes it.
    let marker = base.element(root).expect("section").attributes.keys().find(|k| k.starts_with("data-scope_")).expect("marker").clone();
    let mixed_base = base.apply(&Transaction::new("Add mixed rule", vec![Operation::RuleInsert {
        stylesheet_id: sheet.clone(),
        rule: StyleRule {
            id: "mixed_notice".into(),
            selector: format!(".notice, [{marker}] .card"),
            declarations: [("color".into(), "navy".to_owned())].into(),
            conditions: Vec::new(),
            order: 20.0,
        },
    }])).expect("mixed").document;
    let mixed_copy = crate::clipboard::Layers::capture(&mixed_base, std::slice::from_ref(root)).fresh_copy().expect("mixed copy");
    let mixed_dup = mixed_base.apply(&Transaction::new("Duplicate", vec![mixed_copy.into_operation()])).expect("mixed dup").document;
    let mixed_main = replaced(&mixed_base, root, "<p>Plain</p>").0.document
        .apply(&Transaction::new("Delete mixed rule", vec![Operation::RuleDelete { stylesheet_id: sheet, id: "mixed_notice".into() }]))
        .expect("delete mixed").document;
    let mixed_merged = merge::merge(&mixed_base, &mixed_main, &mixed_dup, &BTreeMap::new()).expect("mixed merge");
    assert!(mixed_merged.conflicts.is_empty(), "{:?}", mixed_merged.conflicts);
    assert!(scoped_rules(&mixed_merged.document, ".notice").is_empty(), "explicitly deleted mixed global+scoped rule must stay deleted");

    // When two roots share a scope marker and Main replaces one while the draft replaces the
    // other, each side kept the rule for the remaining root, yet the merge has neither carrier.
    let shared_plan = Document::empty("d", "Shared", 0.)
        .import_html_with_scope("<style>.chip{padding:4px}</style><div class='chip'>A</div><div class='chip'>B</div>", crate::html::Target::Append { parent: None }, crate::html::CssScope::Local)
        .expect("two roots");
    let shared_base = Document::empty("d", "Shared", 0.).apply(&Transaction::new("Init", shared_plan.operations)).expect("apply").document;
    let (first, second) = (&shared_plan.roots[0], &shared_plan.roots[1]);
    let main_side = replaced(&shared_base, first, "<p>Main replacement</p>").0.document;
    let branch_side = replaced(&shared_base, second, "<p>Branch replacement</p>").0.document;
    assert_eq!(scoped_rules(&main_side, ".chip").len(), 1);
    assert_eq!(scoped_rules(&branch_side, ".chip").len(), 1);
    let merged = merge::merge(&shared_base, &main_side, &branch_side, &BTreeMap::new()).expect("merge");
    assert!(merged.conflicts.is_empty(), "{:?}", merged.conflicts);
    assert!(scoped_rules(&merged.document, ".chip").is_empty(), "orphaned base scoped rule should be pruned after both carriers leave");
}

#[test]
fn replacing_a_parent_preserves_non_sequential_orders_of_unchanged_locked_children() {
    use crate::html::Target;
    let blank = Document::empty("d", "LockedOrder", 0.);
    let parent_plan = blank.import_html("<section><p>Intro</p></section>", Target::Append { parent: None }).expect("parent");
    let doc = blank.apply(&Transaction::new("Parent", parent_plan.operations)).expect("apply").document;
    let section = &parent_plan.roots[0];
    // Appending via writeHtml(parentId) assigns order = 1024.0 (next_order).
    let append_plan = doc.import_html("<h2>Locked heading</h2>", Target::Append { parent: Some(section) }).expect("append");
    let doc = doc.apply(&Transaction::new("Append", append_plan.operations)).expect("apply").document;
    let heading = &append_plan.roots[0];
    let heading_order = doc.nodes[heading].order();
    assert!(heading_order > 100.0, "appended child has sparse order {heading_order}");
    let doc = doc.apply(&Transaction::new("Lock", vec![Operation::LayerSetState {
        id: heading.clone(),
        state: crate::LayerState { locked: true, hidden: false },
    }])).expect("lock").document;

    let edited_html = doc.node_html(section).replace("Intro", "Updated intro");
    let plan = doc.import_html(&edited_html, Target::Replace { id: section }).expect("plan");
    let applied = doc.apply(&Transaction::new("Replace", plan.operations)).expect("locked child order must stay intact");
    assert_eq!(applied.document.nodes[heading].order(), heading_order);
    assert!(applied.document.layer_state(heading).locked);
    assert!(applied.document.to_html().contains("Updated intro"));

    // Equal-order locked siblings (e.g. merged concurrent appends at order 1024) stay intact too.
    let a = Node::Element(crate::ElementNode {
        id: "element_a".into(), parent_id: Some(section.clone()), order: 1024.0,
        namespace: crate::Namespace::Html, tag: "h3".into(), attributes: Default::default(), styles: Default::default(),
    });
    let b = Node::Element(crate::ElementNode {
        id: "element_b".into(), parent_id: Some(section.clone()), order: 1024.0,
        namespace: crate::Namespace::Html, tag: "h4".into(), attributes: Default::default(), styles: Default::default(),
    });
    let tied = doc.apply(&Transaction::new("Tied", vec![
        Operation::NodeInsert { node: a },
        Operation::NodeInsert { node: b },
        Operation::LayerSetState { id: "element_a".into(), state: crate::LayerState { locked: true, hidden: false } },
        Operation::LayerSetState { id: "element_b".into(), state: crate::LayerState { locked: true, hidden: false } },
    ])).expect("tied").document;
    let plan = tied.import_html(&tied.node_html(section).replace("Intro", "Tied intro"), Target::Replace { id: section }).expect("plan tied");
    let applied = tied.apply(&Transaction::new("Replace tied", plan.operations)).expect("equal-order locked siblings must stay intact");
    assert_eq!(applied.document.nodes["element_a"].order(), 1024.0);
    assert_eq!(applied.document.nodes["element_b"].order(), 1024.0);
}

#[test]
fn multi_root_replacement_stays_within_interpolated_sibling_gap() {
    use crate::html::Target;
    let blank = Document::empty("d", "Gap", 0.);
    let init = blank.import_html("<section><div>A</div><div>B</div></section>", Target::Append { parent: None }).expect("init");
    let doc = blank.apply(&Transaction::new("Init", init.operations)).expect("apply").document;
    let section = &init.roots[0];
    let children = doc.index().children(section).to_vec();
    let (a_id, b_id) = (&children[0], &children[1]);
    let expanded_html = format!("<section data-sheet-node='{section}'><div data-sheet-node='{a_id}'>A</div><div>X</div><div>Y</div><div>Z</div><div data-sheet-node='{b_id}'>B</div></section>");
    let plan = doc.import_html(&expanded_html, Target::Replace { id: section }).expect("expand");
    let doc = doc.apply(&Transaction::new("Expand", plan.operations)).expect("apply expand").document;
    let swap = doc.import_html("<div>P</div><div>Q</div>", Target::Replace { id: a_id }).expect("swap");
    let doc = doc.apply(&Transaction::new("Swap", swap.operations)).expect("apply swap").document;
    let labels: Vec<String> = doc.index().children(section).iter().map(|id| doc.node_html(id)).collect();
    let texts: Vec<&str> = labels.iter().map(|h| {
        if h.contains(">P<") { "P" }
        else if h.contains(">Q<") { "Q" }
        else if h.contains(">X<") { "X" }
        else if h.contains(">Y<") { "Y" }
        else if h.contains(">Z<") { "Z" }
        else if h.contains(">B<") { "B" }
        else { "?" }
    }).collect();
    assert_eq!(texts, vec!["P", "Q", "X", "Y", "Z", "B"]);
}

#[test]
fn exhausted_sibling_float_gap_preserves_markup_order_and_locked_anchor() {
    use crate::html::Target;
    let blank = Document::empty("d", "ExhaustedGap", 0.);
    let init = blank.import_html("<section></section>", Target::Append { parent: None }).expect("init");
    let base_section = blank.apply(&Transaction::new("Init", init.operations)).expect("apply").document;
    let section = &init.roots[0];
    // Adjacent f64 orders with an ID that sorts after any fresh `element_*` UUID so a rounded
    // interpolation onto `1.0` would sort the new child before `zzz_a`.
    let a = Node::Element(crate::ElementNode {
        id: "zzz_a".into(), parent_id: Some(section.clone()), order: 1.0,
        namespace: crate::Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default(),
    });
    let b = Node::Element(crate::ElementNode {
        id: "zzz_b".into(), parent_id: Some(section.clone()), order: 1.0 + f64::EPSILON,
        namespace: crate::Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default(),
    });
    let doc = base_section.apply(&Transaction::new("Seed", vec![
        Operation::NodeInsert { node: a },
        Operation::NodeInsert { node: b },
        Operation::LayerSetState { id: "zzz_b".into(), state: crate::LayerState { locked: true, hidden: false } },
    ])).expect("seed").document;

    let html = format!("<section data-sheet-node='{section}'><div data-sheet-node='zzz_a'></div><div>Mid</div><div data-sheet-node='zzz_b'></div></section>");
    let plan = doc.import_html(&html, Target::Replace { id: section }).expect("plan");
    let applied = doc.apply(&Transaction::new("Insert mid", plan.operations)).expect("apply");
    let children = applied.document.index().children(section).to_vec();
    assert_eq!(children.len(), 3);
    assert_eq!(children[0], "zzz_a", "zzz_a must stay before Mid, got {children:?}");
    assert_eq!(children[2], "zzz_b", "zzz_b must stay after Mid, got {children:?}");
    assert_eq!(applied.document.nodes["zzz_b"].order(), 1.0 + f64::EPSILON);
    assert!(applied.document.nodes["zzz_a"].order() < applied.document.nodes[&children[1]].order());
    assert!(applied.document.nodes[&children[1]].order() < applied.document.nodes["zzz_b"].order());

    // Two unlocked siblings before a locked third at consecutive floats (1, 1+ε, 1+2ε) must not
    // outvote the locked anchor when inserting between the second and third siblings.
    let c = Node::Element(crate::ElementNode {
        id: "zzz_c".into(), parent_id: Some(section.clone()), order: 1.0 + 2.0 * f64::EPSILON,
        namespace: crate::Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default(),
    });
    let doc3 = base_section.apply(&Transaction::new("Seed3", vec![
        Operation::NodeInsert { node: Node::Element(crate::ElementNode {
            id: "zzz_a".into(), parent_id: Some(section.clone()), order: 1.0,
            namespace: crate::Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default(),
        }) },
        Operation::NodeInsert { node: Node::Element(crate::ElementNode {
            id: "zzz_b".into(), parent_id: Some(section.clone()), order: 1.0 + f64::EPSILON,
            namespace: crate::Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default(),
        }) },
        Operation::NodeInsert { node: c },
        Operation::LayerSetState { id: "zzz_c".into(), state: crate::LayerState { locked: true, hidden: false } },
    ])).expect("seed3").document;
    let html3 = format!("<section data-sheet-node='{section}'><div data-sheet-node='zzz_a'></div><div data-sheet-node='zzz_b'></div><div>Mid</div><div data-sheet-node='zzz_c'></div></section>");
    let plan3 = doc3.import_html(&html3, Target::Replace { id: section }).expect("plan3");
    let applied3 = doc3.apply(&Transaction::new("Insert mid 3", plan3.operations)).expect("locked third anchor must win over two unlocked siblings");
    let children3 = applied3.document.index().children(section).to_vec();
    assert_eq!(children3.len(), 4);
    assert_eq!((children3[0].as_str(), children3[1].as_str(), children3[3].as_str()), ("zzz_a", "zzz_b", "zzz_c"));
    assert_eq!(applied3.document.nodes["zzz_c"].order(), 1.0 + 2.0 * f64::EPSILON);
    assert!(applied3.document.nodes["zzz_a"].order() < applied3.document.nodes["zzz_b"].order());
    assert!(applied3.document.nodes["zzz_b"].order() < applied3.document.nodes[&children3[2]].order());
    assert!(applied3.document.nodes[&children3[2]].order() < applied3.document.nodes["zzz_c"].order());
}

#[test]
fn replacing_with_component_carrying_scope_marker_keeps_scoped_rule() {
    let (doc, ids) = plans();
    let [root, _, _] = &ids;
    let marker = doc.element(root).expect("section").attributes.keys().find(|k| k.starts_with("data-scope_")).expect("marker").to_string();
    let tpl_root = Node::Element(crate::ElementNode {
        id: "tpl_card".into(), parent_id: None, order: 100.0,
        namespace: crate::Namespace::Html, tag: "article".into(),
        attributes: Default::default(), styles: Default::default(),
    });
    let doc = doc.apply(&Transaction::new("Define component", vec![
        Operation::ComponentDefine {
            component: crate::Component {
                id: "cmp_scoped".into(),
                name: "ScopedCard".into(),
                template_root_ids: vec!["tpl_card".into()],
                stylesheet_id: None,
                description: None,
                props: vec![crate::PropDef {
                    name: "keepScope".into(),
                    kind: crate::PropKind::Attribute { target: "tpl_card".into(), attribute: marker },
                }],
                program: None,
            },
            template: vec![tpl_root],
            stylesheet: None,
        },
    ])).expect("define").document;

    let (done, _) = replaced(&doc, root, "<ScopedCard keepScope='' />");
    assert_eq!(scoped_rules(&done.document, ".card").len(), 1, "scoped rule must stay when the replacement component renders its marker");
}

#[test]
fn merge_keeps_scoped_rule_when_branch_adds_marker_via_instance_override() {
    let (doc, ids) = plans();
    let [root, _, _] = &ids;
    let marker = doc.element(root).expect("section").attributes.keys().find(|k| k.starts_with("data-scope_")).expect("marker").to_string();
    let tpl_root = Node::Element(crate::ElementNode {
        id: "tpl_badge".into(), parent_id: None, order: 100.0,
        namespace: crate::Namespace::Html, tag: "div".into(),
        attributes: Default::default(), styles: Default::default(),
    });
    let base = doc.apply(&Transaction::new("Define and instantiate", vec![
        Operation::ComponentDefine {
            component: crate::Component {
                id: "cmp_badge".into(),
                name: "Badge".into(),
                template_root_ids: vec!["tpl_badge".into()],
                stylesheet_id: None,
                description: None,
                props: Vec::new(),
                program: None,
            },
            template: vec![tpl_root],
            stylesheet: None,
        },
        Operation::InstanceCreate {
            id: Some("inst_badge".into()),
            root_id: Some("inst_badge_root".into()),
            component_id: "cmp_badge".into(),
            parent_id: None,
            order: 200.0,
            props: Default::default(),
            slots: Default::default(),
        },
    ])).expect("base").document;

    let main = replaced(&base, root, "<p>Replaced on Main</p>").0.document;
    assert!(scoped_rules(&main, ".card").is_empty());

    let branch = base.apply(&Transaction::new("Override marker", vec![
        Operation::InstanceSetOverride {
            instance_id: "inst_badge".into(),
            id: "inst_badge_root".into(),
            value: crate::Override::Attributes {
                attributes: [(marker.clone(), Some(String::new()))].into(),
                properties: Default::default(),
            },
        },
    ])).expect("branch").document;
    assert!(branch.element("inst_badge_root").expect("inst").attributes.contains_key(marker.as_str()));

    let merged = merge::merge(&base, &main, &branch, &BTreeMap::new()).expect("merge");
    assert!(merged.conflicts.is_empty(), "{:?}", merged.conflicts);
    assert!(merged.document.element("inst_badge_root").expect("inst").attributes.contains_key(marker.as_str()));
    let rules = scoped_rules(&merged.document, ".card");
    assert_eq!(rules.len(), 1, "scoped rule must survive when merged instance override carries {marker}");
    assert_eq!(Document::parse(merged.document.to_json()).expect("reopens"), merged.document);
}

#[test]
fn guest_documents_and_deltas_leave_out_private_layers_and_metadata() {
    use crate::guest::Change;
    let doc = Document::empty("private-id", "Poster", 123.);
    let html = "<div data-name='Card' title='private-note' data-sheet-interactions='private-link' data-private='private-value'>Visible</div>\
        <div><i>private-text</i></div><img src='/private-path'><div style='display:none'>private-hidden</div>";
    let plan = doc.import_html(html, crate::html::Target::Append { parent: None }).expect("html");
    let mut doc = doc.apply(&Transaction::new("Insert", plan.operations)).expect("insert").document;
    doc.metadata.migration_warnings = Some(vec!["private-warning".into()]);
    let hidden = doc.ordered_roots()[1].clone();
    doc.metadata.layer_states.insert(hidden, LayerState { hidden: true, locked: false });
    let mut guest = doc.for_guests();
    assert!(guest.to_json().contains("Visible"));
    assert!(!guest.to_json().contains("private-"));
    assert_eq!(guest.metadata.created_at, 0.);
    let first = doc.ordered_roots()[0].clone();
    let op = Operation::LayerSetState { id: first, state: LayerState { hidden: true, locked: false } };
    let next = doc.apply(&Transaction::new("Hide", vec![op])).expect("hide").document.for_guests();
    let change = Change::between(&guest, &next).expect("changed");
    assert!(!serde_json::to_string(&change).expect("delta").contains("private-"));
    change.apply(&mut guest);
    assert_eq!(guest, next);
    assert!(!guest.to_json().contains("Visible"));
}

#[test]
fn a_page_follows_each_edit_exactly() {
    use crate::guest::{Change, Update};
    let doc = Document::empty("private-design", "Shared", 1.);
    let html = "<div data-name='Card' title='Note' style='left:0'><p>One</p></div><div id='b'><i>Two</i></div>";
    let plan = doc.import_html(html, crate::html::Target::Append { parent: None }).expect("html");
    let doc = doc.apply(&Transaction::new("Insert", plan.operations)).expect("insert").document;
    let [card, hidden] = &doc.ordered_roots()[..] else { panic!("two layers") };
    let state = LayerState { hidden: true, locked: false };
    let doc = doc.apply(&Transaction::new("Hide", vec![Operation::LayerSetState { id: hidden.clone(), state }])).expect("hide").document;
    let sent = serde_json::to_string(&Update { document: Some(Box::new(doc.clone())), ..Default::default() }).expect("json");
    let mut held: Document = *serde_json::from_str::<Update>(&sent).expect("update").document.expect("document");
    assert_eq!(held, doc);
    assert_eq!(Change::between(&doc, &doc.clone()), None);
    let index = held.index();
    let mut before = doc.clone();
    for (i, op) in [
        serde_json::from_value(serde_json::json!({ "type": "node.patch", "id": card, "patch": { "kind": "element", "styles": { "left": "9px" } } })).expect("patch"),
        Operation::LayerSetState { id: hidden.clone(), state: LayerState::default() },
        Operation::NodeDelete { id: card.clone() },
        Operation::PageSetName { name: Some("Home".into()) },
    ].into_iter().enumerate() {
        let next = before.apply(&Transaction::new("Edit", vec![op])).expect("edit").document;
        let change = Change::between(&before, &next).expect("a change");
        assert!(i > 0 || (change.nodes.len() == 1 && change.rest.is_none()));
        let wire = serde_json::to_string(&change).expect("json");
        serde_json::from_str::<Change>(&wire).expect("change").apply(&mut held);
        assert_eq!(held.nodes, next.nodes);
        if i == 0 { assert!(std::sync::Arc::ptr_eq(&index, &held.index()), "a restyle keeps the child index"); }
        before = next;
    }
}

#[test]
fn exported_css_writes_a_repeated_declaration_once_where_it_takes_effect() {
    let rule = |id: &str, selector: &str, styles: &[(&str, &str)], conditions: Vec<crate::Condition>| crate::StyleRule {
        id: id.into(), selector: selector.into(), conditions, order: 0.,
        declarations: styles.iter().map(|&(k, v)| (k.into(), v.to_owned())).collect(),
    };
    let sheet = |id: &str, order: f64, rules: Vec<crate::StyleRule>| crate::StyleSheet {
        id: id.into(), name: id.into(), order, rule_order: rules.iter().map(|r| r.id.clone()).collect(),
        rules: rules.into_iter().map(|r| (r.id.clone(), r)).collect(),
    };
    let media = || vec![crate::Condition::Media { query: "(min-width:1px)".into() }];
    let frames = || vec![crate::Condition::Keyframes { name: "in".into(), definition: None }];
    let mut doc = Document::empty("d", "D", 0.);
    doc.stylesheets = [
        sheet("a", 1., vec![
            rule("a1", ":root", &[("--ink", "red"), ("--gap", "4px")], vec![]),
            rule("a2", "p", &[("color", "red")], vec![]),
            rule("a3", "p", &[("color", "red")], media()),
            rule("a4", "from", &[("opacity", "0")], frames()),
            rule("a5", "b", &[("color", "red")], vec![]),
            rule("a6", "from", &[("opacity", "0")], frames()),
        ]),
        sheet("b", 2., vec![
            rule("b1", ":root", &[("--ink", "red"), ("--gap", "8px")], vec![]),
            rule("b2", ".x", &[("color", "blue")], vec![]),
            rule("b3", "p", &[("color", "red")], vec![]),
            rule("b4", "b", &[("color", "red")], vec![]),
        ]),
    ].into_iter().map(|s| (s.id.clone(), s)).collect();
    // The later copy stays, after `.x`. A changed value, a condition and keyframes are kept.
    assert_eq!(doc.to_css(), ":root{--gap:4px}@media (min-width:1px){p{color:red}}@keyframes in{from{opacity:0}}@keyframes in{from{opacity:0}}\
        :root{--ink:red;--gap:8px}.x{color:blue}p{color:red}b{color:red}");
}

#[test]
fn a_change_for_an_editor_keeps_which_layers_are_hidden_or_locked() {
    let empty = Document::empty("d", "D", 0.);
    let plan = empty.import_html("<p>A</p><p>B</p>", crate::html::Target::Append { parent: None }).expect("import");
    let before = empty.apply(&Transaction::new("Start", plan.operations)).expect("start").document;
    let mut after = before.clone();
    after.metadata.layer_states.insert(after.roots[0].clone(), crate::layer_state::LayerState { hidden: true, locked: true });
    let mut copy = before.clone();
    crate::guest::Change::between(&before, &after).expect("change").apply(&mut copy);
    assert_eq!(copy, after);
}

#[test]
fn two_copies_that_apply_the_same_edit_give_nested_instances_the_same_ids() {
    let node = |id: &str, parent: Option<&str>| Node::Element(crate::ElementNode {
        id: id.into(), parent_id: parent.map(Into::into), order: 1., namespace: crate::Namespace::Html, tag: "div".into(),
        attributes: Default::default(), styles: Default::default(),
    });
    let element = |id: &str, parent: Option<&str>| Operation::NodeInsert { node: node(id, parent) };
    let define = |id: &str, nodes: Vec<Node>| Operation::ComponentDefine {
        component: crate::Component { id: id.into(), name: id.into(), template_root_ids: vec![nodes[0].id().into()], stylesheet_id: None, description: None, props: vec![], program: None },
        template: nodes, stylesheet: None,
    };
    let place = |id: &str, root: &str, component: &str, parent: &str, order: f64| Operation::InstanceCreate {
        id: Some(id.into()), root_id: Some(root.into()), component_id: component.into(), parent_id: Some(parent.into()), order, props: Default::default(), slots: Default::default(),
    };
    let edits = [
        Transaction::new("Components", vec![define("small", vec![node("inner", None), node("inner_part", Some("inner"))]), define("large", vec![node("outer", None)]), element("page", None)]),
        Transaction::new("Use", vec![place("used", "live", "large", "page", 1.)]),
        Transaction::new("Nest in a component in use", vec![place("nested", "placeholder", "small", "outer", 2.), element("added", Some("outer"))]),
        Transaction::new("Use again", vec![place("again", "second", "large", "page", 3.)]),
        // These take the ids the copies would have had.
        Transaction::new("In the way", vec![element("third-added", Some("page")), place("third-placeholder-instance", "third", "large", "page", 4.)]),
    ];
    let copy = || edits.iter().fold(Document::empty("d", "D", 0.), |doc, tx| doc.apply(tx).expect("edit").document);
    let doc = copy();
    assert_eq!(doc, copy());
    assert!(doc.nodes.contains_key("third-added-2"));
    assert_eq!(doc.instances["third-placeholder-instance"].root_id, "third");
    assert_eq!(doc.instances["third-placeholder-instance-2"].root_id, "third-placeholder");
}

fn layer_doc() -> Document {
    Document::empty("d", "D", 0.0)
}

fn layer_element(id: &str, tag: &str) -> Node {
    Node::Element(ElementNode {
        id: id.into(), parent_id: None, order: 1.0, namespace: Namespace::Html,
        tag: tag.into(), attributes: Default::default(), styles: Default::default(),
    })
}

#[test]
fn moni73_node_patch_rejects_attributes_the_import_path_drops() {
    let doc = layer_doc()
        .apply(&Transaction::new("insert", vec![Operation::NodeInsert { node: layer_element("a", "div") }]))
        .expect("insert").document;
    let mut attributes = BTreeMap::new();
    attributes.insert("onclick".to_owned(), Some("alert(1)".to_owned()));
    attributes.insert("style".to_owned(), Some("color:red".to_owned()));
    let tx = Transaction::new("patch", vec![Operation::NodePatch {
        id: "a".into(),
        patch: NodePatch::Element { tag: None, attributes, styles: Default::default() },
    }]);
    let error = doc.apply(&tx).expect_err("node.patch refuses handler/style attributes");
    assert!(error.to_string().contains("onclick"), "refusal names the attribute: {error}");
    assert!(!doc.element("a").expect("a").attributes.contains_key("onclick"));
}

#[test]
fn moni73_node_insert_rejects_script_elements() {
    let tx = Transaction::new("script", vec![
        Operation::NodeInsert { node: layer_element("sc", "script") },
        Operation::NodeInsert { node: Node::Text(TextNode {
            id: "sct".into(), parent_id: Some("sc".into()), order: 1.0, text: "alert(document.domain)".into(),
        }) },
    ]);
    let error = layer_doc().apply(&tx).expect_err("node.insert refuses <script>");
    assert!(error.to_string().contains("<script>"), "refusal names the tag: {error}");
}

fn layer_guarded_card() -> Document {
    let doc = Document::empty("d", "D", 0.0);
    let doc = doc
        .apply(&Transaction::new("frame", vec![Operation::NodeInsert { node: layer_element("f", "div") }]))
        .expect("frame").document;
    let mut body = layer_element("body", "div");
    body.set_place(Some("t".to_owned()), 1.0);
    let template = vec![layer_element("t", "section"), body];
    doc.apply(&Transaction::new("component", vec![Operation::ComponentDefine {
        component: Component {
            id: "c".into(), name: "Card".into(), program: None,
            template_root_ids: vec!["t".into()], stylesheet_id: None, description: None,
            props: vec![PropDef { name: "content".into(), kind: PropKind::Slot { target: "body".into() } }],
        },
        template,
        stylesheet: None,
    }])).expect("define").document
}

#[test]
fn moni73_instance_slot_content_and_attribute_overrides_are_guarded() {
    let doc = layer_guarded_card();
    let mut script = layer_element("sc", "script");
    script.set_place(None, 1.0);
    let slots = [("content".to_owned(), vec![script])].into();
    let error = doc.apply(&Transaction::new("slot", vec![Operation::InstanceCreate {
        id: Some("i".into()), root_id: None, component_id: "c".into(),
        parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots,
    }])).expect_err("slot content is guarded");
    assert!(error.to_string().contains("<script>"), "{error}");
    let doc = doc.apply(&Transaction::new("instance", vec![Operation::InstanceCreate {
        id: Some("i".into()), root_id: None, component_id: "c".into(),
        parent_id: Some("f".into()), order: 1.0, props: Default::default(), slots: Default::default(),
    }])).expect("instance").document;
    let live = doc.instances["i"].root_id.clone();
    let error = doc.apply(&Transaction::new("override", vec![Operation::InstanceSetOverride {
        instance_id: "i".into(), id: live,
        value: Override::Attributes {
            attributes: [("onclick".to_owned(), Some("alert(1)".to_owned()))].into(),
            properties: Default::default(),
        },
    }])).expect_err("override attributes are guarded");
    assert!(error.to_string().contains("onclick"), "{error}");
}

#[test]
fn moni73_removing_a_refused_attribute_is_allowed_and_deleting_legacy_content_undoes() {
    let doc = layer_guarded_card();
    let doc = doc
        .apply(&Transaction::new("frame", vec![Operation::NodeInsert {
            node: Node::Element(ElementNode {
                id: "a".into(), parent_id: None, order: 2.0, namespace: Namespace::Html, tag: "div".into(),
                attributes: Default::default(), styles: Default::default(),
            }),
        }]))
        .expect("insert").document;
    let removal = Transaction::new("remove", vec![Operation::NodePatch {
        id: "a".into(),
        patch: NodePatch::Element {
            tag: None,
            attributes: [("onclick".to_owned(), None)].into(),
            styles: Default::default(),
        },
    }]);
    let applied = doc.apply(&removal).expect("removal is allowed");
    doc.apply(&applied.inverse).expect("undo of a removal applies");

    let mut refused = ElementNode {
        id: "legacy".into(), parent_id: None, order: 3.0, namespace: Namespace::Html, tag: "div".into(),
        attributes: Default::default(), styles: Default::default(),
    };
    refused.attributes.insert("onclick".into(), "alert(1)".into());
    let mut legacy = doc.clone();
    legacy.nodes.insert("legacy".into(), Node::Element(refused.clone()));
    let deleted = legacy
        .apply(&Transaction::new("delete", vec![Operation::NodeDelete { id: "legacy".into() }]))
        .expect("delete accepted");
    let undone = deleted.document.apply(&deleted.inverse).expect("undo of a legacy delete applies");
    assert!(undone.document.element("legacy").is_some());
}

#[test]
fn phone_status_is_shared_only_while_the_layer_has_a_known_device() {
    use crate::frames::{DEVICE_ATTRIBUTE, FrameSpec, frame_node, status};
    use crate::guest::Change;
    let node = frame_node(FrameSpec { name: "Card", parent: None, order: 1., width: 402., height: 874., left: 0., top: 0. });
    let id = node.id().to_owned();
    let mut doc = Document::empty("d", "Mobile", 0.).apply(&Transaction::new("Insert", vec![Operation::NodeInsert { node }])).unwrap().document;
    let mut guest = doc.for_guests();
    for (device, time) in [(None, "5:01"), (Some("unknown"), "5:02"), (Some("pixel-tablet"), "5:06"), (Some("pixel-11"), "5:03"), (Some("pixel-11"), "99:99"), (Some("iphone-18-pro"), "5:04"), (None, "5:05")] {
        let attributes = [(DEVICE_ATTRIBUTE.into(), device.map(str::to_owned)), (status::TIME.into(), Some(time.into()))].into();
        let patch = NodePatch::Element { tag: None, attributes, styles: Default::default() };
        doc = doc.apply(&Transaction::new("Edit", vec![Operation::NodePatch { id: id.clone(), patch }])).unwrap().document;
        let next = doc.for_guests();
        let public = matches!(time, "5:03" | "5:04");
        assert_eq!(next.element(&id).unwrap().attributes.contains_key(status::TIME), public);
        if let Some(delta) = Change::between(&guest, &next) {
            assert_eq!(serde_json::to_string(&delta).unwrap().contains(time), public);
            delta.apply(&mut guest);
        }
        assert_eq!(guest, next);
    }
}

#[test]
fn phone_viewports_fit_the_play_limit_and_stay_stable_on_repeated_resizes() {
    use crate::frames::{FRAME_PRESET_GROUPS, FrameSpec, frame_node_with_device};
    use crate::interactions::PreviewDevice;
    let phones = FRAME_PRESET_GROUPS.iter().find(|group| group.id == "phone").unwrap();
    for preset in phones.presets {
        let Node::Element(mut frame) = frame_node_with_device(FrameSpec {
            name: "Oversized", parent: None, order: 1., width: 8000., height: 9000., left: 0., top: 0.,
        }, preset.device()) else { panic!("expected an element") };
        let (w, h) = PreviewDevice::Phone.viewport(Some(&frame));
        assert_eq!(w.max(h), 4096.);
        let scale = 4096. / preset.width.max(preset.height);
        assert!((f64::from(w) - preset.width * scale).abs() <= 0.5, "{}", preset.name);
        assert!((f64::from(h) - preset.height * scale).abs() <= 0.5, "{}", preset.name);
        PreviewDevice::Phone.apply(&mut frame);
        assert_eq!(PreviewDevice::Phone.viewport(Some(&frame)), (w, h), "{}", preset.name);
    }
}

#[test]
fn phone_presets_have_stable_hardware_and_editable_chrome_only_on_the_frame() {
    use crate::frames::{DeviceFrame, FRAME_PRESET_GROUPS, FrameSpec, IPHONE_18_PRO, PIXEL_11, frame_node_with_device, status};
    for group in FRAME_PRESET_GROUPS {
        for preset in group.presets {
            assert_eq!(preset.device().is_some(), group.id == "phone", "{}", preset.name);
            if let Some(device) = preset.device() {
                assert_eq!(DeviceFrame::by_id(device.id), Some(device));
                assert_eq!(device.android(), preset.name.starts_with("Google Pixel"));
            }
        }
    }
    for preset in [IPHONE_18_PRO, PIXEL_11] {
        let device = preset.device().expect("phone");
        let node = frame_node_with_device(FrameSpec {
            parent: None, order: 1., name: "Home", width: preset.width, height: preset.height, left: 80., top: 80.,
        }, Some(device));
        let id = node.id().to_owned();
        let doc = Document::empty("d", "Mobile", 0.).apply(&Transaction::new("Insert", vec![Operation::NodeInsert { node }])).unwrap().document;
        let before = doc.element(&id).unwrap();
        assert_eq!(device.status_bar(&before.attributes).time, if device.android() { "9:30" } else { "9:41" });
        let attributes = [(status::TIME, "14:05"), (status::BATTERY, "28"), (status::TONE, "light"), (status::WIFI, "off"), (status::SIGNAL, "2")]
            .map(|(key, value)| (key.to_owned(), Some(value.to_owned()))).into();
        let patch = NodePatch::Element { tag: None, attributes, styles: Default::default() };
        let edited = doc.apply(&Transaction::new("Edit", vec![Operation::NodePatch { id: id.clone(), patch }])).unwrap();
        let saved = Document::parse(edited.document.to_json()).unwrap();
        assert_eq!(saved.nodes.len(), 1);
        assert_eq!(saved.element(&id).unwrap().styles, before.styles);
        assert_eq!(saved.to_html(), doc.to_html());
        assert_eq!(saved.to_tailwind_page(), doc.to_tailwind_page());
        for view in [&saved, &saved.for_guests()] {
            assert_eq!(device.status_bar(&view.element(&id).unwrap().attributes),
                status::Bar { time: "14:05", battery: 28, signal: 2, wifi: false, tone: "light" });
        }
        assert_eq!(saved.apply(&edited.inverse).unwrap().document, doc);
    }
}

#[test]
fn landscape_mobile_presets_keep_their_identity_without_exporting_it_as_markup() {
    use crate::frames::{DeviceFrame, FrameSpec, SCREEN_PRESET_ATTRIBUTE, find_preset, frame_node_from_preset};
    for (name, mobile) in [("iPhone Duo unfolded", true), ("Google Pixel Tablet", true), ("Surface Pro 11", true), ("Desktop", false)] {
        let preset = find_preset(name).expect("preset");
        let node = frame_node_from_preset(FrameSpec {
            parent: None, order: 1., name: "Dashboard", left: 0., top: 0., width: preset.width, height: preset.height,
        }, Some(preset), None);
        let id = node.id().to_owned();
        let doc = Document::empty("d", "Dashboard", 0.).apply(&Transaction::new("Insert", vec![Operation::NodeInsert { node }])).unwrap().document;
        let saved = Document::parse(doc.to_json()).expect("saved frame");
        let attrs = &saved.element(&id).expect("frame").attributes;
        assert_eq!(attrs.get(SCREEN_PRESET_ATTRIBUTE).map(String::as_str), mobile.then_some(name));
        assert!(DeviceFrame::of(&saved.nodes[&id]).is_none());
        for html in [saved.to_html(), saved.portable_html(), saved.to_tailwind_page()] {
            assert!(!html.contains(SCREEN_PRESET_ATTRIBUTE));
        }
    }
}

#[test]
fn frame_picker_device_ids_round_trip_and_leave_exported_markup_clean() {
    use crate::frames::{DEVICE_ATTRIBUTE, DeviceFrame, FrameSpec, FRAME_PRESET_GROUPS, frame_node_with_device};
    let mut ids = std::collections::HashSet::new();
    for group in FRAME_PRESET_GROUPS {
        for &preset in group.presets {
            let hardware = match group.id {
                "phone" | "tablet" | "smartwatch" => true,
                "desktop" => !matches!(preset.name, "Full HD" | "Wireframe"),
                _ => false,
            };
            assert_eq!(preset.mockup().is_some(), hardware, "{}", preset.name);
            let Some(device) = preset.mockup() else { continue };
            assert_eq!(device.is_mobile(), matches!(group.id, "phone" | "tablet"), "{}", preset.name);
            assert!(ids.insert(device.id));
            assert_eq!(DeviceFrame::by_id(device.id), Some(device));
            let (width, height) = (preset.width, preset.height);
            let node = frame_node_with_device(FrameSpec {
                parent: None, order: 1., name: preset.name, left: 80., top: 80., width, height,
            }, Some(device));
            let id = node.id().to_owned();
            let tx = Transaction::new("Insert", vec![Operation::NodeInsert { node }]);
            let doc = Document::empty("d", "Devices", 0.).apply(&tx).expect("insert").document;
            assert_eq!(DeviceFrame::of(&doc.nodes[&id]), Some(device));
            assert!(!doc.to_html().contains(DEVICE_ATTRIBUTE));
            assert!(!doc.element(&id).expect("frame").styles.contains_key("container-type"));
            assert!(!doc.to_html().contains("container-type"));
            assert_eq!(device.outsets(width / 2., height / 2.), device.outsets(width, height).map(|p| p / 2.));
        }
    }
    assert!(DeviceFrame::by_id("unknown").is_none());
}

#[test]
fn three_export_is_scoped_and_only_emits_validated_constructors() {
    let mut doc = sample();
    let data = include_str!("../tests/fixtures/three.json");
    let add = |id: &str| Operation::NodePatch {
        id: id.into(),
        patch: NodePatch::Element { tag: None, styles: Default::default(),
            attributes: [(three::ATTRIBUTE.into(),Some(data.into()))].into() },
    };
    assert!(doc.to_three(None).is_err());
    let applied = doc.apply(&Transaction::new("Insert",vec![add("b")])).expect("insert");
    doc = applied.document;
    assert!(doc.three_scene(Some("b")).is_ok());
    assert!(doc.three_scene(Some("missing")).is_err());
    let code = doc.to_three(Some("a")).expect("frame");
    assert!(code.contains("new THREE.BoxGeometry(2, 1.5, 0.5, 1, 1, 1)"));
    assert!(code.contains("new THREE.WebGLRenderer") && code.contains("renderer.dispose()"));
    assert_eq!(doc.to_three(None), Ok(code.clone()));
    assert_eq!(doc.for_guests().to_three(Some("b")), Ok(code.clone()));
    assert!(doc.apply(&applied.inverse).expect("undo").document.to_three(None).is_err());
    let both = doc.apply(&Transaction::new("Second",vec![add("a")])).expect("second").document;
    assert!(both.three_scene(Some("a")).is_err());
    assert!(both.to_three(None).is_err());
    assert_eq!(both.to_three(Some("b")),Ok(code));
    doc.metadata.layer_states.insert("a".into(), LayerState { hidden:true,locked:false });
    assert!(doc.three_scene(Some("b")).is_err());
    assert!(doc.to_three(Some("b")).is_err());
    assert!(doc.to_three(None).is_err());
}

#[test]
fn three_transactions_validate_insert_and_patch_and_allow_removal() {
    let doc = sample();
    let insert = |value: &str| {
        let mut node = layer_element("new", "div");
        if let Node::Element(e) = &mut node {
            e.attributes.insert(three::ATTRIBUTE.into(), value.to_owned());
        }
        Operation::NodeInsert { node }
    };
    let patch = |value: Option<&str>| Operation::NodePatch {
        id: "a".into(),
        patch: NodePatch::Element {
            tag: None, styles: Default::default(),
            attributes: [(three::ATTRIBUTE.into(), value.map(str::to_owned))].into(),
        },
    };
    let data = include_str!("../tests/fixtures/three.json");
    for bad in [r#"{"PRIVATE":true}"#.to_owned(), data.replace("\"near\":0.1", "\"near\":0")] {
        for op in [insert(&bad), patch(Some(&bad))] {
            let err = doc.apply(&Transaction::new("Bad scene", vec![op])).expect_err("invalid scene");
            let message = err.to_string();
            assert!(message.contains(three::ATTRIBUTE) && !message.contains("PRIVATE"), "{message}");
        }
    }
    let applied = doc.apply(&Transaction::new("Scenes", vec![insert(data), patch(Some(data))])).expect("valid scenes");
    assert_eq!(applied.document.apply(&applied.inverse).expect("undo").document, doc);
    let mut legacy = doc.clone();
    if let Some(Node::Element(e)) = legacy.nodes.get_mut("a") {
        e.attributes.insert(three::ATTRIBUTE.into(), "broken".into());
    }
    assert!(legacy.three_scene(Some("a")).is_err());
    for replacement in [None, Some(data)] {
        let cleaned = legacy.apply(&Transaction::new("Repair", vec![patch(replacement)])).expect("repair invalid data");
        assert_eq!(cleaned.document.element("a").expect("node").attributes.get(three::ATTRIBUTE).map(String::as_str), replacement);
        let undo = cleaned.document.apply(&cleaned.inverse).expect("undo legacy repair");
        assert_eq!(undo.document, legacy);
        assert_eq!(undo.document.apply(&undo.inverse).expect("redo repair").document, cleaned.document);
    }
}

#[test]
fn three_checks_external_scene_data_before_allocating_geometry_or_exporting() {
    let data = include_str!("../tests/fixtures/three.json");
    for invalid in [
        data.replace("BoxGeometry","BoxGeometry(); alert(1)"),
        data.replace("0.5,1,1,1", "0.5,65535,65535,65535"),
        data.replace("\"near\":0.1", "\"near\":0"),
        data.replace("\"objects\":[", "\"code\":\"private\",\"objects\":["),
        data.replace("\"mesh\":", "\"parent\":0,\"mesh\":"),
        data.replace("\"spin\":[0", "\"spin\":[1e90"),
    ] {
        assert!(three::Scene::parse(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn three_scene_transform_is_validated_separately_from_the_object_limit() {
    let data = include_str!("../tests/fixtures/three.json");
    let mut scene: serde_json::Value = serde_json::from_str(data).expect("fixture");
    let object = scene["objects"][0].clone();
    scene["objects"] = serde_json::Value::Array(vec![object.clone(); 256]);
    scene["root"] = serde_json::json!({
        "position":[1,2,3], "rotation":[0,0,0,1], "scale":[1,1,1], "spin":[0,1,0]
    });
    let parse = |s: &serde_json::Value| three::Scene::parse(&s.to_string());
    let full = parse(&scene).expect("256 meshes with a scene transform");
    assert_eq!(full.objects.len(), 256);
    assert!(full.animated());
    scene["root"]["rotation"][3] = 2.into();
    assert!(parse(&scene).is_err(), "non-unit root quaternion");
    scene["root"]["rotation"][3] = 1.into();
    scene["root"]["mesh"] = object["mesh"].clone();
    assert!(parse(&scene).is_err(), "a transform cannot carry an extra mesh");
    scene["root"].as_object_mut().expect("root").remove("mesh");
    scene["objects"].as_array_mut().expect("objects").push(object);
    assert!(parse(&scene).is_err(), "257 meshes");
}

#[test]
fn three_polyhedra_use_their_own_face_count_at_the_triangle_limit() {
    let source = include_str!("../tests/fixtures/three.json");
    for (shape, last) in [("Tetrahedron", 127), ("Octahedron", 89), ("Icosahedron", 56)] {
        let scene = |detail| {
            let geometry = format!("{shape}Geometry\":[1,{detail}]");
            three::Scene::parse(&source.replace("BoxGeometry\":[2,1.5,0.5,1,1,1]", &geometry))
        };
        assert!(scene(last).is_ok(), "{shape} at detail {last}");
        assert!(scene(last + 1).is_err(), "{shape} over the limit");
    }
}

#[test]
fn three_typescript_only_sets_flat_shading_on_materials_that_accept_it() {
    let source = include_str!("../tests/fixtures/three.json").replace("\"flat\":false", "\"flat\":true");
    for material in ["MeshBasicMaterial", "MeshNormalMaterial", "MeshStandardMaterial"] {
        let data = source.replace("MeshBasicMaterial", material);
        let patch = NodePatch::Element {
            tag: None, styles: Default::default(), attributes: [(three::ATTRIBUTE.into(), Some(data))].into(),
        };
        let tx = Transaction::new("Insert", vec![Operation::NodePatch { id: "b".into(), patch }]);
        let code = sample().apply(&tx).expect("patch").document.to_three(Some("b")).expect("module");
        assert_eq!(code.contains("flatShading: true"), material != "MeshBasicMaterial", "{material}");
    }
}

mod component_packs {
    use crate::{Document, Node, Operation, PropValue, Transaction, component_pack::Snapshot, jsx};

    fn insert(component_id: String, root: &str, props: &[(&str, &str)]) -> Operation {
        Operation::InstanceCreate {
            id: Some(format!("use-{root}")), root_id: Some(root.into()), component_id,
            parent_id: None, order: 10., slots: Default::default(),
            props: props.iter().map(|(name, value)| ((*name).into(), PropValue::Text((*value).into()))).collect(),
        }
    }

    #[test]
    fn pack_reuses_the_edited_definition_and_undoes_each_insertion() {
        let source = Document::empty("source", "Source", 0.);
        let imported = source.import_component(&jsx::Import {
            symbol: "Badge".into(), code: "export function Badge({ label = 'New' }) { return <span>{label}</span>; }".into(),
            path: Some("src/badge.tsx".into()), ..Default::default()
        }).unwrap();
        let source = source.apply(&Transaction::new("Import", imported.operations)).unwrap().document;
        let snapshot = Snapshot::capture(&source, &imported.component_id).unwrap();
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(!json.contains("src/badge.tsx"));
        let snapshot: Snapshot = serde_json::from_str(&json).unwrap();
        let (id, mut ops) = snapshot.plan(&source).unwrap();
        assert_ne!(id, imported.component_id);
        ops.push(insert(id.clone(), "first", &[("label", "Custom")]));
        let first = source.apply(&Transaction::new("Pack", ops)).unwrap();
        let child = first.document.index().children("first")[0].clone();
        assert!(matches!(&first.document.nodes[&child], Node::Text(t) if t.text == "Custom"));
        assert_eq!(first.document.apply(&first.inverse).unwrap().document, source);
        let edited = first.document.apply(&Transaction::new("Rename", vec![Operation::ComponentRename {
            id: id.clone(), name: "My badge".into(),
        }])).unwrap().document;
        let edited = Document::parse(edited.to_json()).unwrap();
        let (same_id, mut ops) = snapshot.plan(&edited).unwrap();
        assert_eq!(same_id, id);
        assert!(ops.is_empty());
        ops.push(insert(same_id, "second", &[]));
        let second = edited.apply(&Transaction::new("Pack again", ops)).unwrap();
        assert_eq!(second.document.components[&id].name, "My badge");
        assert_eq!(second.document.apply(&second.inverse).unwrap().document, edited);
    }

    #[test]
    fn visual_pack_keeps_local_rules_and_transitive_variables_without_the_source_design() {
        use crate::{Component, PropDef, PropKind, html::{CssScope, Target}};
        let source = Document::empty("design", "Source", 0.);
        let global = source.import_html(
            "<style>:root { --ink: var(--color-blue); --color-blue: #113355; --unrelated: salmon; } .private { color: purple; }</style><div>Not part of the pack</div>",
            Target::Append { parent: None },
        ).unwrap();
        let source = source.apply(&Transaction::new("Theme", global.operations)).unwrap().document;
        let visual = source.import_html_with_scope(
            "<style>.tile { color: var(--ink); border-radius: 12px; }</style><aside class='tile' style='padding: 8px'>Original</aside>",
            Target::Append { parent: None }, CssScope::Local,
        ).unwrap();
        let visual_root = visual.roots[0].clone();
        let source = source.apply(&Transaction::new("Visual", visual.operations)).unwrap().document;
        let index = source.index();
        let label = &index.children(&visual_root)[0];
        let layers = crate::clipboard::Layers::capture(&source, &[visual_root.clone()]).fresh_copy().unwrap();
        let [root, text] = layers.nodes.as_slice() else { panic!("two template layers") };
        assert_ne!(label, text.id());
        let component = Component {
            id: "tile".into(), name: "Tile".into(), template_root_ids: vec![root.id().into()], stylesheet_id: None,
            description: None, program: None, props: vec![PropDef { name: "label".into(), kind: PropKind::Text { target: text.id().into() } }],
        };
        let source = source.apply(&Transaction::new("Make component", vec![Operation::ComponentDefine {
            component, template: layers.nodes, stylesheet: None,
        }])).unwrap().document;
        let snapshot = Snapshot::capture(&source, "tile").unwrap();
        let json = serde_json::to_string(&snapshot).unwrap();
        for unrelated in ["Not part of the pack", "--unrelated", ".private"] {
            assert!(!json.contains(unrelated));
        }
        let destination = Document::empty("other", "Other", 0.);
        let (id, mut ops) = snapshot.plan(&destination).unwrap();
        ops.push(insert(id, "placed", &[("label", "Welcome")]));
        let result = destination.apply(&Transaction::new("Place", ops)).unwrap();
        let css = result.document.to_css();
        let html = result.document.node_html("placed");
        assert!(html.contains("Welcome") && html.contains("padding:8px"), "{html}");
        assert!(css.contains("border-radius:12px") && css.contains("#113355"), "{css}");
        let color = result.document.variables().into_iter().find(|(_, value)| value == "#113355").unwrap().0;
        assert!(css.contains(&format!("var(--{color})")), "{css}");
        let marker = result.document.element("placed").unwrap().attributes.keys().find(|k| k.starts_with("data-scope_")).unwrap();
        assert!(css.contains(&format!("[{marker}]")));
        assert_ne!(Some(marker), source.element(&visual_root).unwrap().attributes.keys().find(|k| k.starts_with("data-scope_")));
        assert_eq!(result.document.roots, ["placed"]);
        assert_eq!(result.document.apply(&result.inverse).unwrap().document, destination);
        // Missing components, including live nodes, cannot be captured as definitions.
        assert!(Snapshot::capture(&source, &visual_root).is_err());
    }


    #[test]
    fn jsx_pack_preserves_nested_props_slots_and_styles_without_linking_the_source() {
        let source = Document::empty("source", "Source", 0.);
        let panel = source.import_component(&jsx::Import {
            symbol: "Panel".into(), path: Some("src/panel.tsx".into()),
            code: "function Panel({ label, children }) { return <article className='panel'><b>{label}</b><footer>{children}</footer></article>; }".into(),
            css: Some(".panel { border: 1px solid; }".into()), ..Default::default()
        }).unwrap();
        let source = source.apply(&Transaction::new("Panel", panel.operations)).unwrap().document;
        let campaign = source.import_component(&jsx::Import {
            symbol: "Campaign".into(), path: Some("src/campaign.tsx".into()),
            code: "function Campaign({ title = 'Launch' }) { return <main><Panel label={title} style={{padding:8}}><i>Buy now</i></Panel></main>; }".into(),
            ..Default::default()
        }).unwrap();
        let source = source.apply(&Transaction::new("Campaign", campaign.operations)).unwrap().document;
        let snapshot = Snapshot::capture(&source, &campaign.component_id).unwrap();
        let unrelated_pack = Snapshot::capture(&source, &campaign.component_id).unwrap();
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(!json.contains("src/"));
        let snapshot: Snapshot = serde_json::from_str(&json).unwrap();
        let destination = Document::empty("target", "Target", 0.);
        let (id, mut ops) = snapshot.plan(&destination).unwrap();
        ops.push(insert(id.clone(), "campaign", &[("title", "Live today")]));
        let placed = destination.apply(&Transaction::new("Place", ops)).unwrap();
        let view = &placed.document;
        let html = view.node_html("campaign");
        assert!(html.contains("Live today") && html.contains("Buy now") && html.contains("padding:8px"), "{html}");
        assert!(view.to_css().contains("border:1px solid"));
        let nested = view.instance_rooted_at(&view.index().children("campaign")[0]).unwrap();
        assert_ne!(nested.component_id, panel.component_id);
        assert_eq!(view.components.len(), 2);
        let (other, ops) = unrelated_pack.plan(view).unwrap();
        assert_ne!(id, other);
        assert!(!ops.is_empty());
        let undone = view.apply(&placed.inverse).unwrap();
        assert_eq!(undone.document, destination);
        let redone = undone.document.apply(&undone.inverse).unwrap();
        assert_eq!(redone.document, *view);
    }

    fn jsx_component(doc: &Document, symbol: &str, code: &str, css: Option<&str>) -> (Document, String) {
        let plan = doc.import_component(&jsx::Import {
            symbol: symbol.into(), code: code.into(), css: css.map(str::to_owned), ..Default::default()
        }).unwrap();
        (doc.apply(&Transaction::new("Import", plan.operations)).unwrap().document, plan.component_id)
    }

    fn page(html: &str) -> Document {
        let doc = Document::empty("other", "Other", 0.);
        let plan = doc.import_html(html, crate::html::Target::Append { parent: None }).unwrap();
        doc.apply(&Transaction::new("Page", plan.operations)).unwrap().document
    }

    #[test]
    fn placing_an_older_library_entry_scopes_its_saved_styles() {
        let (source, id) = jsx_component(&page("<p>Source</p>"), "Panel",
            "function Panel() { return <article className='panel' />; }", Some(".panel, article { color: red }"));
        let component = &source.components[&id];
        // The original library format saved the source stylesheet and template verbatim.
        let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
            "key": crate::new_id("pack"), "context": [],
            "definitions": [{
                "component": component, "instances": [],
                "template": [source.nodes[&component.template_root_ids[0]]],
                "stylesheet": source.stylesheets[component.stylesheet_id.as_ref().unwrap()]
            }]
        })).unwrap();
        let dest = page("<article class='panel'>Mine</article>");
        let (id, mut ops) = snapshot.plan(&dest).unwrap();
        ops.push(insert(id, "placed", &[]));
        let view = dest.apply(&Transaction::new("Place", ops)).unwrap().document;
        let markers = crate::html::scope_markers(&view.nodes["placed"]).collect();
        let rule = view.stylesheets.values().flat_map(|s| s.rules.values()).find(|r| r.selector.contains(".panel")).unwrap();
        assert!(crate::html::needs_marker(&rule.selector, &markers), "{}", rule.selector);
    }

    #[test]
    fn packed_css_styles_the_pack_and_no_other_layer() {
        let source = Document::empty("source", "Source", 0.);
        let (source, _) = jsx_component(&source, "Panel", "function Panel() { return <article className='panel'>Inside</article>; }",
            Some(":root { --gap: 4px; } .panel { color: red; } .panel::before, .panel > svg { color: green; } [data-theme=\"dark\"] .panel { color: blue; }"));
        let (source, card) = jsx_component(&source, "Card", "function Card() { return <main><Panel /></main>; }", None);
        let snapshot = Snapshot::capture(&source, &card).unwrap();
        let destination = page("<div class='panel'>Mine</div>");
        let (id, mut ops) = snapshot.plan(&destination).unwrap();
        ops.push(insert(id, "placed", &[]));
        let placed = destination.apply(&Transaction::new("Place", ops)).unwrap();
        let view = &placed.document;
        let rules: Vec<_> = view.stylesheets.values().flat_map(|s| s.rules.values()).filter(|r| r.selector.contains("panel") || r.declarations.contains_key("--gap")).collect();
        assert_eq!(rules.len(), 4);
        let root = view.element("placed").unwrap();
        let marker = root.attributes.keys().find(|k| k.starts_with("data-scope_")).expect("the pack root is marked");
        let nested = view.index().children("placed")[0].clone();
        assert!(view.element(&nested).unwrap().attributes.contains_key(marker.as_str()), "a nested component keeps its look when used alone");
        for rule in &rules {
            assert!(crate::html::needs_marker(&rule.selector, &[marker.as_str()].into()), "{}", rule.selector);
            assert!(!rule.selector.contains("::before:where"), "{}", rule.selector);
        }
        assert_eq!(placed.document.apply(&placed.inverse).unwrap().document, destination);
        // Saving the placed copy again keeps one scope, not one inside another.
        let again = Snapshot::capture(view, view.components.values().find(|c| c.name == "Card").unwrap().id.as_str()).unwrap();
        let (id, mut ops) = again.plan(&page("<p>Empty</p>")).unwrap();
        ops.push(insert(id, "again", &[]));
        let copy = page("<p>Empty</p>").apply(&Transaction::new("Place", ops)).unwrap().document;
        for rule in copy.stylesheets.values().flat_map(|s| s.rules.values()).filter(|r| r.selector.starts_with(".panel:where")) {
            assert_eq!(rule.selector.matches(":where").count(), rule.selector.matches(".panel").count(), "{}", rule.selector);
        }
    }

    #[test]
    fn packed_nested_svg_attribute_props_keep_paint_and_literal_labels() {
        use crate::{PropDef, PropKind};
        let (source, id) = jsx_component(&page("<style>:root { --ink: blue }</style><p>Source</p>"),
            "Mark", "function Mark() { return <svg />; }", None);
        let target = &source.components[&id].template_root_ids[0];
        let props = [("ink", "fill"), ("label", "aria-label")].into_iter().map(|(name, attribute)| PropDef {
            name: name.into(), kind: PropKind::Attribute { target: target.clone(), attribute: attribute.into() },
        }).collect();
        let source = source.apply(&Transaction::new("Bind", vec![Operation::ComponentSetProps { id, props }])).unwrap().document;
        let (source, card) = jsx_component(&source, "Card",
            "function Card() { return <main><Mark ink='var(--ink)' label='var(--ink)' /></main>; }", None);
        let dest = page("<style>:root { --ink: red }</style><p>Destination</p>");
        let (id, mut ops) = Snapshot::capture(&source, &card).unwrap().plan(&dest).unwrap();
        ops.push(insert(id, "placed", &[]));
        let view = dest.apply(&Transaction::new("Place", ops)).unwrap().document;
        let attrs = &view.element(&view.index().children("placed")[0]).unwrap().attributes;
        let ink = attrs["fill"].strip_prefix("var(--").and_then(|v| v.strip_suffix(')')).unwrap();
        assert_eq!(view.variables()[ink], "blue");
        assert_eq!(attrs["aria-label"], "var(--ink)");
    }

    #[test]
    fn packed_keyframes_and_their_references_are_private_in_the_export() {
        use crate::interactions::{Action, Interaction, Trigger};
        let source = page("<style>:root { --motion: var(--name) 2s; --name: pulse; --font: pulse }</style><p>Source</p>");
        let (source, id) = jsx_component(&source, "Panel",
            r#"function Panel({motion = 'pulse'}) { return <article className="panel" title={motion} style={{animationName:motion}}><span style={{animation:'pulse 3s ease'}} /></article>; }"#,
            Some(r#"@keyframes pulse { from { opacity:0 } to { opacity:1 } }
                    @keyframes linear { to { opacity:0.1 } }
                    .panel { animation: 1s linear pulse, other 1s steps(2, end); font-family: var(--font) }
                    em { animation: var(--missing, pulse 1s ease) }
                    span { animation-name: "pulse", pulse-more; animation: var(--motion) }"#));
        let root = source.components[&id].template_root_ids[0].clone();
        let source = source.apply(&Transaction::new("Animate", vec![Operation::InteractionAdd {
            id: root.clone(), interaction: Interaction {
                id: "play".into(), trigger: Trigger::Click, action: Action::PlayAnimation { target: root, name: "pulse".into() },
            },
        }])).unwrap().document;
        let dest = page("<style>@keyframes pulse { to { opacity:0.5 } } .existing { animation:pulse 5s }</style><div class='existing'/>");
        let existing = dest.to_css();
        let (id, mut ops) = Snapshot::capture(&source, &id).unwrap().plan(&dest).unwrap();
        ops.push(insert(id, "placed", &[]));
        let placed = dest.apply(&Transaction::new("Place", ops)).unwrap();
        let doc = &placed.document;
        let name = &doc.element("placed").unwrap().styles["animation-name"];
        assert_ne!(name, "pulse");
        assert_eq!(doc.element("placed").unwrap().attributes["title"], "pulse");
        assert_eq!(doc.element(&doc.index().children("placed")[0]).unwrap().styles["animation"], format!("{name} 3s ease"));
        let html = doc.to_page();
        assert!(html.contains(&existing) && html.contains(&format!("@keyframes {name}{{from{{opacity:0}}to{{opacity:1}}}}")), "{html}");
        assert!(html.contains(&format!("1s linear {name}, other 1s steps(2, end)")));
        assert!(html.contains(&format!("animation-name:{name}, pulse-more")));
        assert!(html.contains(&format!("var(--missing, {name} 1s ease)")));
        assert!(doc.variables().values().any(|value| value == name));
        assert!(doc.variables().values().any(|value| value == "pulse"));
        assert_eq!(doc.interactions("placed")[0].action, Action::PlayAnimation { target: "placed".into(), name: name.clone() });
        assert_eq!(doc.apply(&placed.inverse).unwrap().document, dest);
    }

    #[test]
    fn packed_shared_props_translate_only_their_css_uses() {
        let source = page("<style>:root { --brand: red; --accent: orange }</style><p>Source</p>");
        let (source, _) = jsx_component(&source, "Swatch",
            "function Swatch({color = 'var(--brand)'}) { return <span style={{color}} title={color} data-brand={color === 'var(--brand)'}>{color}</span>; }", None);
        let (source, card) = jsx_component(&source, "Card",
            "function Card({tone = 'var(--accent)'}) { return <div><Swatch/><Swatch color='var(--accent)'/><Swatch color={tone}/></div>; }", None);
        let snapshot = Snapshot::capture(&source, &card).unwrap();
        let dest = page("<style>:root { --brand: green; --accent: blue }</style><p>Destination</p>");
        let (id, mut ops) = snapshot.plan(&dest).unwrap();
        ops.push(insert(id, "placed", &[]));
        let placed = dest.apply(&Transaction::new("Place", ops)).unwrap().document;
        let doc = Document::parse(placed.to_json()).unwrap();
        let index = doc.index();
        let vars = doc.variables();
        let swatches = index.children("placed");
        assert_eq!(swatches.len(), 3);
        for (root, (authored, expected)) in swatches.iter().zip([("var(--brand)", "red"), ("var(--accent)", "orange"), ("var(--accent)", "orange")]) {
            let el = doc.element(root).unwrap();
            let name = el.styles["color"].strip_prefix("var(--").and_then(|v| v.strip_suffix(')')).unwrap();
            assert_eq!(vars[name], expected);
            assert_eq!(el.attributes["title"], authored);
            assert_eq!(el.attributes["data-brand"], (expected == "red").to_string());
            assert!(matches!(&doc.nodes[&index.children(root)[0]], Node::Text(t) if t.text == authored));
        }
        let edited = doc.apply(&Transaction::new("Change tone", vec![Operation::InstanceSetProps {
            instance_id: "use-placed".into(), props: [("tone".into(), Some(PropValue::Text("purple".into())))].into(),
        }])).unwrap().document;
        let swatch = edited.element(&edited.index().children("placed")[2]).unwrap();
        assert_eq!(swatch.styles["color"], "purple");
        assert_eq!(swatch.attributes["title"], "purple");
    }

    #[test]
    fn packed_props_keep_the_theme_colours_they_name() {
        let theme = "<style>:root { --brand: #e11d48; --quiet: #334155; }</style><p>Source</p>";
        let (source, _) = jsx_component(&page(theme), "Badge",
            "function Badge({ color = 'var(--brand)', label = 'var(--brand)' }) { return <span style={{ color }}>{label}</span>; }", None);
        let (source, card) = jsx_component(&source, "Card",
            "function Card({ tone = 'var(--quiet)' }) { return <main><Badge /><Badge color='var(--quiet)' /><Badge color={tone} /></main>; }", None);
        let snapshot = Snapshot::capture(&source, &card).unwrap();
        let destination = page("<style>:root { --brand: #00ff00; --quiet: #ffff00; }</style><p>Destination</p>");
        let (id, mut ops) = snapshot.plan(&destination).unwrap();
        ops.push(insert(id, "placed", &[]));
        let view = destination.apply(&Transaction::new("Place", ops)).unwrap().document;
        let variables = view.variables();
        assert_eq!((variables["brand"].as_str(), variables["quiet"].as_str()), ("#00ff00", "#ffff00"));
        let colours: Vec<_> = view.index().children("placed").iter().map(|id| {
            let value = &view.element(id).unwrap().styles["color"];
            variables[value.strip_prefix("var(--").and_then(|v| v.strip_suffix(')')).unwrap()].clone()
        }).collect();
        assert_eq!(colours, ["#e11d48", "#334155", "#334155"]);
        assert!(view.node_html("placed").contains(">var(--brand)<"), "text is not a colour");
    }
}

/// `reconcile_scoped_rules` settles what nobody was asked about. A rule or a stylesheet that was
/// picked stays as it was picked, whatever became of the layers its rules are scoped to.
#[test]
fn a_picked_rule_outlives_its_layers_and_a_picked_deletion_stays() {
    use merge::{Side, merge};
    let (base, [root, ..]) = &plans();
    let (sheet, rule) = base.stylesheets.values().find_map(|s| Some((s.id.clone(), s.rules.keys().next()?.clone()))).expect("rule");
    let edit = |doc: &Document, op: Operation| doc.apply(&Transaction::new("Edit", vec![op])).expect("edit").document;
    let padded = |doc: &Document, padding: &str| edit(doc, Operation::RulePatch {
        stylesheet_id: sheet.clone(), id: rule.clone(),
        patch: ops::RulePatch { declarations: Some([("padding".to_owned(), Some(padding.to_owned()))].into()), ..Default::default() },
    });
    let padding = |doc: &Document| doc.stylesheets.get(&sheet)?.rules.get(&rule)?.declarations.get("padding").cloned();
    let edited = padded(base, "9px");
    // The section goes, and its rule with it, its rule alone, or its whole stylesheet.
    let gone = replaced(base, root, "<p>Plain</p>").0.document;
    assert!(scoped_rules(&gone, ".card").is_empty());
    let without_sheet = if gone.stylesheets.contains_key(&sheet) { edit(&gone, Operation::StylesheetDelete { id: sheet.clone() }) } else { gone.clone() };
    // And both change the rule, one of them on the way to layers that no longer need it.
    let patched = edit(&padded(base, "5px"), Operation::NodeDelete { id: root.clone() });
    let copied = |doc: &Document| {
        let copy = crate::clipboard::Layers::capture(doc, std::slice::from_ref(root)).fresh_copy().expect("copy");
        edit(doc, copy.into_operation())
    };
    for (other, left) in [(&gone, None), (&without_sheet, None), (&patched, Some("5px"))] {
        // With a copy of the section on the other side, its marker is there after the deletion too.
        for edited in [&edited, &copied(&edited)] {
            for (main, branch, editor) in [(edited, other, Side::Main), (other, edited, Side::Branch)] {
                let review = merge(base, main, branch, &BTreeMap::new()).expect("review");
                let asked: Vec<_> = review.conflicts.iter().filter(|c| c.target_id == rule || c.target_id == sheet).collect();
                assert_eq!(asked.len(), 1, "{:?}", review.conflicts);
                assert_eq!(padding(&review.document).as_deref(), if editor == Side::Main { Some("9px") } else { left }, "unanswered, Main stays");
                for pick in [Side::Main, Side::Branch] {
                    let picks = review.conflicts.iter().map(|c| (c.id.clone(), pick)).collect();
                    let merged = merge(base, main, branch, &picks).expect("merge");
                    assert!(merged.unresolved.is_empty() && merged.conflicts == review.conflicts);
                    assert_eq!(padding(&merged.document).as_deref(), if pick == editor { Some("9px") } else { left }, "{pick:?} of {:?}", review.conflicts);
                    assert_eq!(Document::parse(merged.document.to_json()).expect("reopens"), merged.document);
                }
            }
        }
    }
    // Next to a pick, what nobody was asked about still follows the layers.
    let other_rule = |order: f64| StyleRule {
        id: "title".into(), selector: base.stylesheets[&sheet].rules[&rule].selector.replace(".card", ".title"),
        declarations: [("color".into(), "navy".to_owned())].into(), conditions: Vec::new(), order,
    };
    let two = edit(base, Operation::RuleInsert { stylesheet_id: sheet.clone(), rule: other_rule(20.0) });
    let (kept, removed) = (padded(&two, "9px"), replaced(&two, root, "<p>Plain</p>").0.document);
    let review = merge(&two, &kept, &removed, &BTreeMap::new()).expect("review");
    assert_eq!(padding(&review.document).as_deref(), Some("9px"));
    assert!(scoped_rules(&review.document, ".title").is_empty(), "{:?}", scoped_rules(&review.document, ".title"));
}

#[test]
fn a_document_read_in_parts_is_the_same_document() {
    let mut doc = Document::empty("parts", "Parts", 0.);
    let html = "<style>.a{color:red}</style><div class='a'><p>One “two” \\ \u{1F600}</p><img src='asset:x'></div>".repeat(40);
    doc = doc.apply(&Transaction::new("Parts", doc.import_html(&html, crate::html::Target::Append { parent: None }).expect("html").operations)).expect("parts").document;
    let json = doc.to_json();
    for threads in [1, 2, 7, 500] {
        assert_eq!(crate::read::read(&json, threads).expect("reads"), doc);
    }
    assert!(crate::read::read(&json.replace("\"kind\":\"text\"", "\"kind\":\"code\""), 4).is_none(), "the plain reader reports what is wrong");
    assert!(crate::read::read(&json[..json.len() - 1], 4).is_none());
}

#[test]
fn a_large_index_built_on_many_threads_keeps_every_family_in_order() {
    let mut doc = Document::empty("wide", "Wide", 0.);
    let node = |id: String, parent: Option<String>, order: f64| Node::Element(ElementNode {
        id, parent_id: parent, order, namespace: Namespace::Html, tag: "div".into(), attributes: Props::new(), styles: Props::new(),
    });
    for f in 0..300 {
        doc.nodes.insert(format!("f{f}"), node(format!("f{f}"), None, -(f as f64)));
        for c in 0..60 {
            doc.nodes.insert(format!("f{f}c{c}"), node(format!("f{f}c{c}"), Some(format!("f{f}")), ((c * 7) % 60) as f64));
        }
    }
    let index = doc.index();
    assert_eq!(index.children.len(), 300);
    assert_eq!(index.ordered_roots(&doc.nodes).first().map(String::as_str), Some("f299"));
    for f in 0..300 {
        let orders: Vec<_> = index.children(&format!("f{f}")).iter().map(|id| doc.nodes[id].order()).collect();
        assert!(orders.len() == 60 && orders.is_sorted());
    }
    assert!(doc.validate_structure().is_ok());
    doc.nodes.insert("lost".into(), node("lost".into(), Some("nowhere".into()), 0.));
    assert!(matches!(doc.validate_structure(), Err(ParseError::BrokenTree { .. })));
}

#[test]
fn imported_declarations_keep_authored_order_through_json() {
    let doc = Document::empty("d", "D", 0.);
    let plan = doc
        .import_html(
            "<style>.m{margin-left:10px;margin:0}</style><div class='m' style='padding-left:4px;padding:0'></div>",
            crate::html::Target::Append { parent: None },
        )
        .expect("markup");
    let doc = doc.apply(&Transaction::new("d", plan.operations)).expect("apply").document;
    let ordered = |doc: &Document| {
        let rule = doc.stylesheets.values().flat_map(|s| s.rules.values()).next().expect("rule");
        let element = doc.nodes.values().filter_map(Node::as_element).find(|e| !e.styles.is_empty()).expect("element");
        let names = |props: &Props| props.keys().map(|k| k.to_string()).collect::<Vec<_>>();
        (names(&rule.declarations), names(&element.styles))
    };
    let (rules, styles) = ordered(&doc);
    assert_eq!(rules, ["margin-left", "margin"]);
    assert_eq!(&styles[..2], ["padding-left", "padding"]);
    let parsed = Document::parse(&doc.to_json()).expect("round trip");
    assert_eq!(ordered(&parsed), (rules, styles));
}

fn prop_names(props: &Props) -> Vec<String> {
    props.keys().map(|k| k.to_string()).collect()
}

#[test]
fn declarations_keep_order_for_equality_repeated_keys_and_patches() {
    let mut first: Props = Props::new();
    first.insert("margin-left".into(), "10px".into());
    first.insert("margin".into(), "0".into());
    let mut second: Props = Props::new();
    second.insert("margin".into(), "0".into());
    second.insert("margin-left".into(), "10px".into());
    assert_ne!(first, second, "order is part of what the declarations mean");

    let repeated = crate::html::parse_declarations("margin-left:10px;margin:0;margin-left:5px");
    assert_eq!(prop_names(&repeated), ["margin", "margin-left"], "the last declaration holds its position");
    assert_eq!(repeated.get("margin-left").map(String::as_str), Some("5px"));

    let doc = Document::empty("d", "D", 0.);
    let plan = doc.import_html("<div style='margin-left:10px;margin:0'></div>", crate::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&Transaction::new("d", plan.operations)).expect("apply").document;
    let id = doc.roots[0].clone();
    let mut patch = crate::PropsPatch::new();
    patch.insert("margin-left".into(), Some("20px".into()));
    let (edited, inverse) = {
        let applied = doc.apply(&Transaction::new("edit", vec![Operation::NodePatch {
            id: id.clone(), patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: patch },
        }])).expect("patch");
        (applied.document, applied.inverse)
    };
    let edited_styles = &edited.element(&id).expect("element").styles;
    assert_eq!(edited_styles.get("margin-left").map(String::as_str), Some("20px"));
    assert_eq!(prop_names(edited_styles).last().map(String::as_str), Some("margin-left"), "a set edit overrides the shorthand before it");
    let undone = edited.apply(&inverse).expect("undo").document;
    assert_eq!(undone.element(&id).expect("element").styles, doc.element(&id).expect("element").styles, "undo restores values and order");
}

#[test]
fn legacy_documents_load_with_the_old_cascade_order() {
    let json = r#"{
      "model":"web","schemaVersion":3,"id":"d","name":"Doc",
      "nodes":{"a":{"kind":"element","id":"a","parentId":null,"order":1,"namespace":"html","tag":"div",
        "attributes":{"title":"t","class":"c"},
        "styles":{"border-bottom-left-radius":"0px","border-radius":"20px"}}},
      "roots":["a"],
      "stylesheets":{"s":{"id":"s","name":"Main","order":1,"ruleOrder":["r"],"rules":{"r":{"id":"r","selector":".c",
        "declarations":{"margin-left":"10px","margin":"0"},"conditions":[],"order":1}}}},
      "stylesheetOrder":["s"],"components":{},"instances":{},"metadata":{"createdAt":1,"updatedAt":2}
    }"#;
    let doc = Document::parse(json).expect("legacy opens");
    let element = doc.element("a").expect("a");
    assert_eq!(prop_names(&element.attributes), ["class", "title"]);
    assert_eq!(prop_names(&element.styles), ["border-radius", "border-bottom-left-radius"], "shorthands come first as the old cascade read them");
    assert_eq!(prop_names(&doc.stylesheets["s"].rules["r"].declarations), ["margin", "margin-left"]);
    assert!(doc.metadata.declarations_ordered);
}

#[test]
fn tailwind_conversion_keeps_conflicting_declarations_inline() {
    let doc = Document::empty("d", "D", 0.);
    let plan = doc.import_html("<div style='width:200px;height:80px'><div style='margin-left:8px;margin:0'></div></div>", crate::html::Target::Append { parent: None }).expect("markup");
    let doc = doc.apply(&Transaction::new("d", plan.operations)).expect("apply").document;
    let code = doc.to_effect_ui(None, code::Styling::Tailwind).expect("effect ui");
    assert!(code.contains("marginLeft"), "conflicting declarations stay as inline CSS in authored order: {code}");
    assert!(!code.contains("ml-"), "{code}");
}

#[test]
fn page_and_layer_order_keep_ties_and_exclude_detached_or_missing_roots() {
    let mut doc = Document::empty("d", "Order", 0.);
    for (id, order, page) in [("b", 3., false), ("a", 3., false), ("p", 8., true), ("c", 1., false), ("q", 2., true), ("detached", 0., false)] {
        let attrs = if page { [(PAGE_ATTRIBUTE.into(), id.to_owned())].into() } else { Props::new() };
        doc.nodes.insert(id.into(), Node::Element(ElementNode {
            id: id.into(), namespace: Namespace::Html, tag: "div".into(), parent_id: None, order, attributes: attrs, styles: Default::default(),
        }));
    }
    doc.roots = ["b", "p", "a", "missing", "q", "c"].map(String::from).into();
    assert_eq!(doc.ordered_roots(), ["c", "q", "b", "a", "p"]);
    assert_eq!(doc.visible_roots(&None), ["c", "b", "a"]);
    assert_eq!(doc.pages().iter().map(|p| p.id.as_deref()).collect::<Vec<_>>(), [None, Some("q"), Some("p")]);
    assert!(matches!(doc.visible_root_ids(&None), std::borrow::Cow::Owned(_)));
    doc.roots = ["c", "b", "a"].map(String::from).into();
    assert!(matches!(doc.visible_root_ids(&None), std::borrow::Cow::Borrowed(_)));
    assert_eq!(doc.visible_roots(&None), ["c", "b", "a"]);
    let index = doc.index();
    assert!(index.roots.get().is_none());
    doc.sync_orders();
    assert_eq!(doc.roots, ["detached", "c", "q", "a", "b", "p"]);
    assert_eq!(index.roots.get(), Some(&doc.roots));
}

#[test]
fn semantic_controls_work_without_kit_state_and_respect_disabled_ancestors() {
    use controls::{Change, Controls, is_control};
    let doc = Document::empty("d", "Controls", 0.);
    let html = "<main><button aria-pressed='true'></button><div role='switch' aria-checked='false'></div>
        <div aria-disabled='true'><button aria-pressed='false'></button></div><div role='tablist'>
        <button role='tab' aria-selected='true'></button><button role='tab' aria-selected='false'></button>
        </div><input type='checkbox' role='switch' aria-checked='true'></main>";
    let plan = doc.import_html(html, html::Target::Append { parent: None }).unwrap();
    let doc = doc.apply(&Transaction::new("Controls", plan.operations)).unwrap().document;
    let index = doc.index();
    let root = &doc.roots[0];
    let ids = index.children(root);
    let press = |id: &str| Controls::new(&doc, root).press(Some(id));
    let set = |id: &str, name: &str, value: &str| Change::Attribute { id: id.into(), name: name.into(), value: Some(value.into()) };
    assert_eq!(press(&ids[0]), [set(&ids[0], "aria-pressed", "false")]);
    assert_eq!(press(&ids[1]), [set(&ids[1], "aria-checked", "true")]);
    assert!(press(&index.children(&ids[2])[0]).is_empty());
    let tabs = index.children(&ids[3]);
    assert_eq!(press(&tabs[1]), [set(&tabs[0], "aria-selected", "false"), set(&tabs[1], "aria-selected", "true")]);
    assert!(!is_control(doc.element(&ids[4]).unwrap()), "native switches use checked");

    let menu_html = "<section>
        <div role='menu'><div role='menuitemradio' aria-checked='true'>A</div><div role='menuitemradio' aria-checked='false'>B</div></div>
        <div role='listbox' aria-multiselectable='true'><div role='option' aria-selected='true'>One</div><div role='option' aria-selected='false'>Two</div></div>
    </section>";
    let base = Document::empty("m", "Menu", 0.);
    let plan = base.import_html(menu_html, html::Target::Append { parent: None }).unwrap();
    let doc = base.apply(&Transaction::new("Menu", plan.operations)).unwrap().document;
    let index = doc.index();
    let root = &doc.roots[0];
    let groups = index.children(root);
    let radios = index.children(&groups[0]);
    assert_eq!(Controls::new(&doc, root).press(Some(&radios[1])), [set(&radios[0], "aria-checked", "false"), set(&radios[1], "aria-checked", "true")]);
    let options = index.children(&groups[1]);
    assert_eq!(Controls::new(&doc, root).press(Some(&options[1])), [set(&options[1], "aria-selected", "true")]);
    assert_eq!(Controls::new(&doc, root).press(Some(&options[0])), [set(&options[0], "aria-selected", "false")]);
}
