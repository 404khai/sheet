use super::*;
use crate::App;
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use sheet_css::style::{FlexDirection, Position};
use sheet_model::{Operation, html::Target};

fn scene(html: &str) -> App {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        let plan = ed.doc.import_html(html, Target::Append { parent: None }).expect("plan");
        ed.transact(db, Transaction::new("Fixture", plan.operations));
        ed.select(plan.roots.last().cloned());
        for id in plan.roots.iter().rev().skip(1) {
            ed.select_pointer(id.clone(), true);
        }
    });
    app
}

fn rect(ed: &Editor, id: &str) -> [f32; 4] {
    ed.layout.boxes[ed.layout.by_node[id]].rect
}

#[test]
fn shift_a_previews_a_fitted_studio_lockup_and_commits_only_on_acceptance() {
    let mut app = scene("<div style='position:absolute;left:-224px;top:-138.5px;width:56px;height:56px;border-radius:28px'></div>");
    let (mut circle, mut text) = (String::new(), String::new());
    app.with_editor(|ed, db| {
        let shape = ed.selected.clone().expect("shape");
        ed.preview_wrap();
        ed.apply_layout_preview(db);
        circle = ed.selected.clone().expect("circle wrapper");
        assert_ne!(circle, shape, "{:?}", ed.status);
        assert_eq!(ed.index.children(&circle), &[shape]);
        assert_eq!(ed.style("gap"), Some("0px"));
        assert_eq!(ed.style("width"), Some("fit-content"));
        let html = "<div style='position:absolute;left:-142px;top:-138.5px;width:332px;height:96px'>Radio <span style='color:var(--signal,#2248e8)'>Hall</span></div>";
        let plan = ed.doc.import_html(html, Target::Append { parent: None }).expect("text");
        text = plan.roots[0].clone();
        ed.transact(db, Transaction::new("Title", plan.operations));
        ed.select(Some(text.clone()));
        ed.select_pointer(circle.clone(), true);
    });
    let mut rt = Runtime::new(app, crate::view, (1415., 923.), Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    let ed = rt.state.editor().expect("editor");
    let before = ed.doc.clone();
    let (a, b) = (rect(ed, &circle), rect(ed, &text));
    let revision = ed.revision();
    let shortcut = || KeyEvent { key: Key::Text("A".into()), mods: Mods { shift: true, ..Default::default() } };
    rt.key(shortcut());
    rt.frame(0.1);
    assert!(rt.find("layout-preview/apply").is_some(), "{:?}", rt.state.editor().expect("editor").status);
    assert_eq!(rt.state.editor().expect("editor").doc, before);
    rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
    rt.frame(0.4);
    let ed = rt.state.editor().expect("editor");
    assert!(ed.layout_preview.is_none());
    assert_eq!(ed.revision(), revision);
    assert_eq!(ed.ordered_selection(), [circle.clone(), text.clone()]);
    rt.key(shortcut());
    rt.frame(0.7);
    rt.click("layout-preview/apply");
    rt.frame(1.);
    rt.state.with_editor(|ed, db| {
        let wrapper = ed.selected.clone().expect("accepted");
        assert_eq!(ed.revision(), revision + 1, "{:?}", ed.status);
        assert_eq!(ed.index.children(&wrapper), &[circle.clone(), text.clone()]);
        assert_eq!(ed.style("top"), Some("-138.5px"));
        assert_eq!(ed.style("gap"), Some("26px"));
        assert_eq!(ed.style("align-items"), Some("flex-start"));
        assert_eq!(ed.style("height"), Some("fit-content"));
        assert_eq!(rect(ed, &wrapper), [a[0], a[1], a[2] + 26. + b[2], 96.]);
        assert_eq!((rect(ed, &circle), rect(ed, &text)), (a, b));
        assert_eq!(ed.styled.nodes[ed.styled.by_id[&circle]].style.position, Position::Relative);
        for id in ed.doc.descendants(&ed.index, &text) {
            assert_eq!(before.nodes.get(&id), ed.doc.nodes.get(&id));
        }
        ed.undo(db);
        assert_eq!(ed.doc.roots, before.roots);
        assert_eq!(ed.doc.nodes, before.nodes);
        ed.redo(db);
        assert_eq!(ed.index.children(&wrapper), &[circle.clone(), text.clone()]);
        assert_eq!((rect(ed, &circle), rect(ed, &text)), (a, b));
        ed.select(Some(text.clone()));
        ed.set_style(db, "width", Some("360px".into()));
        assert_eq!(rect(ed, &wrapper)[2], a[2] + 26. + 360.);
    });
}

#[test]
fn a_free_board_keeps_fractional_local_offsets_and_unselected_layers() {
    let mut app = scene("<div style='position:absolute;left:-258px;top:-182px;width:515px;height:326px'><div style='position:absolute;left:34px;top:43.5px;width:56px;height:56px'></div><div style='position:absolute;left:116px;top:43.5px;width:332px;height:96px'></div><div style='position:absolute;left:34px;top:270px;width:300px;height:24px'></div></div>");
    app.with_editor(|ed, db| {
        let board = ed.selected.clone().expect("board");
        let ids = ed.index.children(&board).to_vec();
        let before: Vec<_> = ids.iter().map(|id| rect(ed, id)).collect();
        ed.select(Some(ids[1].clone()));
        ed.select_pointer(ids[0].clone(), true);
        ed.preview_wrap();
        ed.apply_layout_preview(db);
        assert_eq!(ed.style("left"), Some("34px"), "{:?}", ed.status);
        assert_eq!(ed.style("top"), Some("43.5px"));
        let frame = ed.selected.clone().expect("frame");
        assert_eq!(ed.index.children(&board), &[frame, ids[2].clone()]);
        assert_eq!(ids.iter().map(|id| rect(ed, id)).collect::<Vec<_>>(), before);
    });
}

#[test]
fn visual_order_is_inferred_without_reordering_the_document() {
    let mut app = scene("<div style='position:absolute;left:40px;top:100px;width:20px;height:30px'></div><div style='position:absolute;left:30px;top:20px;width:40px;height:68px'></div>");
    app.with_editor(|ed, db| {
        let ids = ed.ordered_selection();
        ed.preview_wrap();
        ed.apply_layout_preview(db);
        let wrapper = ed.selected.as_deref().expect("wrapper");
        assert_eq!(ed.index.children(wrapper), &ids, "{:?}", ed.status);
        assert_eq!(ed.target_style().expect("flow").flex_direction, FlexDirection::ColumnReverse);
        assert_eq!(ed.style("align-items"), Some("center"));
        assert_eq!(ed.style("gap"), Some("12px"));
        assert_eq!(rect(ed, wrapper), [30., 20., 40., 110.]);
    });
}

#[test]
fn css_positioned_siblings_keep_their_size_bindings_and_reflow_after_wrap() {
    let mut app = scene("<style>:root{--size:40px}.tile{top:60px;width:var(--size);height:32px}.a{left:80px}.b{left:130px}</style><div class='tile a' style='position:absolute'></div><div class='tile b' style='position:absolute'></div>");
    app.with_editor(|ed, db| {
        let ids = ed.ordered_selection();
        ed.preview_wrap();
        ed.apply_layout_preview(db);
        let wrapper = ed.selected.clone().expect("wrapper");
        assert_eq!(rect(ed, &wrapper), [80., 60., 90., 32.], "{:?}", ed.status);
        ed.set_style(db, "--size", Some("48px".into()));
        assert_eq!(rect(ed, &wrapper), [80., 60., 106., 32.]);
        assert_eq!(rect(ed, &ids[1]), [138., 60., 48., 32.]);
    });
}

#[test]
fn wrapping_never_crosses_the_boundary_of_a_component() {
    let mut app = scene("<div style='width:120px;height:40px;display:flex'><div style='width:24px;height:24px'></div></div>");
    app.with_editor(|ed, db| {
        ed.define_component(db);
        let root = ed.selected.clone().expect("instance");
        let child = ed.index.children(&root)[0].clone();
        let revision = ed.revision();
        for id in [root, child] {
            ed.select(Some(id));
            ed.preview_wrap();
            assert!(ed.layout_preview.is_none());
            ed.apply_layout_preview(db);
            assert_eq!(ed.revision(), revision);
        }
    });
}

#[test]
fn schedule_siblings_keep_their_space_in_parent_flow() {
    let mut app = scene("<div style='display:flex;align-items:center;justify-content:space-between;width:576px;height:40px'><div style='width:92px;height:20px'>Date</div><div style='width:96px;height:20px'>Time</div><div style='width:84px;height:20px'>Venue</div></div>");
    app.with_editor(|ed, db| {
        let parent = ed.selected.clone().expect("schedule");
        let ids = ed.index.children(&parent).to_vec();
        let before: Vec<_> = ids.iter().map(|id| rect(ed, id)).collect();
        ed.select(Some(ids[2].clone()));
        ed.select_pointer(ids[1].clone(), true);
        ed.preview_wrap();
        ed.apply_layout_preview(db);
        let wrapper = ed.selected.as_deref().expect("wrapper");
        assert_eq!(ed.index.children(wrapper), &ids[1..], "{:?}", ed.status);
        assert_eq!(ed.index.children(&parent).len(), 2);
        assert_eq!(ids.iter().map(|id| rect(ed, id)).collect::<Vec<_>>(), before);
    });
}

#[test]
fn irregular_geometry_and_unsafe_reparenting_never_commit() {
    let a = "<div style='position:absolute;left:0;top:0;width:20px;height:20px'></div>";
    let b = "<div style='position:absolute;left:32px;top:0;width:20px;height:20px'></div>";
    for html in [
        format!("{a}{a}"),
        format!("{a}{b}<div style='position:absolute;left:80px;top:0;width:20px;height:20px'></div>"),
        format!("{a}<div style='position:absolute;left:30px;top:0;width:20px;height:20px;transform:rotate(10deg)'></div>"),
        format!("{a}<div style='position:static;width:20px;height:20px'></div>"),
        format!("<style>:root > .blue{{background:blue}}</style>{}{b}", a.replace("<div ", "<div class='blue' ")),
    ] {
        let mut app = scene(&html);
        app.with_editor(|ed, db| {
            let revision = ed.revision();
            let selection = ed.ordered_selection();
            ed.preview_wrap();
            assert!(ed.layout_preview.is_none(), "{html}");
            assert!(ed.status.is_some());
            ed.apply_layout_preview(db);
            assert_eq!(ed.revision(), revision);
            assert_eq!(ed.ordered_selection(), selection);
        });
    }
    let mut app = scene(&format!("{a}<div>{b}</div>"));
    app.with_editor(|ed, _| {
        let child = ed.index.children(&ed.doc.roots[1])[0].clone();
        ed.select(Some(ed.doc.roots[0].clone()));
        ed.additional_selection.push(child);
        ed.preview_wrap();
        assert!(ed.status.as_deref().is_some_and(|msg| msg.contains("same parent")));
        assert!(ed.layout_preview.is_none());
    });
}

#[test]
fn fixed_spacing_review_discloses_a_cross_axis_change() {
    let mut app = scene("<div style='display:flex;justify-content:space-between;align-items:center;width:576px;height:144px'><div style='width:298px;height:96px'></div><div style='width:144px;height:144px'></div></div>");
    app.with_editor(|ed, db| {
        ed.align_layout(db, "flex-start", Some("center"));
        let preview = ed.layout_preview.take().expect("preview");
        assert!(!preview.summary.contains("align items") && !preview.detail.contains("Cross-axis"), "{}", preview.summary);
        ed.align_layout(db, "flex-start", Some("flex-end"));
        let preview = ed.layout_preview.take().expect("preview");
        assert!(preview.summary.contains("align items “flex end”"), "{}", preview.summary);
        assert!(preview.detail.contains("from “center” to “flex end”"), "{}", preview.detail);
    });
}

#[test]
fn a_rule_that_paints_the_new_wrapper_blocks_the_wrap() {
    let tile = "<div class='tile' style='position:absolute;top:0;width:20px;height:20px;left:";
    for rule in ["box-shadow:0 0 8px red", "filter:drop-shadow(0 0 4px red)", "backdrop-filter:blur(4px)"] {
        let html = format!("<style>div:not(.tile){{{rule}}}</style>{tile}0'></div>{tile}32px'></div>");
        let mut app = scene(&html);
        app.with_editor(|ed, _| {
            ed.preview_wrap();
            assert!(ed.layout_preview.is_none(), "{rule}");
            assert!(ed.status.as_deref().is_some_and(|msg| msg.contains("CSS rule")), "{rule}: {:?}", ed.status);
        });
    }
}

#[test]
fn a_stale_layout_preview_cannot_wrap_an_agents_newer_document() {
    let mut app = scene("<div style='position:absolute;left:50px;top:70px;width:56px;height:56px'></div>");
    app.with_editor(|ed, db| {
        ed.preview_wrap();
        assert!(ed.layout_preview.is_some());
        let tx = Transaction::new("Agent", vec![Operation::PageSetName { name: Some("Updated".into()) }]);
        db.apply(&ed.design.id, ed.revision(), &tx, "agent").expect("external");
        ed.apply_layout_preview(db);
        assert_eq!(ed.doc.metadata.page_one_name.as_deref(), Some("Updated"));
        assert_eq!(ed.doc.nodes.len(), 1);
    });
}
