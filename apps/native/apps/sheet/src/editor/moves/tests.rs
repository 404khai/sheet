use crate::App;
use rune::{Env, Mods, PhysicalInput, Runtime};
use sheet_model::NodeId;

fn canvas(build: impl FnOnce(&mut crate::editor::Editor, &sheet_db::Db)) -> Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        build(ed, db);
        ed.fitted = true;
        ed.set_camera([60., 60.], 1.);
        ed.select(None);
    });
    let mut rt = Runtime::new(app, crate::view, (1440., 900.), Env::default());
    rt.frame(0.);
    rt.frame(0.001);
    rt
}

fn rect(rt: &Runtime<App>, id: &str) -> [f32; 4] {
    let ed = rt.state.editor().expect("editor");
    ed.layout.boxes[ed.layout.by_node[id]].rect
}

fn centre(rt: &Runtime<App>, id: &str) -> [f32; 2] {
    let [x, y, w, h] = rect(rt, id);
    let ed = rt.state.editor().expect("editor");
    [ed.viewport[0] + ed.pan[0] + x + w / 2., ed.viewport[1] + ed.pan[1] + y + h / 2.]
}

fn select(rt: &mut Runtime<App>, ids: &[NodeId]) {
    rt.update(|s, _| {
        let ed = s.editor_mut().expect("editor");
        ed.select(None);
        for id in ids {
            ed.select_pointer(id.clone(), true);
        }
    });
    rt.frame(0.01);
}

fn selection(rt: &Runtime<App>) -> Vec<NodeId> {
    rt.state.editor().expect("editor").selection().cloned().collect()
}

fn drag(rt: &mut Runtime<App>, id: &str, by: [f32; 2], mods: Mods) {
    let [x, y] = centre(rt, id);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.pointer_move(x + by[0] / 2., y + by[1] / 2.);
    rt.frame(0.1);
    rt.pointer_move(x + by[0], y + by[1]);
    rt.frame(0.2);
    rt.pointer_up(x + by[0], y + by[1]);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.3);
}

const FREE: Mods = Mods { cmd: true, shift: false, alt: false, ctrl: false, logo: false };

fn rects(ed: &mut crate::editor::Editor, db: &sheet_db::Db) {
    ed.add_rect(db, [60., 40., 100., 80.]);
    ed.add_rect(db, [300., 200., 120., 60.]);
    ed.add_rect(db, [40., 400., 90., 50.]);
}

fn screen(rt: &Runtime<App>, [x, y]: [f32; 2]) -> [f32; 2] {
    let ed = rt.state.editor().expect("editor");
    [ed.viewport[0] + ed.pan[0] + x * ed.zoom, ed.viewport[1] + ed.pan[1] + y * ed.zoom]
}

fn sweep(rt: &mut Runtime<App>, from: [f32; 2], to: [f32; 2], mods: Mods) {
    let [x, y] = screen(rt, from);
    let [u, v] = screen(rt, to);
    rt.physical_input(PhysicalInput::Modifiers(mods));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert!(!rt.state.editor().expect("editor").gesture.is_idle(), "canvas missed the press at ({x}, {y})");
    rt.pointer_move(u, v);
    rt.frame(0.016);
    rt.pointer_up(u, v);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.frame(0.016);
}

#[test]
fn marquee_previews_in_both_directions_and_escape_preserves_the_selection() {
    let mut rt = canvas(rects);
    let ids = rt.state.editor().expect("editor").doc.roots.clone();
    // Both corners must be clear of the macOS window controls when reversing the drag.
    rt.update(|s, _| s.editor_mut().expect("editor").set_camera([160., 160.], 0.5));
    select(&mut rt, &ids[2..]);
    let before = rt.state.editor().expect("editor").revision();
    let [x, y] = screen(&rt, [450., 300.]);
    let [u, v] = screen(&rt, [30., 10.]);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x - 1., y - 1.);
    rt.frame(0.016);
    assert!(rt.presented("canvas/marquee").is_none());
    rt.pointer_move(u, v);
    rt.frame(0.016);
    assert_eq!(rt.presented("canvas/marquee").expect("preview").0, [u, v, x - u, y - v]);
    assert_eq!(selection(&rt), ids[2..]);
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: Mods::NONE });
    rt.frame(0.016);
    assert!(rt.state.editor().expect("editor").gesture.is_idle());
    assert!(rt.presented("canvas/marquee").is_none());
    assert_eq!(selection(&rt), ids[2..]);
    sweep(&mut rt, [450., 300.], [30., 10.], Mods::NONE);
    assert_eq!(selection(&rt), ids[..2]);
    sweep(&mut rt, [30., 10.], [380., 270.], Mods::NONE);
    assert_eq!(selection(&rt), ids[..1], "the second layer only partially overlaps");
    sweep(&mut rt, [200., 100.], [240., 140.], Mods::SHIFT);
    assert_eq!(selection(&rt), ids[..1]);
    sweep(&mut rt, [200., 100.], [240., 140.], Mods::NONE);
    assert!(selection(&rt).is_empty());
    assert_eq!(rt.state.editor().expect("editor").revision(), before);
}

#[test]
fn frame_marquee_adds_whole_siblings_and_they_move_in_one_undo_step() {
    let mut rt = canvas(|ed, db| {
        let html = "<main style='position:absolute;left:40px;top:40px;width:400px;height:300px'>
            <div style='position:absolute;left:40px;top:40px;width:40px;height:40px'></div>
            <div style='position:absolute;left:120px;top:40px;width:100px;height:40px'>Lake path</div>
            <div style='position:absolute;left:40px;top:120px;width:40px;height:40px'></div>
        </main>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("fixture");
        ed.transact(db, sheet_model::Transaction::new("Frame", plan.operations));
    });
    let (frame, ids) = kids(&rt);
    let before = rt.state.editor().expect("editor").revision();
    sweep(&mut rt, [60., 60.], [61., 61.], Mods::NONE);
    assert_eq!(selection(&rt), std::slice::from_ref(&frame));
    sweep(&mut rt, [60., 60.], [280., 140.], Mods::NONE);
    assert_eq!(selection(&rt), ids[..2]);
    sweep(&mut rt, [140., 220.], [60., 60.], Mods::SHIFT);
    assert_eq!(selection(&rt), ids, "the first layer stays selected exactly once");
    assert_eq!(rt.state.editor().expect("editor").revision(), before);
    drag(&mut rt, &ids[1], [27., 12.], FREE);
    assert_eq!(rect(&rt, &frame), [40., 40., 400., 300.]);
    assert_eq!(rect(&rt, &ids[0])[..2], [107., 92.]);
    assert_eq!(rect(&rt, &ids[1])[..2], [187., 92.]);
    assert_eq!(rect(&rt, &ids[2])[..2], [107., 172.]);
    assert_eq!(rt.state.editor().expect("editor").revision(), before + 1);
    rt.state.with_editor(|ed, db| ed.undo(db));
    assert_eq!(rect(&rt, &ids[0])[..2], [80., 80.]);
    assert_eq!(rect(&rt, &ids[2])[..2], [80., 160.]);
}

#[test]
fn nested_frame_marquee_selects_its_children_and_clicks_still_drill_down() {
    let mut rt = canvas(|ed, db| {
        let html = "<main style='position:absolute;left:40px;top:40px;width:460px;height:340px'>
            <section style='position:absolute;left:40px;top:40px;width:320px;height:220px;overflow:hidden'>
                <div style='position:absolute;left:40px;top:40px;width:30px;height:30px'></div>
                <div style='position:absolute;left:120px;top:40px;width:90px;height:30px'>Label</div>
            </section>
        </main><div style='position:absolute;left:560px;top:40px;width:80px;height:80px'></div>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("fixture");
        ed.transact(db, sheet_model::Transaction::new("Nested frame", plan.operations));
    });
    let ed = rt.state.editor().expect("editor");
    let roots = ed.doc.roots.clone();
    let frame = ed.index.children(&roots[0])[0].clone();
    let children = ed.index.children(&frame).to_vec();
    let before = ed.revision();
    sweep(&mut rt, [100., 100.], [101., 101.], Mods::NONE);
    assert_eq!(selection(&rt), roots[..1]);
    sweep(&mut rt, [110., 100.], [110., 100.], Mods::NONE);
    assert_eq!(selection(&rt), std::slice::from_ref(&frame));
    select(&mut rt, &[]);
    sweep(&mut rt, [100., 100.], [175., 165.], Mods::NONE);
    assert_eq!(selection(&rt), children[..1]);
    sweep(&mut rt, [320., 190.], [160., 100.], Mods::SHIFT);
    assert_eq!(selection(&rt), children);
    assert_eq!(rt.state.editor().expect("editor").revision(), before);

    // Shift-click stays at the selected ancestor's level, and the next
    // drag through the nested frame moves both selected roots.
    select(&mut rt, &roots[..1]);
    sweep(&mut rt, [580., 60.], [580., 60.], Mods::SHIFT);
    assert_eq!(selection(&rt), roots);
    sweep(&mut rt, [100., 100.], [100., 100.], Mods::SHIFT);
    assert_eq!(selection(&rt), roots[1..]);
    select(&mut rt, &roots);
    sweep(&mut rt, [100., 100.], [127., 129.], Mods::NONE);
    assert_eq!(selection(&rt), roots);
    assert_eq!(rect(&rt, &roots[0])[..2], [67., 69.]);
    assert_eq!(rect(&rt, &roots[1])[..2], [587., 69.]);
}

#[test]
fn marquee_excludes_unclipped_layers_flattened_to_diagonal_lines() {
    let mut rt = canvas(|ed, db| {
        let html = "<div style='position:absolute;left:100px;top:100px;width:60px;height:40px;transform:rotate(45deg) scale(1,0)'></div>
            <div style='position:absolute;left:240px;top:100px;width:60px;height:40px;transform:rotate(45deg) scale(1,2)'></div>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("fixture");
        ed.transact(db, sheet_model::Transaction::new("Rotated layers", plan.operations));
    });
    let ids = rt.state.editor().expect("editor").doc.roots.clone();
    sweep(&mut rt, [40., 40.], [420., 250.], Mods::NONE);
    assert_eq!(selection(&rt), ids[1..]);
}

#[test]
fn marquee_excludes_layers_flattened_by_the_page_transform() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        let page = ed.page.clone().expect("page");
        ed.add_rect(db, [100., 100., 60., 40.]);
        ed.patch_styles(db, &page, [("transform".into(), Some("rotate(45deg) scale(1,0)".into()))].into(), "Flatten page");
        ed.select_marquee(None, [-4000., -4000., 8000., 8000.], false);
        assert!(ed.selected.is_none());
    });
}

#[test]
fn marquee_on_an_added_page_skips_hidden_and_locked_layers() {
    let mut rt = canvas(|ed, db| {
        ed.add_rect(db, [50., 50., 30., 30.]);
        ed.add_page(db);
        rects(ed, db);
        let ids = ed.index.children(ed.page.as_deref().expect("page")).to_vec();
        ed.toggle_layer_state(db, &ids[1], true);
        ed.toggle_layer_state(db, &ids[2], false);
    });
    let ed = rt.state.editor().expect("editor");
    let first = ed.index.children(ed.page.as_deref().expect("page"))[0].clone();
    sweep(&mut rt, [10., 10.], [470., 500.], Mods::NONE);
    assert_eq!(selection(&rt), [first]);
}

#[test]
fn frame_marquee_stays_in_scope_and_ctrl_still_moves_the_frame() {
    let mut rt = canvas(|ed, db| {
        let html = "<main style='position:absolute;left:40px;top:40px;width:200px;height:200px;overflow:hidden'>
            <div style='position:absolute;left:40px;top:40px;width:40px;height:40px'></div>
            <div style='position:absolute;left:240px;top:40px;width:40px;height:40px'></div>
        </main><div style='position:absolute;left:380px;top:80px;width:40px;height:40px'></div>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("fixture");
        ed.transact(db, sheet_model::Transaction::new("Frame", plan.operations));
    });
    let (frame, ids) = kids(&rt);
    sweep(&mut rt, [60., 60.], [460., 240.], Mods::NONE);
    assert_eq!(selection(&rt), ids[..1], "exclude clipped children and other frames");
    sweep(&mut rt, [60., 60.], [90., 80.], Mods::CTRL);
    assert_eq!(rect(&rt, &frame), [70., 60., 200., 200.]);
}

#[test]
fn marquee_checks_overflow_before_rotating_the_frame() {
    let mut rt = canvas(|ed, db| {
        let html = "<main style='position:absolute;left:100px;top:100px;width:200px;height:200px;overflow:hidden;transform:rotate(45deg)'>
            <div style='position:absolute;left:210px;top:80px;width:20px;height:20px'></div>
            <div style='position:absolute;left:210px;top:80px;width:20px;height:20px;transform:translateX(-70px)'></div>
            <div style='position:absolute;left:199px;top:199px;width:20px;height:20px;transform:rotate(45deg)'></div>
        </main>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("fixture");
        ed.transact(db, sheet_model::Transaction::new("Rotated frame", plan.operations));
    });
    let (_, ids) = kids(&rt);
    sweep(&mut rt, [200., 73.], [330., 310.], Mods::NONE);
    assert_eq!(selection(&rt), ids[1..2], "only the translated child reaches the frame");
    // The rotated third child's bounds cross the corner, but its edges miss it.
    sweep(&mut rt, [170., 110.], [350., 390.], Mods::NONE);
    assert_eq!(selection(&rt), ids[1..2]);
}

#[test]
fn marquee_keeps_a_visible_child_at_a_tiny_scale() {
    let mut rt = canvas(|ed, db| {
        let html = "<main style='position:absolute;left:40px;top:40px;width:200px;height:200px;overflow:hidden'>
            <div style='position:absolute;left:50px;top:50px;width:10000px;height:10000px;transform-origin:0 0;transform:scale(0.0003)'></div>
        </main>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("fixture");
        ed.transact(db, sheet_model::Transaction::new("Scaled layer", plan.operations));
    });
    let (_, ids) = kids(&rt);
    sweep(&mut rt, [60., 60.], [120., 120.], Mods::NONE);
    assert_eq!(selection(&rt), ids, "the 3 × 3 projected box is inside the frame");
}

#[test]
fn marquee_excludes_layers_inside_a_transparent_frame_or_page() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        let page = ed.page.clone().expect("page");
        ed.add_rect(db, [40., 40., 200., 200.]);
        let frame = ed.selected.clone().expect("frame");
        ed.add_rect(db, [80., 80., 20., 20.]);
        let child = ed.selected.clone().expect("child");
        let area = [0., 0., 300., 300.];
        ed.select_marquee(Some(&frame), area, false);
        assert_eq!(ed.selected.as_ref(), Some(&child));
        for id in [&frame, &page] {
            ed.patch_styles(db, id, [("opacity".into(), Some("0".into()))].into(), "Transparent");
            ed.select_marquee(Some(&frame), area, false);
            assert!(ed.selected.is_none(), "hidden by {id}");
            ed.select_marquee(None, area, false);
            assert!(ed.selected.is_none(), "no visible frames");
            ed.undo(db);
        }
    });
}

#[test]
fn marquee_respects_rounded_clips_and_keeps_partially_visible_children() {
    let mut rt = canvas(|ed, db| {
        let html = "<main style='position:absolute;left:40px;top:40px;width:200px;height:200px;overflow:hidden;border-radius:50%'>
            <div style='position:absolute;left:1px;top:1px;width:10px;height:10px'></div>
            <div style='position:absolute;left:26px;top:26px;width:10px;height:10px'></div>
            <div style='position:absolute;left:40px;top:2px;width:120px;height:5px'></div>
        </main>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("fixture");
        ed.transact(db, sheet_model::Transaction::new("Round frame", plan.operations));
    });
    let (_, ids) = kids(&rt);
    sweep(&mut rt, [210., 100.], [40., 40.], Mods::NONE);
    assert_eq!(selection(&rt), ids[1..], "the strip crosses the circle even with all four corners outside");
}

#[test]
fn marquee_uses_the_inner_radius_even_when_the_opposite_border_is_wide() {
    let mut rt = canvas(|ed, db| {
        let html = "<main style='position:absolute;left:40px;top:40px;box-sizing:border-box;width:200px;height:200px;overflow:hidden;border-right:160px solid black;border-top-left-radius:200px'>
            <div style='position:absolute;left:5px;top:60px;width:10px;height:10px'></div>
            <div style='position:absolute;left:20px;top:150px;width:10px;height:10px'></div>
        </main>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("fixture");
        ed.transact(db, sheet_model::Transaction::new("Wide border", plan.operations));
    });
    let (frame, ids) = kids(&rt);
    assert_eq!(rect(&rt, &frame), [40., 40., 200., 200.]);
    sweep(&mut rt, [43., 235.], [78., 65.], Mods::NONE);
    assert_eq!(selection(&rt), ids[1..]);
}

fn bounded_frame(html: &str) -> (Runtime<App>, NodeId, Vec<NodeId>) {
    use sheet_model::frames::{PageSpec, page_node};
    let mut frame = String::new();
    let rt = canvas(|ed, db| {
        let node = page_node(PageSpec { name: "Small", order: 1., width: 200., height: 200., background: None, open: false });
        let page = node.id().to_owned();
        ed.transact(db, sheet_model::Transaction::new("Page", vec![sheet_model::Operation::NodeInsert { node }]));
        ed.set_page(Some(page));
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: ed.page.as_deref() }).expect("fixture");
        frame = plan.roots[0].clone();
        ed.transact(db, sheet_model::Transaction::new("Frame", plan.operations));
    });
    let children = rt.state.editor().expect("editor").index.children(&frame).to_vec();
    (rt, frame, children)
}

#[test]
fn marquee_applies_the_page_clip_after_the_frame_transform() {
    let (mut rt, frame, ids) = bounded_frame("<main style='position:absolute;left:0;top:0;width:400px;height:200px;overflow:hidden'>
        <div style='position:absolute;left:190px;top:80px;width:20px;height:20px'></div>
        <div style='position:absolute;left:250px;top:80px;width:20px;height:20px'></div>
    </main>");
    sweep(&mut rt, [20., 20.], [300., 120.], Mods::NONE);
    assert_eq!(selection(&rt), ids[..1], "the page shows part of the first layer");
    rt.state.with_editor(|ed, db| {
        ed.patch_styles(db, &frame, [("transform".into(), Some("translateX(-100px)".into()))].into(), "Move frame");
    });
    rt.frame(0.016);
    sweep(&mut rt, [20., 20.], [300., 120.], Mods::NONE);
    assert_eq!(selection(&rt), ids);
}

#[test]
fn marquee_requires_a_region_visible_through_both_clips() {
    let (mut rt, frame, ids) = bounded_frame("<main style='position:absolute;left:180px;top:0;width:200px;height:200px;overflow:hidden;border-radius:50%'>
        <div style='position:absolute;left:0;top:0;width:120px;height:10px'></div>
        <div style='position:absolute;left:0;top:80px;width:120px;height:10px'></div>
    </main>");
    // Both strips intersect each clip separately, but only the second
    // reaches the circle within the 20 pixels the page leaves visible.
    rt.state.editor_mut().expect("editor").select_marquee(Some(&frame), [0., 0., 400., 200.], false);
    assert_eq!(selection(&rt), ids[1..]);
}

#[test]
fn marquee_distinguishes_disjoint_and_overlapping_rounded_clips() {
    let (mut rt, frame, ids) = bounded_frame("<main style='position:absolute;left:150px;top:150px;width:200px;height:200px;overflow:hidden;border-radius:50%'>
        <div style='position:absolute;left:0;top:0;width:50px;height:50px'></div>
    </main>");
    rt.state.with_editor(|ed, db| {
        let page = ed.page.clone().expect("page");
        ed.patch_styles(db, &page, [("border-radius".into(), Some("50%".into()))].into(), "Round page");
        let area = [0., 0., 400., 400.];
        ed.select_marquee(Some(&frame), area, false);
        assert!(ed.selected.is_none(), "the two circles miss each other despite overlapping boxes");
        ed.patch_styles(db, &frame, [("transform".into(), Some("translate(-20px,-20px)".into()))].into(), "Move frame");
        ed.select_marquee(Some(&frame), area, false);
        assert!(ed.selection().eq(&ids), "part of the child is in both circles");
    });
}

#[test]
fn frame_marquee_on_a_translated_page_finds_distant_indexed_children() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        let page = ed.page.clone().expect("page");
        let others = "<div style='position:absolute;left:200px;top:40px;width:20px;height:20px'></div>".repeat(1023);
        let html = format!("<main style='position:absolute;left:4000px;top:100px;width:300px;height:200px'>
            <div style='position:absolute;left:20px;top:40px;width:20px;height:20px'></div>{others}</main>");
        let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: Some(&page) }).expect("fixture");
        let frame = &plan.roots[0];
        ed.transact(db, sheet_model::Transaction::new("Large frame", plan.operations));
        let first = ed.index.children(frame)[0].clone();
        assert!(ed.sibling_candidates(Some(frame), [110., 130., 150., 170.]).is_some());
        ed.patch_styles(db, &page, [("transform".into(), Some("translateX(-3900px)".into()))].into(), "Move page");
        ed.select_marquee(Some(frame), [110., 130., 40., 40.], false);
        assert!(ed.selection().eq([&first]));
    });
}

#[test]
fn z_drag_on_empty_canvas_still_zooms_without_selecting() {
    let mut rt = canvas(rects);
    rt.on_key = Some(crate::on_key);
    rt.key(rune::KeyEvent { key: rune::Key::Text("z".into()), mods: Mods::NONE });
    sweep(&mut rt, [20., 10.], [180., 140.], Mods::NONE);
    assert!(selection(&rt).is_empty());
    assert!(rt.state.editor().expect("editor").zoom > 1.);
}

#[test]
fn dragging_any_selected_layer_moves_them_all_in_one_undo_step() {
    let mut rt = canvas(rects);
    let ids = rt.state.editor().expect("editor").doc.roots.clone();
    // Held by the primary layer, then by the one added to it.
    for held in 0..2 {
        select(&mut rt, &ids[..2]);
        let before: Vec<_> = ids.iter().map(|id| rect(&rt, id)).collect();
        let revision = rt.state.editor().expect("editor").revision();
        drag(&mut rt, &ids[held], [37., 23.], FREE);
        for i in 0..3 {
            let [x, y, w, h] = before[i];
            let by = if i < 2 { [37., 23.] } else { [0., 0.] };
            assert_eq!(rect(&rt, &ids[i]), [x + by[0], y + by[1], w, h], "layer {i}, held {held}");
        }
        assert_eq!(selection(&rt), ids[..2]);
        assert_eq!(rt.state.editor().expect("editor").revision(), revision + 1);
        rt.state.with_editor(|ed, db| ed.undo(db));
        rt.frame(0.4);
        assert_eq!(ids.iter().map(|id| rect(&rt, id)).collect::<Vec<_>>(), before);
    }
}

#[test]
fn the_whole_selection_follows_the_pointer_before_release() {
    let mut rt = canvas(rects);
    let ids = rt.state.editor().expect("editor").doc.roots.clone();
    select(&mut rt, &ids[..2]);
    let shown = |rt: &Runtime<App>, id: &str| rt.elements().into_iter().filter(|e| e.path.contains("/camera/") && e.path.ends_with(id) && e.rect[2] > 0.).last().expect("painted").rect;
    let before: Vec<_> = ids.iter().map(|id| shown(&rt, id)).collect();
    let [x, y] = centre(&rt, &ids[1]);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.physical_input(PhysicalInput::Modifiers(FREE));
    rt.pointer_move(x + 37., y + 23.);
    rt.frame(0.1);
    assert_eq!(rt.state.editor().expect("editor").dragged(), [ids[1].clone(), ids[0].clone()]);
    for (i, by) in [[37., 23.], [37., 23.], [0., 0.]].into_iter().enumerate() {
        let now = shown(&rt, &ids[i]);
        assert_eq!([now[0] - before[i][0], now[1] - before[i][1]], by, "layer {i}");
    }
}

#[test]
fn a_selection_snaps_by_its_shared_bounds() {
    let mut rt = canvas(rects);
    let ids = rt.state.editor().expect("editor").doc.roots.clone();
    select(&mut rt, &ids[..2]);
    // The first layer's left edge, which bounds them both, stops 3 points short of the third's.
    drag(&mut rt, &ids[1], [-17., 11.], Mods::default());
    assert_eq!(rect(&rt, &ids[0])[0], 40.);
    assert_eq!(rect(&rt, &ids[1])[0], 280.);
}

#[test]
fn a_click_on_one_of_several_selected_layers_selects_it_alone() {
    let mut rt = canvas(rects);
    let ids = rt.state.editor().expect("editor").doc.roots.clone();
    select(&mut rt, &ids[..2]);
    let revision = rt.state.editor().expect("editor").revision();
    drag(&mut rt, &ids[1], [0., 0.], Mods::default());
    assert_eq!(selection(&rt), ids[1..2]);
    assert_eq!(rt.state.editor().expect("editor").revision(), revision);
}

fn stack(ed: &mut crate::editor::Editor, db: &sheet_db::Db) {
    let child = |style: &str| format!("<div style='width:100px;height:50px;background:#888;{style}'></div>");
    let children = child("").repeat(4) + &child("position:absolute;left:180px;top:300px");
    assert!(ed.paste_html(db, &format!("<main style='position:absolute;left:60px;top:40px;width:300px;height:400px'>{children}</main>")), "{:?}", ed.status);
}

#[test]
fn selected_flow_layers_reorder_together_and_keep_their_order() {
    let mut rt = canvas(stack);
    let ed = rt.state.editor().expect("editor");
    let frame = ed.doc.roots[0].clone();
    let kids = ed.index.children(&frame).to_vec();
    let order = |rt: &Runtime<App>| rt.state.editor().expect("editor").index.children(&frame).iter()
        .filter_map(|id| kids[..4].iter().position(|k| k == id)).collect::<Vec<_>>();
    // Selected last to first, with a free-positioned layer that can't join a reorder.
    select(&mut rt, &[kids[1].clone(), kids[0].clone(), kids[4].clone()]);
    let free = rect(&rt, &kids[4]);
    drag(&mut rt, &kids[0], [0., 115.], Mods::default());
    assert_eq!(order(&rt), [2, 0, 1, 3]);
    assert_eq!(rect(&rt, &kids[4]), free);
    let ed = rt.state.editor().expect("editor");
    assert!(ed.status.as_deref().is_some_and(|s| s.starts_with("1 selected layer stayed put")), "{:?}", ed.status);
    rt.state.with_editor(|ed, db| ed.undo(db));
    rt.frame(0.4);
    assert_eq!(order(&rt), [0, 1, 2, 3]);
}

fn kids(rt: &Runtime<App>) -> (NodeId, Vec<NodeId>) {
    let ed = rt.state.editor().expect("editor");
    let frame = ed.doc.roots[0].clone();
    let kids = ed.index.children(&frame).to_vec();
    (frame, kids)
}

#[test]
fn every_child_of_a_container_can_be_dragged_inside_it() {
    let mut rt = canvas(|ed, db| {
        let child = "<div style='width:100px;height:50px'></div>".repeat(2);
        assert!(ed.paste_html(db, &format!("<main style='position:absolute;left:60px;top:40px;width:300px;height:400px'><section style='height:300px'>{child}</section></main>")));
    });
    let (frame, _) = kids(&rt);
    let ed = rt.state.editor().expect("editor");
    let section = ed.index.children(&frame)[0].clone();
    let children = ed.index.children(&section).to_vec();
    select(&mut rt, &children);
    drag(&mut rt, &children[0], [40., 150.], Mods::default());
    assert_eq!(rt.state.editor().expect("editor").index.children(&section), children);
}

#[test]
fn a_drop_between_siblings_with_no_orders_left_spaces_them_out() {
    use sheet_model::{Node, Operation, Transaction};
    let mut rt = canvas(stack);
    let (frame, ids) = kids(&rt);
    rt.state.with_editor(|ed, db| {
        // The last two orders are next to each other: no number lies between them.
        let tight = [(0, 1.0), (1, 2.0), (2, 3.0), (3, 3.0f64.next_up())];
        let ops = tight.map(|(i, order)| Operation::NodeMove { id: ids[i].clone(), parent_id: Some(frame.clone()), order }).to_vec();
        ed.transact(db, Transaction::new("Tight", ops));
        let [x, y, _, h] = ed.layout.boxes[ed.layout.by_node[&ids[2]]].rect;
        let drop = ed.plan_flow_drops(&ids[..2], [x + 10., y + h - 5.]).expect("between the last two");
        ed.commit_flow_drops(db, &ids[..2], drop);
        assert_eq!(ed.index.children(&frame)[..4], [ids[2].clone(), ids[0].clone(), ids[1].clone(), ids[3].clone()]);
        let orders: Vec<_> = ed.index.children(&frame).iter().map(|id| ed.doc.nodes.get(id).map(Node::order)).collect();
        assert!(orders.is_sorted_by(|a, b| a < b), "{orders:?}");
        ed.undo(db);
        assert_eq!(ed.index.children(&frame), ids);
    });
}

#[test]
fn layers_left_in_another_container_are_still_reported() {
    let mut rt = canvas(|ed, db| {
        let child = "<div style='width:100px;height:50px'></div>";
        assert!(ed.paste_html(db, &format!("<main style='position:absolute;left:60px;top:40px;width:300px;height:400px'>{child}<div style='position:absolute;left:200px;top:300px;width:40px;height:40px'></div><section style='height:120px'>{child}</section></main>")));
    });
    let (_, ids) = kids(&rt);
    select(&mut rt, &ids[..2]);
    drag(&mut rt, &ids[0], [0., 60.], Mods::default());
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.doc.nodes[&ids[0]].parent_id(), Some(ids[2].as_str()));
    assert!(ed.status.as_deref().is_some_and(|s| s.starts_with("1 selected layer stayed put")), "{:?}", ed.status);
}

#[test]
fn a_pinned_layer_keeps_its_distance_from_the_rest_of_the_group() {
    let mut rt = canvas(|ed, db| {
        assert!(ed.paste_html(db, "<main style='position:absolute;left:60px;top:40px;width:400px;height:400px'>\
            <div style='position:absolute;left:10.4px;top:20px;width:50px;height:50px'></div>\
            <div style='position:absolute;right:200.4px;top:120px;width:50px;height:50px'></div></main>"));
    });
    let (_, ids) = kids(&rt);
    select(&mut rt, &ids);
    drag(&mut rt, &ids[0], [5., 0.], FREE);
    let ed = rt.state.editor().expect("editor");
    let style = |id: &str, key: &str| ed.doc.element(id).expect("layer").styles.get(key).cloned();
    // The held layer lands on a whole point, 4.6 further on, and the other goes exactly as far.
    assert_eq!(style(&ids[0], "left").as_deref(), Some("15px"));
    assert_eq!(style(&ids[1], "right").as_deref(), Some("195.8px"));
    assert_eq!(style(&ids[1], "left"), None);
}
