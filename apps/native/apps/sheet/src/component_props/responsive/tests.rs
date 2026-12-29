use super::*;
use crate::App;
use sheet_css::style::Display;
use sheet_model::code::{Lang, Styling};

fn card() -> App {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, r#"<article data-name="Print" style="position:absolute;left:45px;top:56px;display:flex;flex-direction:column;gap:12px;width:264px;height:362px;box-sizing:border-box;padding:8px;overflow:hidden">
            <div data-name="Art" style="flex:1;background:#cf5138;min-width:0;min-height:0"></div>
            <div data-name="Details" style="display:flex;flex-direction:column;gap:4px">
                <strong data-name="Title">Seceda</strong><span data-name="Size">50 × 70 cm</span>
            </div></article>"#));
        ed.define_component(db);
        assert!(ed.selected_instance().is_some(), "{:?}", ed.status);
    });
    app
}

fn add_rule(ed: &mut Editor, db: &Db, target: &str, test: Test, px: u32, action: Action) {
    ed.start_size_rule(None);
    let edit = ed.size_rule_edit.as_mut().expect("form");
    edit.target = target.into();
    edit.test = test;
    edit.threshold = TextEdit::new(px.to_string());
    edit.action = action;
    let before = ed.revision();
    ed.save_size_rule(db);
    assert_eq!(ed.revision(), before + 1, "{:?} {:?}", ed.status, ed.size_rule_edit.as_ref().and_then(|e| e.error.as_ref()));
}

fn binding(ed: &Editor) -> Bound {
    ed.bound_selection().expect("component instance")
}

fn rect(ed: &Editor, id: &str) -> [f32; 4] {
    ed.layout.boxes[ed.layout.by_node[id]].rect
}

fn layer(ed: &Editor, root: &str, name: &str) -> NodeId {
    ed.doc.descendants(&ed.index, root).into_iter().find(|id| ed.doc.layer_name(id) == name).expect("named layer")
}

#[test]
fn live_resize_uses_the_instance_content_box_without_changing_the_other_copy() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let root = binding(ed).instance.root_id;
        let art = layer(ed, &root, "Art");
        let body = layer(ed, &root, "Details");
        let size = layer(ed, &root, "Size");
        let original = ed.doc.clone();
        let geometry = [rect(ed, &root), rect(ed, &art), rect(ed, &body)];
        add_rule(ed, db, &root, Test::MinWidth, 440, Action::Row);
        assert_eq!(geometry, [rect(ed, &root), rect(ed, &art), rect(ed, &body)], "inactive root layout is transparent");
        ed.undo(db);
        assert_eq!(ed.doc.nodes, original.nodes);
        assert_eq!(ed.doc.instances, original.instances);
        assert_eq!(ed.doc.stylesheets, original.stylesheets);
        ed.redo(db);
        add_rule(ed, db, &size, Test::MaxHeight, 100, Action::Hide);
        assert_eq!(ed.size_rules(&binding(ed)).len(), 2);
        let id = binding(ed).instance.component_id;
        ed.select(None);
        ed.insert_instance(db, &id);
        let other = binding(ed).instance.root_id;
        let other_size = layer(ed, &other, "Size");
        let other_rect = rect(ed, &other);
        ed.select(Some(root.clone()));
        let rev = ed.revision();
        let base = ed.doc.clone();
        let measure = |ed: &Editor| {
            let a = rect(ed, &art);
            let d = rect(ed, &body);
            assert_eq!(a[1], d[1], "the two boxes are in a row");
            assert_eq!(a[0] + a[2] + 12., d[0], "the authored gap survives");
            assert_eq!(ed.styled.nodes[ed.styled.by_id[&size]].style.display, Display::None);
            assert_eq!(rect(ed, &other), other_rect);
            assert!(ed.layout.by_node.contains_key(&other_size));
        };
        ed.begin_resize([1, 1]);
        assert!(ed.preview_resize_with([192., -246.], false, true));
        assert_eq!(ed.size_box(&binding(ed)), Some((440., 100.)));
        measure(ed);
        assert!(ed.preview_resize_with([191., -245.], false, true));
        assert_eq!(rect(ed, &art)[0], rect(ed, &body)[0]);
        assert!(ed.layout.by_node.contains_key(&size));
        assert_eq!(ed.revision(), rev);
        ed.end_resize(db, true);
        assert_eq!(ed.doc, base);
        ed.begin_resize([1, 1]);
        ed.preview_resize_with([296., -270.], false, true);
        ed.end_resize(db, false);
        assert_eq!(ed.revision(), rev + 1);
        measure(ed);
        let tsx = ed.doc.to_react(Some(&root), Styling::Inline, Lang::Tsx).expect("export");
        for needle in ["560px", "92px", "@container", "min-width: 440px", "max-height: 100px"] {
            assert!(tsx.contains(needle), "{needle} missing in {tsx}");
        }
        let doc = sheet_model::Document::parse(ed.doc.to_json()).expect("stored component");
        assert_eq!(doc, *ed.doc);
        ed.undo(db);
        assert_eq!(ed.doc.nodes, base.nodes);
        assert_eq!(ed.doc.instances, base.instances);
        ed.redo(db);
        measure(ed);
    });
}

#[test]
fn rules_edit_remove_and_undo_without_mutating_other_css_or_detaching_the_component() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let root = binding(ed).instance.root_id;
        let size = layer(ed, &root, "Size");
        let before = ed.doc.clone();
        add_rule(ed, db, &size, Test::MaxWidth, 250, Action::Hide);
        assert!(!ed.layout.by_node.contains_key(&size));
        let hidden = ed.doc.clone();
        let rules = ed.size_rules(&binding(ed));
        ed.start_size_rule(Some(&rules[0]));
        let edit = ed.size_rule_edit.as_mut().expect("edit");
        edit.threshold = TextEdit::new("NaN");
        ed.save_size_rule(db);
        assert_eq!(ed.doc, hidden);
        let edit = ed.size_rule_edit.as_mut().expect("retry");
        assert!(edit.error.is_some());
        edit.threshold = TextEdit::new("220");
        ed.save_size_rule(db);
        assert!(ed.layout.by_node.contains_key(&size));
        let changed = ed.size_rules(&binding(ed));
        assert_eq!(changed[0].id, rules[0].id);
        assert_eq!(changed[0].px, 220);
        ed.undo(db);
        assert_eq!(ed.doc.stylesheets, hidden.stylesheets);
        ed.remove_size_rule(db, &rules[0].id);
        assert_eq!(ed.doc.nodes, before.nodes);
        assert_eq!(ed.doc.instances, before.instances);
        assert_eq!(ed.doc.stylesheets, before.stylesheets);
        ed.undo(db);
        assert_eq!(ed.doc.nodes, hidden.nodes);
        assert_eq!(ed.doc.stylesheets, hidden.stylesheets);
    });
}

#[test]
fn the_inspector_can_add_edit_and_remove_a_rule_on_existing_content() {
    let mut rt = rune::Runtime::new(card(), crate::view, (1440., 960.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    let click = |rt: &mut rune::Runtime<App>, key: &str| {
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.find(key).is_some(), "missing {key}");
        rt.click(key);
        rt.frame(0.016);
    };
    click(&mut rt, "size-rules/add");
    click(&mut rt, "size-rules/test");
    click(&mut rt, "menu/item/2/max-height");
    click(&mut rt, "size-rules/save");
    let ed = rt.state.editor().expect("editor");
    let rules = ed.size_rules(&binding(ed));
    assert_eq!(rules.len(), 1, "{:?}", ed.status);
    assert_eq!(rules[0].test, Test::MaxHeight);
    assert_eq!(rules[0].px, 346);
    click(&mut rt, &format!("size-rules/edit/{}", rules[0].id));
    click(&mut rt, "size-rules/cancel");
    click(&mut rt, &format!("size-rules/remove/{}", rules[0].id));
    let ed = rt.state.editor().expect("editor");
    assert!(ed.size_rules(&binding(ed)).is_empty());
}

#[test]
fn shared_scrubs_repaint_all_copies_but_keep_dimensions_overrides_and_undo_local() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let first = binding(ed).instance;
        let root = &first.root_id;
        ed.set_style(db, "border-radius", Some("7px".into()));
        ed.set_style(db, "opacity", Some("0.8".into()));
        ed.select(None);
        ed.insert_instance(db, &first.component_id);
        let other = binding(ed).instance.root_id;
        ed.set_style(db, "width", Some("483px".into()));
        ed.select(None);
        ed.insert_instance(db, &first.component_id);
        let custom = binding(ed).instance.root_id;
        ed.set_style(db, "border-radius", Some("12px".into()));
        ed.select(Some(root.clone()));
        let before = ed.doc.clone();
        let geometry = [rect(ed, root), rect(ed, &other), rect(ed, &custom)];
        let revision = ed.revision();
        ed.shared_style_instance = Some(first.id.clone());
        let radius = |ed: &Editor, id: &str| ed.styled.nodes[ed.styled.by_id[id]].style.radius[0][0].fixed().unwrap_or(0.);
        ed.preview_styles([("border-radius".into(), Some("23px".into()))].into());
        assert_eq!((radius(ed, root), radius(ed, &other), radius(ed, &custom)), (23., 23., 12.));
        assert_eq!(ed.revision(), revision);
        ed.end_style_preview(db, true, "Preview");
        assert_eq!(ed.doc, before);
        ed.preview_styles([("border-radius".into(), Some("21px".into()))].into());
        ed.end_style_preview(db, false, "Shared radius");
        assert_eq!((radius(ed, root), radius(ed, &other), radius(ed, &custom)), (21., 21., 12.));
        assert_eq!(geometry, [rect(ed, root), rect(ed, &other), rect(ed, &custom)]);
        assert_eq!(ed.style("opacity"), Some("0.8"));
        assert!(!ed.has_local("border-radius"));
        ed.undo(db);
        assert_eq!(ed.doc.instances, before.instances);
        assert_eq!(ed.doc.nodes, before.nodes);
        ed.redo(db);
        ed.set_style(db, "width", Some("203px".into()));
        assert_eq!(rect(ed, root)[2], 203.);
        assert_eq!(rect(ed, &other)[2], 483.);
        assert_eq!(rect(ed, &custom)[2], 264.);
        ed.select(Some(other));
        assert!(ed.shared_style_instance.is_none());
    });
}

#[test]
fn selection_colours_in_shared_mode_cover_parts_without_writing_instance_overrides() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let first = binding(ed).instance;
        ed.select(None);
        ed.insert_instance(db, &first.component_id);
        let other = binding(ed).instance.root_id;
        ed.shared_style_instance = Some(binding(ed).instance.id);
        ed.toggle_selection_colors();
        let groups = ed.selection_colors.as_ref().expect("colours");
        let index = groups.iter().position(|g| g.value.as_deref() == Some("#cf5138")).expect("artwork colour");
        ed.inspect_group(true, index, "selection/color");
        ed.property_editor.as_mut().expect("panel").value = TextEdit::new("#2450ff");
        let revision = ed.revision();
        ed.submit_property(db);
        assert_eq!(ed.revision(), revision);
        ed.submit_property(db);
        assert_eq!(ed.revision(), revision + 1);
        for id in [&first.root_id, &other] {
            let art = layer(ed, id, "Art");
            assert_eq!(ed.styled.nodes[ed.styled.by_id[&art]].style.background_color.to_hex(), "#2450ff");
            assert!(!ed.doc.instance_rooted_at(id).expect("instance").overrides.contains_key(&art));
        }
    });
}

#[test]
fn the_last_layout_rule_unwraps_only_the_unmodified_layout_group() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let root = binding(ed).instance.root_id;
        let before = ed.doc.clone();
        add_rule(ed, db, &root, Test::MinWidth, 440, Action::Row);
        let first = ed.size_rules(&binding(ed))[0].id.clone();
        let styled = ed.doc.clone();
        let group = ed.index.children(&root)[0].clone();
        assert_eq!(ed.doc.layer_name(&group), "Layout");
        add_rule(ed, db, &root, Test::MaxHeight, 100, Action::Row);
        let second = ed.size_rules(&binding(ed))[1].id.clone();
        ed.remove_size_rule(db, &second);
        assert_eq!(ed.doc.nodes, styled.nodes);
        assert_eq!(ed.doc.stylesheets, styled.stylesheets);
        ed.remove_size_rule(db, &first);
        assert_eq!(ed.doc.nodes, before.nodes, "{:?}", ed.status);
        assert_eq!(ed.doc.instances, before.instances);
        ed.undo(db);
        assert_eq!(ed.doc.nodes, styled.nodes);
        assert_eq!(ed.doc.instances, styled.instances);
        ed.select(Some(group.clone()));
        ed.set_style(db, "color", Some("blue".into()));
        ed.select(Some(root));
        ed.remove_size_rule(db, &first);
        assert_eq!(ed.doc.element(&group).expect("keep styled layout group").styles["color"], "blue");
    });
}

#[test]
fn size_rules_survive_duplicate_library_transfer_and_same_named_components() {
    use sheet_model::component_pack::Snapshot;
    let mut app = card();
    let mut snapshot = None;
    app.with_editor(|ed, db| {
        let root = binding(ed).instance.root_id;
        let size = layer(ed, &root, "Size");
        add_rule(ed, db, &size, Test::MaxWidth, 250, Action::Hide);
        let id = binding(ed).instance.component_id;
        ed.duplicate(db);
        let copy = binding(ed);
        assert_ne!(copy.instance.root_id, root);
        assert!(!ed.layout.by_node.contains_key(&layer(ed, &copy.instance.root_id, "Size")));
        snapshot = Some(Snapshot::capture(&ed.doc, &id).expect("pack"));
    });
    let mut destination = card();
    destination.with_editor(|ed, db| {
        let before = binding(ed).instance.root_id;
        let (id, ops) = snapshot.as_ref().expect("pack").plan(&ed.doc).expect("place");
        ed.select(None);
        ed.place_component(db, &id, None, ops);
        let imported = binding(ed);
        let size = layer(ed, &imported.instance.root_id, "Size");
        assert_eq!(ed.size_rules(&imported).len(), 1);
        assert!(!ed.layout.by_node.contains_key(&size));
        assert!(ed.layout.by_node.contains_key(&layer(ed, &before, "Size")));
        ed.set_style(db, "width", Some("320px".into()));
        assert!(ed.layout.by_node.contains_key(&size));
    });
}

#[test]
fn part_layout_overrides_inline_display_but_respects_the_visibility_prop() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let inst = binding(ed).instance;
        let part = layer(ed, &inst.root_id, "Details");
        ed.select(Some(part.clone()));
        ed.add_visibility(db);
        let prop = binding(ed).component.props[0].name.clone();
        let style = |ed: &Editor| ed.styled.nodes[ed.styled.by_id[&part]].style.clone();
        for (display, action, direction) in [
            ("grid", Action::Row, FlexDirection::Row),
            ("block", Action::Column, FlexDirection::Column),
        ] {
            ed.set_style(db, "display", Some(display.into()));
            add_rule(ed, db, &part, Test::MaxWidth, 260, action);
            assert!(style(ed).display.is_flex(), "{display}");
            assert_eq!(style(ed).flex_direction, direction);
            ed.set_prop(db, &inst.id, &prop, Some(sheet_model::PropValue::Bool(false)));
            assert_eq!(style(ed).display, Display::None);
            assert!(!ed.layout.by_node.contains_key(&part));
            let html = ed.selection_html().expect("copy parent");
            assert!(html.contains("hidden="), "{html}");
            ed.set_prop(db, &inst.id, &prop, None);
            assert!(style(ed).display.is_flex());
            let rule = &ed.size_rules(&binding(ed))[0];
            ed.remove_size_rule(db, &rule.id);
            assert_eq!(ed.style("display"), Some(display));
        }
    });
}

#[test]
fn adding_a_layout_group_cannot_break_an_authored_child_selector() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let b = binding(ed);
        let sheet = b.component.stylesheet_id.as_ref().expect("styles");
        let selector = "article:hover > div > strong";
        ed.transact(db, Transaction::new("Authored CSS", vec![Operation::RuleInsert {
            stylesheet_id: sheet.clone(),
            rule: StyleRule {
                id: "original".into(), selector: selector.into(), declarations: [("color".into(), "red".into())].into(),
                conditions: vec![Condition::Media {query: "(max-width: 20px)".into()}], order: 1.,
            },
        }]));
        let before = ed.doc.clone();
        let rev = ed.revision();
        ed.start_size_rule(None);
        ed.size_rule_edit.as_mut().expect("edit").threshold = TextEdit::new("500");
        ed.save_size_rule(db);
        assert!(ed.size_rule_edit.as_ref().and_then(|e| e.error.as_ref()).is_some_and(|s| s.contains("child selector")));
        assert_eq!(ed.revision(), rev);
        assert_eq!(ed.doc, before);
        ed.size_rule_edit = None;
        let size = layer(ed, &b.instance.root_id, "Size");
        add_rule(ed, db, &size, Test::MaxWidth, 230, Action::Hide);
        assert_eq!(ed.doc.stylesheets[sheet].rules["original"].selector, selector);
    });
}

#[test]
fn removing_the_last_rule_keeps_authored_container_names_markers_and_declarations() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let b = binding(ed);
        let sheet = b.component.stylesheet_id.as_ref().expect("styles");
        let root = b.component.template_root_ids.first().expect("root");
        let key = new_scope_marker();
        let original: Props = [
            ("container-name".into(), "cq_custom gallery".into()),
            ("container-type".into(), "size".into()),
            ("background".into(), "#6755cd".into()),
        ].into();
        ed.transact(db, Transaction::new("Author CSS", vec![
            mark(root, &key, Some("")),
            add(&ed.doc.stylesheets[sheet], 1., &key, original, vec![]),
        ]));
        let before = ed.doc.clone();
        let size = layer(ed, &b.instance.root_id, "Size");
        add_rule(ed, db, &size, Test::MaxWidth, 220, Action::Hide);
        let def = binding(ed);
        let rules = ed.size_rules(&def);
        assert_eq!(rules.len(), 1);
        let container = ed.styled.nodes[ed.styled.by_id[&b.instance.root_id]].container.as_ref().unwrap();
        assert!(container.answers(Some("gallery")) && container.answers(Some("cq_custom")));
        assert_eq!(container.axes, Axes::Both);
        ed.remove_size_rule(db, &rules[0].id);
        assert_eq!(ed.doc.nodes, before.nodes);
        assert_eq!(ed.doc.stylesheets, before.stylesheets);
    });
}

#[test]
fn shared_styles_cannot_mask_a_prop_through_a_shorthand_in_either_direction() {
    for (controlled, edit, value) in [("background", "background-color", "blue"), ("backgroundColor", "background", "blue"),
        ("padding", "padding-left", "10px"), ("paddingLeft", "padding", "10px")]
    {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            let default = if controlled.starts_with("background") { "red" } else { "20px" };
            let code = format!("function Chip({{tone = '{default}'}}) {{ return <div style={{{{ {controlled}: tone }}}}>Label</div> }}");
            ed.paste_component(db, &code);
            let inst = binding(ed).instance;
            ed.shared_style_instance = Some(inst.id.clone());
            let before = ed.doc.clone();
            ed.set_style(db, edit, Some(value.into()));
            assert!(ed.status.as_deref().is_some_and(|s| s.contains("prop controls")), "{controlled} {edit} {:?}", ed.status);
            assert_eq!(ed.doc, before);
            ed.set_prop(db, &inst.id, "tone", Some(sheet_model::PropValue::Text(value.into())));
            assert_eq!(ed.style(if controlled == "backgroundColor" { "background-color" } else if controlled == "paddingLeft" { "padding-left" } else { controlled }), Some(value));
        });
    }
}

#[test]
fn shared_padding_keeps_a_split_side_when_the_template_longhand_was_suppressed() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let instance = binding(ed).instance;
        let root = &instance.root_id;
        ed.patch_styles(db, root, [
            ("padding".into(), Some("20px".into())),
            ("padding-top".into(), None),
            ("margin-bottom".into(), None),
        ].into(), "Local shorthand and suppressions");
        let before = ed.doc.clone();
        let sides = |ed: &Editor| {
            let p = &ed.styled.nodes[ed.styled.by_id[root]].style.padding;
            [&p.top, &p.right, &p.bottom, &p.left].map(|s| s.fixed().expect("px"))
        };
        assert_eq!(sides(ed), [20.; 4]);
        ed.shared_style_instance = Some(instance.id.clone());
        ed.set_style(db, "padding-left", Some("10px".into()));
        assert_eq!(sides(ed), [20., 20., 20., 10.]);
        let kept = ed.doc.instances[&instance.id].overrides[root].styles().expect("local sides");
        assert_eq!(kept["padding-top"].as_deref(), Some("20px"));
        assert_eq!(kept["margin-bottom"], None, "unrelated suppressions survive");
        ed.undo(db);
        assert_eq!(ed.doc.instances, before.instances);
        assert_eq!(ed.doc.nodes, before.nodes);
    });
}

#[test]
fn shared_style_guard_resolves_logical_and_physical_props_in_the_layers_direction() {
    for (dir, controlled, blocked, allowed) in [
        ("ltr", "paddingInline", "padding-left", "padding-top"),
        ("rtl", "paddingInline", "padding-right", "padding-bottom"),
        ("ltr", "paddingInlineStart", "padding-left", "padding-right"),
        ("rtl", "paddingInlineStart", "padding-right", "padding-left"),
        ("ltr", "paddingLeft", "padding-inline-start", "padding-inline-end"),
        ("rtl", "paddingLeft", "padding-inline-end", "padding-inline-start"),
        ("rtl", "marginBlockStart", "margin-top", "margin-bottom"),
    ] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            let code = format!("function Chip({{space = '20px'}}) {{ return <section dir='{dir}'><div style={{{{ {controlled}: space }}}}>Label</div></section> }}");
            ed.paste_component(db, &code);
            let instance = binding(ed).instance;
            let part = ed.index.children(&instance.root_id)[0].clone();
            ed.select(Some(part));
            ed.shared_style_instance = Some(instance.id);
            let before = ed.doc.clone();
            ed.set_style(db, blocked, Some("10px".into()));
            assert!(ed.status.as_deref().is_some_and(|s| s.contains("prop controls")), "{dir} {controlled} {blocked} {:?}", ed.status);
            assert_eq!(ed.doc, before);
            ed.set_style(db, allowed, Some("12px".into()));
            assert_eq!(ed.style(allowed), Some("12px"), "{dir} {controlled} {allowed}");
        });
    }
}

#[test]
fn reapplying_a_physical_side_only_unmasks_its_logical_override() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let instance = binding(ed).instance;
        ed.shared_style_instance = Some(instance.id.clone());
        ed.set_style(db, "direction", Some("rtl".into()));
        ed.set_style(db, "padding-left", Some("10px".into()));
        ed.shared_style_instance = None;
        ed.set_style(db, "padding-inline", Some("18px 26px".into()));
        assert_eq!(ed.target_style().unwrap().padding.left.fixed(), Some(26.));
        ed.shared_style_instance = Some(instance.id);
        ed.set_style(db, "padding-left", Some("10px".into()));
        let padding = &ed.target_style().unwrap().padding;
        assert_eq!((padding.left.fixed(), padding.right.fixed()), (Some(10.), Some(18.)));
        assert_eq!(ed.style("padding-inline-start"), Some("18px"));
        assert!(!ed.has_local("padding-inline-end"));
        ed.undo(db);
        assert_eq!(ed.style("padding-inline"), Some("18px 26px"));
    });
}

#[test]
fn shared_padding_edits_keep_other_local_sides_and_other_copies_overrides() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let first = binding(ed).instance;
        ed.select(None);
        ed.insert_instance(db, &first.component_id);
        let other = binding(ed).instance.root_id;
        ed.set_style(db, "padding-right", Some("17px".into()));
        ed.select(Some(first.root_id.clone()));
        ed.set_style(db, "padding", Some("20px 21px 22px 23px".into()));
        ed.set_style(db, "opacity", Some("0.6".into()));
        let before = ed.doc.clone();
        ed.shared_style_instance = Some(first.id.clone());
        let sides = |ed: &Editor, id: &str| {
            let p = &ed.styled.nodes[ed.styled.by_id[id]].style.padding;
            [&p.top, &p.right, &p.bottom, &p.left].map(|s| s.fixed().expect("px"))
        };
        ed.set_style(db, "padding-left", Some("10px".into()));
        assert_eq!(sides(ed, &first.root_id), [20., 21., 22., 10.]);
        assert_eq!(sides(ed, &other), [8., 17., 8., 10.]);
        assert_eq!(ed.style("opacity"), Some("0.6"));
        ed.undo(db);
        assert_eq!(ed.doc.instances, before.instances);
        assert_eq!(ed.doc.nodes, before.nodes);
        ed.redo(db);
        ed.set_style(db, "padding", Some("6px".into()));
        assert_eq!(sides(ed, &first.root_id), [6.; 4]);
        assert_eq!(sides(ed, &other), [6., 17., 6., 6.]);
        assert_eq!(ed.style("opacity"), Some("0.6"));
    });
}

#[test]
fn an_unguided_resize_refreshes_the_open_and_collapsed_inspector_before_release() {
    for open in [true, false] {
        let mut app = card();
        app.with_editor(|ed, db| {
            let root = binding(ed).instance.root_id;
            let size = layer(ed, &root, "Size");
            add_rule(ed, db, &size, Test::MaxWidth, 220, Action::Hide);
            ed.size_rules_open = open;
            ed.rulers = false;
            ed.set_camera([180., 110.], 1.);
            ed.fitted = true;
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1440., 960.), rune::Env::default());
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.016);
        let shows = |rt: &rune::Runtime<App>, label: &str| rt.elements().iter().any(|e| e.text.as_deref() == Some(label));
        let rev = rt.state.editor().expect("editor").revision();
        assert!(shows(&rt, "0 of 1 active"));
        let (x, y) = rt.find("resize:10").expect("right edge");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        for dx in [12., 50., 70.] {
            rt.pointer_move(x - dx, y);
            rt.frame(0.016);
        }
        let ed = rt.state.editor().expect("editor");
        assert!(!ed.snap_guides_showing());
        assert_eq!(ed.revision(), rev);
        assert!(shows(&rt, "1 of 1 active"));
        assert_eq!(shows(&rt, "Content box · 178 × 346 px"), open);
        rt.pointer_up(x - 70., y);
        rt.frame(0.016);
        assert_eq!(rt.state.editor().expect("editor").revision(), rev + 1);
    }
}

#[test]
fn removing_a_size_rule_preserves_styles_added_to_its_container_rule() {
    let mut app = card();
    app.with_editor(|ed, db| {
        let b = binding(ed);
        let size = layer(ed, &b.instance.root_id, "Size");
        add_rule(ed, db, &size, Test::MaxWidth, 220, Action::Hide);
        let (sheet, root) = ed.size_sheet(&b).expect("sheet");
        let (base, _) = container_rule(sheet, root).expect("owned container");
        let key = marker(base).expect("scope").to_owned();
        let (sheet, base) = (sheet.id.clone(), base.id.clone());
        ed.transact(db, Transaction::new("Custom CSS", vec![Operation::RulePatch {
            stylesheet_id: sheet.clone(), id: base.clone(),
            patch: RulePatch { declarations: Some([("background".into(), Some("#2450ff".into()))].into()), ..Default::default() },
        }]));
        let rule = &ed.size_rules(&binding(ed))[0];
        ed.remove_size_rule(db, &rule.id);
        let remaining = &ed.doc.stylesheets[&sheet].rules[&base].declarations;
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining["background"], "#2450ff");
        assert!(ed.doc.element(&b.instance.root_id).unwrap().attributes.contains_key(&key));
    });
}
