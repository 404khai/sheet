use super::*;
use crate::ops::NodePatch;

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
    let reopened = Document::parse(&applied.document.to_json()).expect("reopen large document");
    assert_eq!(reopened, applied.document);
    let too_many = Transaction::new("Over limit", vec![Operation::NodeInsert { node: node(MAX_NODES) }]);
    assert!(matches!(reopened.apply(&too_many), Err(ApplyError::TooManyNodes)));
    assert_eq!(reopened.nodes.len(), MAX_NODES);
    assert_eq!(reopened.apply(&applied.inverse).expect("undo").document, doc);
    let mut over = reopened;
    let extra = node(MAX_NODES);
    over.nodes.insert(extra.id().into(), extra);
    assert!(matches!(Document::parse(&over.to_json()), Err(ParseError::TooManyNodes { count }) if count == MAX_NODES + 1));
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
    assert_eq!(Document::parse(&hidden.to_json()).expect("round trip"), *hidden);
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
        let reopened = Document::parse(&applied.document.to_json()).expect("reopen library");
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
            assert_eq!(Document::parse(&doc.to_json()).expect("reload props"), doc);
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
        assert_eq!(Document::parse(&win.to_json()).unwrap(), *win);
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
        let mut styles = BTreeMap::new();
        styles.insert("color".to_owned(), Some("var(--ink, black)".to_owned()));
        styles.insert("border-color".to_owned(), Some("var(--ink-2)".to_owned()));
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
        for key in ["fill", "stroke", "aria-label", "data-name", "title", "href"] {
            path.attributes.insert(key.into(), "var(--ink)".into());
        }
        let icon = Node::Element(ElementNode { id: "icon".into(), parent_id: None, tag: "svg".into(), attributes: Default::default(), ..path.clone() });
        let (doc, _) = apply(&inked(), vec![
            define("icon", vec![icon, Node::Element(path)]),
            place("i1", "r1", "icon", "a"),
            Operation::InstanceSetOverride { instance_id: "i1".into(), id: "r1-path".into(), value: Override::Attributes {
                attributes: set(&[
                    ("fill", Some("var( --ink, red)")),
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
        assert_eq!(attributes("path"), pairs(&[
            ("fill", "var(--fg)"), ("stroke", "var(--fg)"),
            ("aria-label", "var(--ink)"), ("data-name", "var(--ink)"),
            ("title", "var(--ink)"), ("href", "var(--ink)"),
        ]));
        assert_eq!(attributes("r1-path"), pairs(&[
            ("fill", "var( --fg, red)"), ("stroke", "var(--fg)"),
            ("aria-label", "The var(--ink) token"), ("data-name", "var(--ink)"),
            ("title", "Use var(--ink)"), ("href", "https://example.com/var(--ink)"),
        ]));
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
    let doc = Document::parse(&doc.to_json()).expect("reopen at limit");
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
    assert!(matches!(Document::parse(&stored.to_json()), Err(ParseError::TooDeep)));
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
        assert_eq!(Document::parse(&merged.document.to_json()).expect("the merged document reopens").roots, vec!["a"]);
    }
}

#[test]
fn rule_order_keeps_duplicates_skips_stale_ids_and_sorts_missing_rules() {
    let mut sheet = StyleSheet {
        id: "s".into(),
        name: "Imported".into(),
        order: 0.0,
        rules: HashMap::new(),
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
    let reopened = Document::parse(&done.document.to_json()).expect("the document reopens");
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
        assert_eq!(Document::parse(&merged.document.to_json()).expect("reopens"), merged.document);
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
    assert_eq!(Document::parse(&merged.document.to_json()).expect("reopens"), merged.document);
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
        :root{--gap:8px;--ink:red}.x{color:blue}p{color:red}b{color:red}");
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
