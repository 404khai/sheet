use super::*;
use sheet_model::{Node, Operation, Transaction, ops::NodePatch};

fn move_away(app: &mut App) {
    for _ in 0..=HOT {
        app.create();
    }
}

#[test]
fn old_tabs_keep_their_own_camera_page_selection_fields_and_undo() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create_named("Work");
    let id = app.editor().expect("work").design.id.clone();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        ed.add_frame(db, 320., 180., "First");
        ed.set_camera([40., 70.], 0.75);
        ed.fitted = true;
        ed.rulers = true;
        ed.left_open = false;
        ed.comment_draft = rune::TextEdit::new("In progress");
        ed.name_edit = Some(rune::TextEdit::new("Pending name"));
    });
    let ed = app.editor().expect("editor");
    let (page, frame) = (ed.page.clone(), ed.selected.clone().expect("frame"));
    let old = Arc::downgrade(&ed.layout);
    let doc = ed.doc.clone();
    let packed = Stored::pack(&doc).expect("round trip");
    move_away(&mut app);
    let tab = app.inactive.get(&id).expect("moved to inactive tabs");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while old.strong_count() > 0 {
        assert!(std::time::Instant::now() < deadline, "retired layout is still pinned");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    *tab.snapshot.lock().expect("snapshot") = Stored::Packed(packed);
    app.open(&id);
    let ed = app.editor().expect("restored editor");
    assert_eq!(ed.doc.as_ref(), doc.as_ref());
    assert_eq!(ed.selected.as_ref(), Some(&frame));
    assert_eq!(ed.page, page);
    assert_eq!(ed.pan, [40., 70.]);
    assert_eq!(ed.zoom, 0.75);
    assert!(ed.fitted && ed.rulers && !ed.left_open);
    assert_eq!(ed.comment_draft.text, "In progress");
    assert_eq!(ed.name_edit.as_ref().expect("name").text, "Pending name");
    assert_eq!(ed.inspection.declared["width"], "320px");
    assert_eq!(ed.displayed_rect(&frame).expect("box")[2], 320.);
    app.with_editor(|ed, db| {
        ed.undo(db);
        assert!(ed.doc.element(&frame).is_none());
        ed.redo(db);
        assert!(ed.doc.element(&frame).is_some());
    });
}

#[test]
fn an_agent_edit_to_an_inactive_tab_is_seen_and_undone_when_it_returns() {
    let dir = tempfile::tempdir().expect("catalog");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    app.create_named("Original");
    app.with_editor(|ed, db| {
        ed.add_frame(db, 320., 180., "First");
        let target = ed.selected.clone().expect("frame");
        ed.patch_styles(
            db,
            &target,
            [("width".to_owned(), Some("334px".into()))].into(),
            "Resize",
        );
    });
    let ed = app.editor().expect("editor");
    let (id, frame, revision) = (ed.design.id.clone(), ed.selected.clone().expect("frame"), ed.revision());
    move_away(&mut app);
    let other = Db::open_worker(&path).expect("another connection");
    other.rename(&id, "External name").expect("rename");
    let tx = Transaction::new(
        "External resize",
        vec![Operation::NodePatch {
            id: frame.clone(),
            patch: NodePatch::Element {
                tag: None,
                attributes: Default::default(),
                styles: [("width".to_owned(), Some("410px".into()))].into(),
            },
        }],
    );
    other.apply(&id, revision, &tx, "agent").expect("change");
    let mut changed = false;
    assert!(refresh(&mut app.inactive, &other, sheet_db::now_ms(), &mut changed));
    assert!(changed);
    assert_eq!(app.inactive[&id].design.name, "External name");
    app.open(&id);
    app.with_editor(|ed, db| {
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.doc.name, "External name");
        assert_eq!(ed.displayed_rect(&frame).expect("updated frame")[2], 410.);
        ed.undo(db);
        assert_eq!(ed.doc.element(&frame).expect("frame").styles["width"], "334px", "the agent's edit undoes");
    });
}

#[test]
fn unfinished_text_and_play_are_not_evicted_and_inactive_scratch_tabs_close_normally() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let draft = app.editor().expect("draft").design.id.clone();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<p>before</p>"));
        let text = ed
            .doc
            .nodes
            .values()
            .find(|node| matches!(node, Node::Text(_)))
            .expect("text")
            .id()
            .to_owned();
        assert!(ed.begin_canvas_text(&text));
        ed.canvas_text.as_mut().expect("editing").edit = rune::TextEdit::new("typed");
    });
    app.create();
    let scratch = app.editor().expect("empty").design.id.clone();
    app.create();
    let playing = app.editor().expect("playing").design.id.clone();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 320., 180., "Play");
        ed.start_prototype(ed.selected.clone().expect("frame"), 0.);
        assert!(ed.prototype.is_some());
    });
    move_away(&mut app);
    assert!(
        app.background
            .iter()
            .any(|e| e.design.id == draft && e.canvas_text.is_some())
    );
    assert!(
        app.background
            .iter()
            .any(|e| e.design.id == playing && e.prototype.is_some())
    );
    assert!(app.inactive.contains_key(&scratch));
    app.close_tab(&scratch);
    assert!(!app.inactive.contains_key(&scratch) && !app.tab_order.contains(&scratch));
    app.close_tab(&draft);
    let db = app.db.as_ref().expect("db");
    assert!(db.get(&scratch).expect("archived").summary.archived_at.is_some());
    assert!(
        db.get(&draft)
            .expect("saved")
            .document
            .nodes
            .values()
            .any(|n| matches!(n, Node::Text(t) if t.text == "typed"))
    );
}

#[test]
fn a_packed_tab_keeps_current_export_previews_and_leaves_old_ones_out_of_date() {
    use crate::panels::{CodePreview, ExportPreview, ImagesShown};
    for (stale, renamed) in [(false, false), (true, false), (false, true)] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Work");
        let id = app.editor().expect("work").design.id.clone();
        app.with_editor(|ed, db| {
            ed.add_frame(db, 320., 180., "First");
            ed.export_format = crate::editor::ExportFormat::Png;
            ed.export_preview = Some(ExportPreview {
                doc: Arc::downgrade(&ed.doc),
                scope: ed.export_scope(crate::export::Source::Panel),
                svg: None,
                pixels: rune::Pixels::from_rgba(1, 1, vec![255; 4]),
                images: ImagesShown::All,
            });
            ed.export_code_preview = Some(CodePreview::blank(ed));
            assert!(ed.export_preview.as_ref().expect("image").current(ed));
            if stale {
                ed.add_frame(db, 100., 100., "Second");
            }
        });
        let packed = Stored::pack(&app.editor().expect("work").doc).expect("round trip");
        move_away(&mut app);
        let tab = app.inactive.get_mut(&id).expect("moved to inactive tabs");
        *tab.snapshot.lock().expect("snapshot") = Stored::Packed(packed);
        if renamed {
            tab.design.name = "Renamed".into();
        }
        app.open(&id);
        let ed = app.editor().expect("restored editor");
        let shown = !stale && !renamed;
        assert_eq!(ed.export_preview.as_ref().expect("image").shows(&ed.doc), shown);
        assert_eq!(ed.export_code_preview.as_ref().expect("code").shows(&ed.doc), shown);
        assert_eq!(ed.export_preview.as_ref().expect("image").current(ed), shown);
    }
}

#[test]
fn a_loading_export_preview_is_redrawn_when_its_image_arrived_while_the_tab_was_parked() {
    use crate::panels::{ExportPreview, ImagesShown};
    const SRC: &str = "https://example.com/photo.png";
    let mut app = App::init_at(":memory:".into(), true);
    app.images = sheet_render::Images::supplied(|_| {});
    app.create_named("Work");
    let id = app.editor().expect("work").design.id.clone();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 320., 180., "First");
        assert!(ed.paste_html(db, &format!("<img src='{SRC}' style='width:16px;height:16px'>")));
        ed.export_format = crate::editor::ExportFormat::Png;
        ed.export_preview = Some(ExportPreview {
            doc: Arc::downgrade(&ed.doc),
            scope: ed.export_scope(crate::export::Source::Panel),
            svg: None,
            pixels: rune::Pixels::from_rgba(1, 1, vec![255; 4]),
            images: ImagesShown::Loading,
        });
        // The layout and any canvas or preview paint ask for the picture.
        let _ = ed.images.preview().get(SRC);
    });
    move_away(&mut app);
    assert!(app.inactive.contains_key(&id));
    let before = app.images.generation();
    app.images.supply(SRC, Some((rune::Pixels::from_rgba(1, 1, vec![255, 0, 0, 255]), (1., 1.))));
    assert!(app.images.generation() > before, "the picture arrived");
    app.open(&id);
    crate::poll(&mut app, 1., &mut rune::Tx { clock: 1., ..Default::default() });
    let preview = app.editor().expect("restored editor").export_preview.as_ref().expect("preview");
    assert_eq!(preview.images, ImagesShown::All);
}
