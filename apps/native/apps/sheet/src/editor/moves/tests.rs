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
