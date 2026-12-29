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
