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
fn opposite_wheel_notches_cancel_without_changing_pixel_wheels_or_pinches() {
    use crate::view::magnification;
    use rune::MagnifyEvent;
    let notch = |n: f32| magnification(MagnifyEvent::new(1.2_f32.powf(n) - 1.).wheel(true).ticks(Some(n)));
    assert!((notch(1.) * notch(-1.) - 1.).abs() < 1e-6);
    assert!((notch(1.) - 1.44).abs() < 1e-6);
    assert_eq!(magnification(MagnifyEvent::new(0.1).wheel(true)), 0.2_f32.exp());
    assert_eq!(magnification(MagnifyEvent::new(0.1)), 1.1);
}

#[test]
fn an_asset_retry_remeasures_intrinsic_image_size_without_an_edit() {
    let mut v = viewer();
    let doc = Document::empty("local", "Studio", 0.);
    let plan = doc.import_html("<img src='asset:portrait' style='position:absolute;left:0;top:0'>", html::Target::Append { parent: None }).expect("import");
    let doc = doc.apply(&Transaction::new("Image", plan.operations)).expect("insert").document;
    let id = doc.roots[0].clone();
    v.apply(Update { document: Some(Box::new(doc)), ..Default::default() });
    assert!(v.page.as_ref().expect("image loading").waits);
    v.images.supply("asset:portrait", None);
    assert!(v.settle());
    assert!(!v.page.as_ref().expect("image failed").waits);
    v.apply(Update { assets: Some(1), ..Default::default() });
    assert!(v.page.as_ref().expect("retry").waits);
    v.images.supply("asset:portrait", Some((rune::Pixels::from_rgba(1, 1, vec![255; 4]), (40., 80.))));
    assert!(v.settle());
    let layout = &v.page.as_ref().expect("ready").layout;
    assert_eq!(layout.boxes[layout.by_node[&id]].rect, [0., 0., 40., 80.]);
}

#[test]
fn restored_references_retry_stale_replies_but_not_missing_pictures() {
    use std::sync::{Arc, Mutex};
    let asked = Arc::new(Mutex::new(Vec::new()));
    let record = asked.clone();
    let images = Images::supplied(move |src| record.lock().expect("requests").push(src.to_owned()));
    let mut v = Viewer::new(images, |_| {}, "mono".into());
    let blank = Document::empty("local", "Studio", 0.);
    let plan = blank.import_html("<img src='asset:portrait'><img src='asset:missing'>", html::Target::Append { parent: None }).expect("import");
    let doc = blank.apply(&Transaction::new("Images", plan.operations)).expect("insert").document;
    let hide = || Update { change: Change::between(&doc, &blank), ..Default::default() };
    let restore = || Update { change: Change::between(&blank, &doc), ..Default::default() };
    let count = |src: &str| asked.lock().expect("requests").iter().filter(|s| *s == src).count();
    v.apply(Update { document: Some(Box::new(doc.clone())), ..Default::default() });
    v.supply_image("asset:missing", None);
    assert_eq!(count("asset:portrait"), 1);
    v.apply_updates([hide(), restore()]);
    v.stale_image("asset:portrait".into());
    assert_eq!(count("asset:portrait"), 2);
    v.stale_image("asset:portrait".into());
    v.settle();
    assert_eq!(count("asset:portrait"), 2);
    v.apply(hide());
    v.apply(restore());
    assert_eq!(count("asset:portrait"), 3);
    v.apply(hide());
    v.stale_image("asset:portrait".into());
    assert_eq!(count("asset:portrait"), 3);
    v.apply(restore());
    assert_eq!(count("asset:portrait"), 4);
    v.supply_image("asset:portrait", Some((rune::Pixels::from_rgba(1, 1, vec![255; 4]), (40., 80.))));
    assert!(v.settle());
    let layout = &v.page.as_ref().expect("ready").layout;
    assert_eq!(layout.boxes[layout.by_node[&doc.roots[0]]].rect[2..], [40., 80.]);
    assert_eq!(count("asset:missing"), 1);
}

#[test]
fn opening_a_page_retries_a_failed_shader_but_not_a_pending_one() {
    use std::rc::Rc;
    use std::cell::Cell;
    use crate::page::Program;
    let asks = Rc::new(Cell::new(0));
    let log = asks.clone();
    let mut v = Viewer::new(Images::supplied(|_| {}), move |_| log.set(log.get() + 1), "mono".into());
    let shader = sheet_shaders::get("mesh-gradient").expect("program");
    let ops = (0..2).map(|_| Operation::NodeInsert { node: sheet_shaders::node(shader, &Default::default()) }).collect();
    let doc = Document::empty("local", "Studio", 0.).apply(&Transaction::new("Shaders", ops)).expect("insert").document;
    v.apply(Update { document: Some(Box::new(doc)), ..Default::default() });
    v.open_page(None);
    assert_eq!(asks.get(), 1);
    v.shaders.sources.insert("mesh-gradient", Program::Failed);
    v.sync_shaders();
    assert_eq!(asks.get(), 1);
    v.open_page(None);
    assert_eq!(asks.get(), 2);
    assert!(matches!(v.shaders.sources.get("mesh-gradient"), Some(Program::Loading)));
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
