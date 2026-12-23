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
