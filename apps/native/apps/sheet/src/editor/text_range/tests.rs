use crate::App;
use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};
use sheet_model::{Node, Transaction};

fn poster() -> App {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        let vars = ed.doc.variable_ops(&[("signal".into(), Some("#2248e8".into())), ("gap".into(), Some("8px".into()))].into()).expect("variables");
        ed.transact(db, Transaction::new("Theme", vars));
        ed.drop_text(db, [80.0, 80.0], "Radio Hall");
        let id = ed.selected.clone().expect("layer");
        assert!(ed.begin_canvas_text(&id));
        ed.canvas_text.as_mut().expect("input").edit.set_selection(10, 6);
    });
    app
}

#[test]
fn a_new_text_field_grows_before_the_first_range_is_saved() {
    let mut app = poster();
    app.with_editor(|ed, db| {
        ed.commit_canvas_text(db);
        ed.select(None);
        assert!(ed.add_text(db, [80., 180.]));
    });
    let mut rt = Runtime::new(app, crate::view, (960., 620.), Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("canvas-text", false));
    rt.frame(0.016);
    let rect = |rt: &Runtime<App>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).expect("control").rect;
    let initial = rect(&rt, "canvas-text-editor");
    let revision = rt.state.editor().expect("editor").revision();
    rt.key(KeyEvent { key: Key::Text("Radio Hall".into()), mods: Mods::default() });
    for _ in 0..4 {
        rt.key(KeyEvent { key: Key::Left, mods: Mods { shift: true, ..Default::default() } });
    }
    rt.frame(0.016);
    rt.settle_all();
    let field = rect(&rt, "canvas-text-editor");
    let bar = rect(&rt, "text-range/bar");
    assert!(field[2] > initial[2] && field[3] <= initial[3] + 1.0, "{initial:?} -> {field:?}");
    assert!(bar[1] >= field[1] + field[3] || bar[1] + bar[3] <= field[1], "{field:?}, {bar:?}");
    assert_eq!(rt.state.editor().expect("editor").revision(), revision);
    rt.click("text-range/canvas/bind");
    rt.settle_all();
    rt.click("menu/item/0/var(--signal)");
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.revision(), revision + 1);
    let input = ed.canvas_text.as_ref().expect("editing");
    assert_eq!(input.edit.selected(), "Hall");
    assert_eq!(ed.doc.inline_text(&input.owner).expect("title").text, "Radio Hall");
}

#[test]
fn editing_new_copy_and_binding_one_word_is_one_reversible_action() {
    let mut app = poster();
    app.with_editor(|ed, db| {
        let owner = ed.selected.clone().expect("layer");
        let before = ed.doc.clone();
        let revision = ed.revision();
        let edit = &mut ed.canvas_text.as_mut().expect("input").edit;
        edit.set_selection(0, 10);
        edit.insert("Studio Hall");
        edit.set_selection(11, 7);
        ed.format_selection(db, "color", "var(--signal)");
        assert_eq!(ed.revision(), revision + 1);
        let edit = &ed.canvas_text.as_ref().expect("still editing").edit;
        assert_eq!((edit.anchor, edit.focus), (11, 7));
        assert_eq!(edit.selected(), "Hall");
        assert!(ed.is_text());
        let hall = ed.index.children(&owner)[1].clone();
        assert_eq!(ed.doc.inline_text(&hall).expect("run").text, "Hall");
        assert_eq!(ed.doc.element(&hall).expect("run").styles["color"], "var(--signal)");
        assert_eq!(ed.selected_run_style().expect("style").color.to_hex(), "#2248e8");
        let formatted = ed.doc.clone();
        ed.undo(db);
        assert_eq!(ed.doc.nodes, before.nodes);
        ed.redo(db);
        assert_eq!(ed.doc.nodes, formatted.nodes);
        ed.commit_canvas_text(db);
        assert!(ed.canvas_text.is_none());
        assert!(ed.begin_canvas_text(&owner));
        let input = ed.canvas_text.as_mut().expect("reopen");
        input.edit.set_selection(7, 11);
        input.edit.insert("Night");
        ed.commit_canvas_text(db);
        assert_eq!(ed.doc.inline_text(&owner).expect("paragraph").text, "Studio Night");
        assert_eq!(ed.doc.inline_text(&hall).expect("run").text, "Night");
        assert_eq!(ed.doc.element(&hall).expect("run").styles["color"], "var(--signal)");
        ed.undo(db);
        assert_eq!(ed.doc.nodes, formatted.nodes);
    });
}

#[test]
fn editing_keeps_the_figures_of_one_span() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        let html = "<p style='position:absolute;left:0;top:0;margin:0;font-feature-settings:\"kern\" 0'>Hall <b style='font-variant-numeric:tabular-nums'>1111</b></p>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("markup");
        let id = plan.roots[0].clone();
        ed.transact(db, Transaction::new("Import", plan.operations));
        assert!(ed.begin_canvas_text(&id));
        let input = ed.canvas_text.as_ref().expect("input");
        assert_eq!(input.edit.text, "Hall 1111");
        // The paragraph's own features are in the field's style.
        assert_eq!(input.span_styles(ed), [rune::text::SpanStyle::new(5, 9).features_css("'tnum' 1, 'kern' 0")]);
    });
}

#[test]
fn composing_or_stale_selections_cannot_format_newer_text() {
    for reload in [false, true] {
        let mut app = poster();
        app.with_editor(|ed, db| {
            let revision = ed.revision();
            let input = ed.canvas_text.as_mut().expect("input");
            let text = input.text.clone();
            input.edit.ime(&Ime::Preedit("放送".into(), Some((0, 6)), vec![]));
            ed.format_selection(db, "font-weight", "700");
            ed.commit_canvas_text(db);
            assert_eq!(ed.revision(), revision);
            let input = ed.canvas_text.as_mut().expect("unsaved draft");
            assert!(input.edit.is_composing());
            input.edit.ime(&Ime::Commit("放送".into()));
            input.edit.set_selection(6, input.edit.text.len());
            let agent = Transaction::new("Other editor", ed.doc.plan_text_edit(&text, "Agent text".into()).expect("plan"));
            db.apply(&ed.design.id, revision, &agent, "agent").expect("external write");
            if reload { ed.reload(db); }
            ed.format_selection(db, "color", "var(--signal)");
            assert_eq!(ed.revision(), revision + 1);
            assert!(matches!(ed.doc.nodes.get(&text), Some(Node::Text(t)) if t.text == "Agent text"));
            assert!(ed.canvas_text.as_ref().expect("local draft").edit.text.contains("放送"));
            assert!(ed.status.is_some());
        });
    }
}

#[test]
fn a_rejected_alignment_keeps_the_stale_selection_stale() {
    let mut app = poster();
    app.with_editor(|ed, db| {
        let revision = ed.revision();
        let input = ed.canvas_text.as_ref().expect("input");
        let (text, owner) = (input.text.clone(), input.owner.clone());
        let mut ops = ed.doc.plan_text_edit(&text, "Agent text".into()).expect("plan");
        let styles: sheet_model::PropsPatch = [("text-align".to_owned(), Some("center".to_owned()))].into();
        ops.push(crate::editor::style_operation(&ed.doc, &owner, styles).expect("align"));
        db.apply(&ed.design.id, revision, &Transaction::new("Other editor", ops), "agent").expect("external write");
        ed.text_command(db, crate::text_keys::TextCommand::Align("right"));
        assert_eq!(ed.revision(), revision + 1, "{:?}", ed.status);
        assert_eq!(ed.canvas_text.as_ref().expect("selection").revision, revision);
        ed.format_selection(db, "font-weight", "700");
        assert_eq!(ed.revision(), revision + 1);
        assert!(matches!(ed.doc.nodes.get(&text), Some(Node::Text(t)) if t.text == "Agent text"));
    });
}

#[test]
fn reopening_by_text_id_and_committing_ime_keeps_the_bound_span() {
    let mut app = poster();
    app.with_editor(|ed, db| {
        let owner = ed.selected.clone().expect("layer");
        ed.format_selection(db, "color", "var(--signal)");
        ed.commit_canvas_text(db);
        let span = ed.index.children(&owner)[1].clone();
        let text = ed.index.children(&span)[0].clone();
        let revision = ed.revision();
        assert!(ed.begin_canvas_text(&text));
        let input = ed.canvas_text.as_mut().expect("input");
        assert_eq!(input.owner, owner);
        assert_eq!(input.edit.selected(), "Hall");
        input.edit.ime(&Ime::Preedit("かい".into(), None, vec![]));
        ed.commit_canvas_text(db);
        assert_eq!(ed.revision(), revision);
        ed.canvas_text.as_mut().expect("composing").edit.ime(&Ime::Commit("会場".into()));
        ed.commit_canvas_text(db);
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.doc.inline_text(&owner).expect("title").text, "Radio 会場");
        assert_eq!(ed.doc.inline_text(&text).expect("run").text, "会場");
        assert_eq!(ed.doc.element(&span).expect("binding").styles["color"], "var(--signal)");
        ed.undo(db);
        assert_eq!(ed.doc.inline_text(&owner).expect("title").text, "Radio Hall");
    });
}

#[test]
fn formatting_refuses_bound_content_without_changing_its_text_edit_policy() {
    let mut app = poster();
    app.with_editor(|ed, db| {
        ed.commit_canvas_text(db);
        ed.define_component(db);
        let instance = ed.selected.clone().expect("instance");
        let before = ed.revision();
        assert!(ed.begin_canvas_text(&instance));
        let ct = ed.canvas_text.as_mut().expect("input");
        ct.edit.set_selection(6, 10);
        let text = ct.text.clone();
        assert!(ed.doc.is_bound(&text));
        ed.format_selection(db, "font-weight", "700");
        assert_eq!(ed.revision(), before);
        assert!(ed.status.as_deref().is_some_and(|s| s.contains("component")));
        ed.canvas_text.as_mut().expect("preserved input").edit.insert("Studio");
        ed.commit_canvas_text(db);
        assert_eq!(ed.revision(), before + 1);
        assert_eq!(ed.doc.inline_text(&text).expect("editable prop").text, "Radio Studio");
    });
}

#[test]
fn rune_shift_selection_picker_shortcut_and_undo_keep_the_same_word() {
    let mut rt = Runtime::new(poster(), crate::view, (960., 620.), Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("canvas-text", false));
    rt.frame(0.016);
    rt.settle_all();
    let revision = rt.state.editor().expect("editor").revision();
    let key = |rt: &mut Runtime<App>, key: Key, shift| {
        let cmd = matches!(key, Key::Command(_));
        rt.key(KeyEvent { key, mods: Mods { cmd, shift, ..Default::default() } });
        rt.frame(0.016);
    };
    key(&mut rt, Key::End, false);
    for _ in 0..4 { key(&mut rt, Key::Left, true); }
    assert!(rt.find("text-range/bar").is_some());
    assert!(rt.find("text-range/inspector/weight").is_some());
    rt.click("text-range/canvas/bind");
    rt.settle_all();
    assert_eq!(rt.state.menu.as_ref().expect("tokens").ids().collect::<Vec<_>>(), ["var(--signal)"]);
    rt.click("menu/item/0/var(--signal)");
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.revision(), revision + 1);
    assert_eq!(ed.canvas_text.as_ref().expect("selection").edit.selected(), "Hall");
    let owner = ed.selected.clone().expect("layer");
    let hall = ed.index.children(&owner)[1].clone();
    assert_eq!(ed.doc.element(&hall).expect("run").styles["color"], "var(--signal)");
    key(&mut rt, Key::Command('b'), false);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.revision(), revision + 2);
    assert_eq!(ed.doc.element(&hall).expect("run").styles["font-weight"], "700");
    key(&mut rt, Key::Command('z'), false);
    let ed = rt.state.editor().expect("editor");
    assert!(!ed.doc.element(&hall).expect("run").styles.contains_key("font-weight"));
    assert_eq!(ed.canvas_text.as_ref().expect("input").edit.selected(), "Hall");
    key(&mut rt, Key::Command('z'), true);
    key(&mut rt, Key::Escape, false);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.doc.element(&hall).expect("run").styles["font-weight"], "700");
    assert_eq!(ed.doc.inline_text(&owner).expect("paragraph").text, "Radio Hall");
    assert!(ed.canvas_text.is_none());
}

#[test]
fn a_run_can_be_selected_in_the_inspector_and_colour_preview_cancels_cleanly() {
    let mut app = poster();
    app.with_editor(|ed, db| {
        ed.format_selection(db, "color", "var(--signal)");
        ed.commit_canvas_text(db);
    });
    let mut rt = Runtime::new(app, crate::view, (1440., 900.), Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    rt.settle_all();
    let ed = rt.state.editor().expect("editor");
    let revision = ed.revision();
    let id = ed.selected.as_deref().expect("paragraph");
    let content = ed.doc.inline_text(id).expect("formatted");
    let key = format!("text-range/run/{}", content.runs[1].0);
    rt.update(|_, tx| tx.scroll_into_view_in("inspector", &key));
    rt.settle_all();
    rt.click(&key);
    rt.frame(0.016);
    assert_eq!(rt.state.editor().expect("editor").canvas_text.as_ref().expect("selection").edit.selected(), "Hall");
    rt.click("text-range/canvas/color");
    rt.settle_all();
    assert!(rt.state.paint_picker.is_some());
    rt.click("paint-picker/cancel");
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.revision(), revision);
    assert_eq!(ed.canvas_text.as_ref().expect("editing").edit.selected(), "Hall");
    rt.click("text-range/inspector/weight");
    rt.settle_all();
    rt.click("menu/item/4/500");
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.revision(), revision + 1);
    assert_eq!(ed.selected_run_style().expect("style").font_weight, 500.);
    assert_eq!(ed.selected_run_style().expect("style").color.to_hex(), "#2248e8");
}

#[test]
fn text_over_artwork_is_edited_in_place_without_a_box_behind_it() {
    let copy = "Some more random text, on the real one more and more and more nonsense";
    for (layout, zoom) in [("width:220px;text-align:center", 1.), ("width:220px;text-align:right;line-height:30px;letter-spacing:1px", 1.5), ("white-space:nowrap;text-align:center", 1.)] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            assert!(ed.paste_html(db, &format!("<main style='position:absolute;left:0px;top:0px;width:600px;height:300px;background:#fff'>\
                <div style='position:absolute;left:0px;top:0px;width:600px;height:300px;background:linear-gradient(#d03060,#702040)'></div>\
                <p style='position:absolute;left:60px;top:50px;margin:0;color:#fff;font-size:18px;{layout}'>{copy}</p></main>")), "{:?}", ed.status);
            ed.fitted = true;
            ed.set_camera([40., 40.], zoom);
            ed.select(None);
        });
        let mut rt = Runtime::new(app, crate::view, (1440., 900.), Env::default());
        rt.frame(0.);
        rt.frame(0.016);
        let shown = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| e.path.contains("/camera/") && e.text.as_deref() == Some(copy)).map(|e| e.rect).collect::<Vec<_>>();
        let painted = shown(&rt);
        assert_eq!(painted.len(), 1, "{layout}");
        let (x, y) = (painted[0][0] + painted[0][2] / 2., painted[0][1] + 8.);
        for _ in 0..2 {
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        rt.frame(0.032);
        rt.settle_all();
        assert!(rt.state.editor().expect("editor").canvas_text.is_some(), "{layout}");
        assert!(shown(&rt).is_empty(), "the canvas stops drawing the text its field draws: {layout}");
        let find = |key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).expect("field");
        assert_eq!(find("canvas-text-editor").fill.a, 0., "{layout}");
        let (field, text) = (find("canvas-text").rect, painted[0]);
        assert!((field[1] - text[1]).abs() < 0.1, "{layout}: {text:?} -> {field:?}");
        // The room added for the caret is shared by both sides of centred text.
        assert!((field[0] + field[2] / 2. - text[0] - text[2] / 2.).abs() < 0.6, "{layout}: {text:?} -> {field:?}");
        rt.update(|s, _| s.with_editor(|ed, db| ed.commit_canvas_text(db)));
        rt.frame(0.048);
        assert_eq!(shown(&rt), painted, "{layout}");
    }
}

#[test]
fn every_paragraph_in_the_field_leaves_the_canvas() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<p style='position:absolute;left:60px;top:50px;margin:0;white-space:pre-wrap;unicode-bidi:plaintext'>First line</p>"));
        let id = ed.doc.roots[0].clone();
        assert!(ed.begin_canvas_text(&id));
        ed.canvas_text.as_mut().expect("field").edit = rune::TextEdit::new("First line\nSecond line");
        ed.commit_canvas_text(db);
        ed.fitted = true;
        ed.set_camera([40., 40.], 1.);
    });
    let mut rt = Runtime::new(app, crate::view, (1440., 900.), Env::default());
    rt.frame(0.);
    rt.frame(0.016);
    let shown = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| e.path.contains("/camera/") && e.text.as_deref().is_some_and(|t| t.contains("line"))).count();
    assert_eq!(shown(&rt), 2);
    rt.state.with_editor(|ed, _| {
        let id = ed.doc.roots[0].clone();
        assert!(ed.begin_canvas_text(&id));
    });
    rt.update(|_, _| {});
    rt.frame(0.032);
    assert_eq!(shown(&rt), 0);
}
