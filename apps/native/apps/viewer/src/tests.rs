use crate::camera::Camera;
use crate::state::{Shown, Tab, Viewer};
use sheet_model::guest::{Change, Git, Held, Update};
use sheet_model::{Document, Operation, Transaction, html};
use sheet_render::Images;

fn viewer() -> Viewer {
    let mut v = Viewer::new(Images::supplied(|_| {}), |_| {}, "mono".into());
    v.viewport = [248., 8., 1000., 800.];
    v
}

fn design() -> Document {
    let doc = Document::empty("local", "Studio", 0.);
    let html = "<div data-name='Cover' style='position:absolute;left:-120px;top:40px;width:300px;height:220px'></div>\
        <div data-name='Print' style='position:absolute;left:360px;top:40px;width:800px;height:400px'></div>\
        <div data-sheet-page='Colors' style='position:relative'><div data-name='Palette' style='width:80px;height:160px'></div></div>";
    let plan = doc.import_html(html, html::Target::Append { parent: None }).expect("import");
    doc.apply(&Transaction::new("Insert", plan.operations)).expect("insert").document.for_guests()
}

#[test]
fn zoom_keeps_the_cursor_over_the_same_point_and_respects_frame_limits() {
    let view = [800., 600.];
    let frames = [[50., 60., 400., 200.], [60., 70., 100., 50.]];
    let at = [95., 95.];
    let start = Camera::fit([-100., -200., 100., 200.], view);
    assert_eq!(start.z, 1.);
    assert_eq!(start.page([400., 300.]), [-50., -100.]);
    let cam = Camera::default().zoom(20., at, view, frames.into_iter());
    assert_eq!(cam.z, 12.);
    assert_eq!(cam.page(at), at);
    let outside = Camera::default().zoom(25., [700., 300.], view, frames.into_iter());
    assert_eq!(outside.z, 3.);
    assert_eq!(outside.zoom(0., at, view, frames.into_iter()).z, 0.001);
}

#[test]
fn all_pages_and_layers_are_local_and_deleting_the_open_page_recovers() {
    let doc = design();
    let id = doc.pages()[1].id.clone();
    let mut v = viewer();
    v.apply(Update { document: Some(Box::new(doc.clone())), page: id.clone(), ..Default::default() });
    let page = v.page.as_ref().expect("page");
    assert_eq!(page.id, id);
    assert_eq!(page.outline.layers[0].name, "Palette");
    v.open_page(None);
    let page = v.page.as_ref().expect("page");
    assert_eq!(page.outline.layers.len(), 2);
    assert!(v.camera.z < 1.);
    v.focus(Some(doc.roots[0].clone()));
    assert_eq!(v.camera.page([500., 400.]), [30., 150.]);
    v.open_page(id.clone());
    let remove = Operation::NodeDelete { id: id.expect("page node") };
    let next = doc.apply(&Transaction::new("Delete", vec![remove])).expect("delete").document;
    v.apply(Update { change: Change::between(&doc, &next), ..Default::default() });
    assert_eq!(v.page.as_ref().expect("page").id, None);
    assert_eq!(v.doc.pages().len(), 1);
    assert!(v.selected.is_none());
}

#[test]
fn motion_uses_live_offsets_and_edits_keep_the_guests_camera() {
    let doc = design();
    let mut v = viewer();
    v.apply(Update { document: Some(Box::new(doc.clone())), ..Default::default() });
    let moved = v.camera.pan(37., 91.);
    v.steer(moved);
    let id = doc.roots[0].clone();
    let drag = |x| Update { held: Some(Held { layers: vec![id.clone()], by: [x, 2.] }), ..Default::default() };
    assert_eq!(v.apply(drag(1.)), Shown::Changed);
    assert_eq!(v.apply(drag(40.)), Shown::Moved);
    assert_eq!(v.held_by.get(), [40., 2.]);
    let op = serde_json::from_value(serde_json::json!({"type":"node.patch","id":id,"patch":{"kind":"element","styles":{"width":"450px"}}})).expect("patch");
    let next = doc.apply(&Transaction::new("Resize", vec![op])).expect("resize").document;
    v.apply(Update { change: Change::between(&doc, &next), held: Some(Held::default()), ..Default::default() });
    assert_eq!(v.held_by.get(), [0.; 2]);
    assert_eq!(v.page.as_ref().expect("page").outline.layers[0].rect[2], 450.);
    assert_eq!(v.camera, moved);
}

#[test]
fn buffered_edits_keep_every_delta_but_fit_only_the_final_page() {
    let mut v = viewer();
    let doc = design();
    let id = doc.pages()[1].id.clone();
    let remove = Operation::NodeDelete { id: id.clone().expect("page") };
    let next = doc.apply(&Transaction::new("Delete", vec![remove])).expect("delete").document;
    let rename = Operation::PageSetName { name: Some("Studio prints".into()) };
    let last = next.apply(&Transaction::new("Name", vec![rename])).expect("rename").document;
    let shown = v.apply_updates([
        Update { document: Some(Box::new(doc.clone())), page: id, ..Default::default() },
        Update { change: Change::between(&doc, &next), ..Default::default() },
        Update { change: Change::between(&next, &last), ..Default::default() },
    ]);
    assert_eq!(shown, Shown::Changed);
    assert_eq!(*v.doc, last);
    assert_eq!(v.page.as_ref().expect("page").id, None);
    assert_eq!(v.page.as_ref().expect("page").outline.layers.len(), 2);
}

#[test]
fn git_updates_do_not_rebuild_the_page_or_leave_stale_history() {
    let mut v = viewer();
    let git = Git { branch: Some("main".into()), ..Default::default() };
    v.apply(Update { document: Some(Box::new(design())), git: Some(git), ..Default::default() });
    let layout = v.page.as_ref().expect("page").layout.clone();
    v.tab = Tab::History;
    v.apply(Update { git: Some(Git { branch: Some("work".into()), uncommitted: true, ..Default::default() }), ..Default::default() });
    assert!(v.git.uncommitted);
    assert_eq!(v.git.branch.as_deref(), Some("work"));
    assert!(std::sync::Arc::ptr_eq(&layout, &v.page.as_ref().expect("page").layout));
    v.apply(Update { git: Some(Git::default()), ..Default::default() });
    assert_eq!(v.tab, Tab::Layers);
}
