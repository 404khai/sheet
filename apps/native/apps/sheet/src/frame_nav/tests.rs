use std::sync::Arc;

use rune::{Env, Key, KeyEvent, Mods, Runtime, TextEdit, WheelEvent};
use sheet_model::{NodeId, Operation, Transaction, html::Target as Into};
use sheet_server::presence::{FramePlacement, Intent, Target};
use sheet_server::{Agent, AgentKind};

use super::{Filter, Popover, geometry};
use crate::App;
use crate::editor::{Editor, Tool};

const SIZE: (f32, f32) = (1440., 900.);
const STEP: f64 = 1. / 60.;

/// `total` frames of 400 × 300 in rows of forty, on Page 1.
fn markup(total: usize) -> String {
    (0..total).map(|i| format!(
        "<main data-name='Screen {}' style='position:absolute;left:{}px;top:{}px;width:400px;height:300px;background:#dde'><p>Hello</p></main>",
        i + 1, i % 40 * 480, i / 40 * 400,
    )).collect()
}

fn insert(ed: &mut Editor, db: &sheet_db::Db, html: &str) {
    if html.is_empty() { return; }
    let plan = ed.doc.import_html(html, Into::Append { parent: ed.page.as_deref() }).expect("frames");
    ed.transact(db, Transaction::new("Frames", plan.operations));
}

fn runtime(app: App, size: (f32, f32)) -> Runtime<App> {
    let mut rt = Runtime::new(app, crate::view, size, Env::default());
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.headless_chrome(rune::Chrome::DEFAULT, Some(rune::Titlebar::new(48.)), false);
    rt.frame(0.);
    rt.frame(STEP);
    rt
}

fn board(total: usize, size: (f32, f32)) -> Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        insert(ed, db, &markup(total));
        ed.left_open = false;
        ed.select(None);
        ed.fitted = false;
    });
    let mut rt = runtime(app, size);
    rest(&mut rt);
    rt
}

fn editor(rt: &Runtime<App>) -> &Editor {
    rt.state.editor().expect("editor")
}

fn edit(rt: &mut Runtime<App>, f: impl FnOnce(&mut Editor, &sheet_db::Db)) {
    rt.update(|app, _| app.with_editor(f));
    rt.frame(STEP);
}

/// Lets flights land and transitions finish.
fn rest(rt: &mut Runtime<App>) {
    for _ in 0..200 {
        rt.frame(0.03);
        if !editor(rt).agent_motion.moving_camera() { break; }
    }
    assert!(!editor(rt).agent_motion.moving_camera(), "the camera comes to rest");
    rt.settle_all();
    rt.frame(STEP);
}

/// Lets a change of layout arrive, which can take more than one frame, and its motion finish.
fn settle(rt: &mut Runtime<App>) {
    for _ in 0..3 {
        rt.settle_all();
        rt.frame(STEP);
    }
}

fn camera(rt: &Runtime<App>) -> ([f32; 2], f32) {
    (editor(rt).pan, editor(rt).zoom)
}

fn frame(rt: &Runtime<App>, i: usize) -> NodeId {
    editor(rt).frame_index().frames[i].id.clone()
}

fn tick(rt: &Runtime<App>, i: usize) -> String {
    format!("nav/tick/{}", frame(rt, i))
}

/// Where something is, unless it is on its way out.
fn rect(rt: &Runtime<App>, key: &str) -> Option<[f32; 4]> {
    rt.elements().iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect)
}

fn shows(rt: &Runtime<App>, key: &str) -> bool {
    rt.find(key).is_some()
}

fn hover(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is shown"));
    rt.pointer_move(x, y);
    rt.frame(STEP);
}

fn press(rt: &mut Runtime<App>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(STEP);
}

fn ticks(rt: &Runtime<App>) -> usize {
    rt.elements().iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("nav/tick/"))).count()
}

fn tiles(rt: &Runtime<App>) -> Vec<String> {
    rt.elements().iter().filter(|e| !e.exiting).filter_map(|e| Some(e.key.as_deref()?.strip_prefix("nav/tile/")?.to_owned())).collect()
}

fn agent(session: &str) -> Agent {
    Agent { chat: None, session: session.into(), kind: AgentKind::Claude, name: format!("Claude {session}") }
}

fn middle(rt: &Runtime<App>) -> (f32, f32) {
    let [x, y, w, h] = editor(rt).viewport;
    (x + w * 0.5, y + h * 0.5)
}

// ------------------------------------------------------------------------------------- Shown

#[test]
fn a_page_with_one_frame_or_none_has_nothing_to_navigate() {
    for total in [0, 1] {
        let mut rt = board(total, SIZE);
        assert!(!shows(&rt, "nav/scrubber") && !shows(&rt, "nav/preview"));
        assert!(shows(&rt, super::PAGES), "pages can still be switched");
        let before = camera(&rt);
        rt.update(|app, tx| super::scrubber::open_grid(app, tx));
        rt.frame(STEP);
        assert!(!editor(&rt).nav.popover_open() && !shows(&rt, super::grid::PANEL));
        assert_eq!(camera(&rt), before);
    }
}

#[test]
fn deleting_down_to_one_frame_or_presenting_puts_the_controls_away_and_unpins() {
    let mut rt = board(2, SIZE);
    let pin = |rt: &mut Runtime<App>| {
        let key = tick(rt, 0);
        hover(rt, &key);
        rt.click(super::preview::PIN);
        rt.frame(STEP);
        assert!(editor(rt).nav.pinned && shows(rt, "nav/preview"));
    };
    pin(&mut rt);
    let id = frame(&rt, 1);
    edit(&mut rt, |ed, db| ed.transact(db, Transaction::new("Delete", vec![Operation::NodeDelete { id }])));
    rt.frame(STEP);
    assert!(!shows(&rt, "nav/scrubber") && !shows(&rt, "nav/preview"));
    assert!(!editor(&rt).nav.pinned && !editor(&rt).nav.previewing());

    edit(&mut rt, |ed, db| ed.undo(db));
    rest(&mut rt);
    assert!(shows(&rt, "nav/scrubber"));
    pin(&mut rt);
    let id = frame(&rt, 0);
    edit(&mut rt, |ed, db| ed.transact(db, Transaction::new("Delete", vec![Operation::NodeDelete { id: id.clone() }])));
    rt.frame(STEP);
    assert!(!editor(&rt).nav.previewing(), "the frame it showed is gone");
}

#[test]
fn maximized_playback_hides_the_navigator_and_inline_live_keeps_it() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        for name in ["One", "Two", "Three"] {
            ed.add_frame(db, 320., 460., name);
            assert!(ed.paste_html(db, "<input type='checkbox' style='position:absolute;left:45px;top:80px;width:50px;height:50px'>"));
        }
        ed.select(None);
        ed.fitted = false;
    });
    let mut rt = runtime(app, SIZE);
    rest(&mut rt);
    rt.update(|app, tx| app.with_editor(|ed, db| ed.enter_live_canvas(db, tx)));
    rt.frame(STEP);
    assert!(editor(&rt).live_canvas && shows(&rt, "nav/scrubber"));

    // Arrows, ticks and shortcuts move on without leaving Live or selecting anything.
    for (n, act) in [(0, "nav/next"), (1, "nav/next"), (0, "nav/previous")] {
        rt.click(act);
        rest(&mut rt);
        let ed = editor(&rt);
        assert!(ed.live_canvas && ed.selected.is_none(), "{act} stays in Live");
        assert_eq!(ed.current_frame(), Some(frame(&rt, n)));
        assert_eq!(ed.frame_camera(&frame(&rt, n)), Some(camera(&rt)));
    }
    press(&mut rt, Key::Text("n".into()), Mods::default());
    assert!(editor(&rt).live_canvas);
    assert_eq!(editor(&rt).current_frame(), Some(frame(&rt, 1)));
    rest(&mut rt);

    // The wheel ends a flight in Live, too.
    rt.click("nav/next");
    for _ in 0..4 { rt.frame(STEP); }
    assert!(editor(&rt).agent_motion.moving_camera());
    let (x, y) = middle(&rt);
    rt.wheel_event(WheelEvent::new(0., -30.).at(x, y));
    rt.frame(STEP);
    assert!(!editor(&rt).agent_motion.moving_camera());

    let key = tick(&rt, 0);
    hover(&mut rt, &key);
    rt.click(super::preview::PIN);
    rt.frame(STEP);
    assert!(editor(&rt).nav.pinned);
    rt.click("canvas/maximize");
    rt.frame(0.4);
    let ed = editor(&rt);
    assert!(ed.presenting() && !ed.nav.previewing() && !ed.nav.pinned);
    assert!(!shows(&rt, "nav/scrubber") && !shows(&rt, "nav/preview"));
}

#[test]
fn navigating_never_touches_the_document() {
    let mut rt = board(12, SIZE);
    let (doc, revision) = (editor(&rt).doc.clone(), editor(&rt).revision());
    let key = tick(&rt, 5);
    hover(&mut rt, &key);
    rt.click(super::preview::PIN);
    rt.click(&key);
    rest(&mut rt);
    rt.click(super::scrubber::COUNT);
    rt.frame(STEP);
    rt.click("nav/fit-all");
    rest(&mut rt);
    rt.click(super::PAGES);
    rt.frame(STEP);
    assert!(Arc::ptr_eq(&doc, &editor(&rt).doc));
    assert_eq!(editor(&rt).revision(), revision);
}

// ------------------------------------------------------------------------------------ Layout

#[test]
fn a_run_of_ticks_never_passes_thirteen() {
    for (total, expected) in [(2, 2), (10, 10), (11, 11), (13, 13), (14, 13), (1000, 13)] {
        let rt = board(total, SIZE);
        assert_eq!(ticks(&rt), expected, "{total} frames");
    }
}

/// Everything that floats over the canvas, as it is on screen.
fn meets(rt: &Runtime<App>, what: &str) {
    let keys = ["nav/scrubber", "toolbar", "zoom", "presence", "canvas/mode", "inspector-card", "tabs/picker",
        super::PAGES, "ruler/top", "ruler/left", "nav/preview", super::grid::PANEL];
    let shown: Vec<_> = keys.iter().filter_map(|key| Some((*key, rect(rt, key)?))).collect();
    let [cx, cy, cw, ch] = editor(rt).viewport;
    for (i, (a, [ax, ay, aw, ah])) in shown.iter().enumerate() {
        if a.starts_with("nav/") {
            assert!(*ax >= cx - 0.5 && *ay >= cy - 0.5 && ax + aw <= cx + cw + 0.5 && ay + ah <= cy + ch + 0.5, "{a} leaves the canvas: {what}");
        }
        for (b, [bx, by, bw, bh]) in &shown[i + 1..] {
            // The path lines up with the window's own controls, over the rulers on macOS.
            if ["tabs/picker", super::PAGES].contains(a) && b.starts_with("ruler/") { continue; }
            let apart = ax + aw <= bx + 0.5 || bx + bw <= ax + 0.5 || ay + ah <= by + 0.5 || by + bh <= ay + 0.5;
            assert!(apart, "{a} {:?} meets {b} {:?}: {what}", [ax, ay, aw, ah], [bx, by, bw, bh]);
        }
    }
}

#[test]
fn nothing_in_the_window_collides_as_it_narrows() {
    for size in [(960., 620.), (1040., 700.), (1180., 760.), (1300., 800.), (1440., 900.)] {
        for (layers, inspector) in [(false, false), (true, false), (false, true), (true, true)] {
            for rulers in [false, true] {
                for (agents, live) in [(0, false), (0, true), (5, true)] {
                    let mut rt = board(12, size);
                    // Something to use in a frame brings the switch between Design and Live.
                    if live {
                        edit(&mut rt, |ed, db| insert(ed, db, "<main style='position:absolute;left:0;top:700px;width:400px;height:300px'><input type='checkbox'></main>"));
                    }
                    let presence = rt.state.presence.clone();
                    let design = editor(&rt).design.id.clone();
                    for n in 0..agents {
                        presence.begin(&design, &agent(&n.to_string()), "getSelection", &[], None);
                    }
                    edit(&mut rt, |ed, _| {
                        ed.left_open = layers;
                        ed.prefer_layers = layers;
                        ed.right_open = inspector;
                        ed.page_inspector = inspector;
                        ed.rulers = rulers;
                    });
                    settle(&mut rt);
                    let what = format!("{size:?} layers={layers} inspector={inspector} rulers={rulers} agents={agents} live={live}");
                    assert!(shows(&rt, "nav/scrubber"), "{what}");
                    assert_eq!(shows(&rt, "canvas/mode"), live, "{what}");
                    meets(&rt, &what);
                    // The preview hangs over whichever control there is to rest on.
                    let peek = if ticks(&rt) > 0 { tick(&rt, 0) } else { "nav/next".to_owned() };
                    hover(&mut rt, &peek);
                    settle(&mut rt);
                    assert!(shows(&rt, "nav/preview"), "{what}");
                    meets(&rt, &what);
                    rt.click(super::scrubber::COUNT);
                    settle(&mut rt);
                    assert!(shows(&rt, super::grid::PANEL), "{what}");
                    meets(&rt, &what);
                }
            }
        }
    }
}

#[test]
fn both_sidebars_leave_only_the_arrows_and_the_count() {
    let mut rt = board(12, SIZE);
    assert!(shows(&rt, "nav/fit") && ticks(&rt) == 12);
    edit(&mut rt, |ed, _| {
        ed.left_open = true;
        ed.right_open = true;
        ed.page_inspector = true;
    });
    settle(&mut rt);
    assert_eq!(ticks(&rt), 0);
    assert!(!shows(&rt, "nav/fit"));
    for key in ["nav/previous", "nav/next", super::scrubber::COUNT] { assert!(shows(&rt, key), "{key}"); }
    // Without ticks the arrows peek at where they go.
    let before = camera(&rt);
    hover(&mut rt, "nav/previous");
    assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, 11)));
    hover(&mut rt, "nav/next");
    assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, 0)));
    assert_eq!(camera(&rt), before);
}

// ----------------------------------------------------------------------------------- Preview

#[test]
fn resting_on_a_tick_shows_its_frame_and_leaves_the_camera_alone() {
    let mut rt = board(12, SIZE);
    let before = camera(&rt);
    let selected = editor(&rt).selected.clone();
    for i in [3, 7, 4] {
        let key = tick(&rt, i);
        hover(&mut rt, &key);
        assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, i)));
        assert!(shows(&rt, "nav/preview") && shows(&rt, "nav/radar"));
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some(&format!("Screen {}", i + 1))));
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some(&format!("{} / 12  ·  400 × 300", i + 1))));
    }
    for _ in 0..30 { rt.frame(STEP); }
    assert_eq!((camera(&rt), editor(&rt).selected.clone()), (before, selected));

    // Gone a moment after the pointer is.
    let (x, y) = middle(&rt);
    rt.pointer_move(x, y);
    rt.frame(0.1);
    assert!(editor(&rt).nav.previewing(), "it lingers");
    rt.frame(0.1);
    rt.frame(STEP);
    assert!(!editor(&rt).nav.previewing());
}

#[test]
fn the_pointer_can_cross_from_any_tick_to_the_preview_and_its_pin() {
    let mut rt = board(12, SIZE);
    for i in [0, 11] {
        let key = tick(&rt, i);
        hover(&mut rt, &key);
        rt.settle_all();
        let (x, y) = rt.find(&key).expect("tick");
        let (px, py) = rt.find(super::preview::PIN).expect("pin");
        // Straight up out of the scrubber, then across the card, pausing past the delay on the way.
        for n in 1..=24 {
            rt.pointer_move(x, y + (py - y) * n as f32 / 24.);
            rt.frame(0.03);
            if n == 6 || n == 12 { rt.frame(0.3); }
        }
        // The first tick stands under the card. The last may be past its right edge.
        if i == 0 { assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, 0))); }
        let _ = px;
    }
    let key = tick(&rt, 2);
    hover(&mut rt, &key);
    rt.settle_all();
    let (x, y) = rt.find(super::preview::PIN).expect("pin");
    let (tx, ty) = rt.find(&key).expect("tick");
    for n in 1..=20 {
        let k = n as f32 / 20.;
        rt.pointer_move(tx + (x - tx) * k, ty + (y - ty) * k);
        rt.frame(0.03);
        assert!(editor(&rt).nav.previewing(), "lost on the way at {k}");
    }
    rt.frame(0.5);
    rt.click(super::preview::PIN);
    rt.frame(STEP);
    assert!(editor(&rt).nav.pinned);
    assert!(editor(&rt).selected.is_none(), "pinning is not going there");
}

#[test]
fn a_pinned_preview_stays_and_its_radar_follows_every_pan_and_pinch() {
    let mut rt = board(12, SIZE);
    let key = tick(&rt, 2);
    hover(&mut rt, &key);
    rt.click(super::preview::PIN);
    let (x, y) = middle(&rt);
    rt.pointer_move(x, y);
    rt.frame(0.5);
    rt.frame(STEP);
    assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, 2)));

    // Leaving the overview redraws the scrubber once. From there only the radar is drawn again.
    let pan = |rt: &mut Runtime<App>| {
        rt.wheel_event(WheelEvent::new(-6., -4.).at(x, y));
        rt.frame(STEP);
    };
    pan(&mut rt);
    rt.frame(0.3);
    let (views, splices) = (rt.stats.rebuilds, rt.retained_stats().splices);
    let before = camera(&rt);
    for _ in 0..4 { pan(&mut rt); }
    assert_ne!(camera(&rt), before);
    assert_eq!(rt.retained_stats().splices, splices + 4, "{:?}", rt.retained_stats());
    assert_eq!(rt.stats.rebuilds, views, "panning rebuilds nothing else");
    let splices = rt.retained_stats().splices;
    rt.magnify_event(rune::MagnifyEvent::new(0.02).at(x, y));
    rt.frame(STEP);
    assert!(rt.retained_stats().splices > splices || rt.stats.rebuilds > views, "a pinch moves it too");
    assert!(shows(&rt, "nav/preview"));

    // Going somewhere takes the preview along, and it stays pinned.
    let key = tick(&rt, 6);
    rt.click(&key);
    rest(&mut rt);
    assert!(editor(&rt).nav.pinned);
    assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, 6)));
    rt.click("nav/preview/art");
    assert_eq!(editor(&rt).selected, Some(frame(&rt, 6)));
}

#[test]
fn a_radar_that_is_not_there_costs_a_pan_nothing() {
    let mut rt = board(12, SIZE);
    let (x, y) = middle(&rt);
    rt.pointer_move(x, y);
    rt.frame(STEP);
    rt.wheel_event(WheelEvent::new(-6., -4.).at(x, y));
    rt.frame(0.3);
    let (views, splices) = (rt.stats.rebuilds, rt.retained_stats().splices);
    for _ in 0..4 {
        rt.wheel_event(WheelEvent::new(-6., -4.).at(x, y));
        rt.frame(STEP);
    }
    assert_eq!((rt.stats.rebuilds, rt.retained_stats().splices), (views, splices));
}

#[test]
fn without_rasters_the_card_has_no_place_for_a_picture() {
    let mut rt = board(12, SIZE);
    let key = tick(&rt, 2);
    hover(&mut rt, &key);
    rt.settle_all();
    let full = rect(&rt, "nav/preview").expect("card");
    assert!(shows(&rt, "nav/preview/art"));
    edit(&mut rt, |ed, _| ed.nav.rasters = false);
    rt.settle_all();
    let card = rect(&rt, "nav/preview").expect("card");
    assert!(!shows(&rt, "nav/preview/art"));
    assert!(full[3] > 200. && card[3] < 90., "{} then {}", full[3], card[3]);
    let (radar, pin) = (rect(&rt, "nav/radar").expect("radar"), rect(&rt, super::preview::PIN).expect("pin"));
    assert!(pin[0] >= radar[0] + radar[2], "the pin has its own place: {pin:?} beside {radar:?}");
    assert!(pin[0] + pin[2] <= card[0] + card[2]);
}

// ------------------------------------------------------------------------------------ Flying

#[test]
fn a_tick_flies_to_its_frame_pulling_back_on_the_way() {
    let mut rt = board(40, SIZE);
    let first = frame(&rt, 0);
    edit(&mut rt, |ed, _| {
        ed.select(Some(first.clone()));
        let (pan, zoom) = ed.frame_camera(&first).expect("camera");
        ed.set_camera(pan, zoom);
    });
    rest(&mut rt);
    let from = camera(&rt);
    let to = ticks(&rt) - 1;
    let key = tick(&rt, to);
    rt.click(&key);
    let id = frame(&rt, to);
    assert_eq!(editor(&rt).selected, Some(id.clone()));
    rt.frame(STEP);
    let (mut least, mut moved) = (f32::INFINITY, 0);
    let mut last = camera(&rt);
    for _ in 0..200 {
        rt.frame(STEP);
        least = least.min(editor(&rt).zoom);
        if camera(&rt) != last { moved += 1; }
        last = camera(&rt);
        if !editor(&rt).agent_motion.moving_camera() { break; }
    }
    assert!(moved > 10, "it flies rather than jumps: {moved} frames");
    assert!(least < from.1.min(last.1) * 0.95, "a long hop pulls back: {least} between {} and {}", from.1, last.1);
    assert_eq!(editor(&rt).frame_camera(&id), Some(last), "and lands exactly");
}

#[test]
fn every_control_and_shortcut_flies_and_the_ends_wrap() {
    let mut rt = board(5, SIZE);
    let arrived = |rt: &mut Runtime<App>, i: Option<usize>| {
        assert!(editor(rt).agent_motion.moving_camera(), "a flight to {i:?}");
        rest(rt);
        let ed = editor(rt);
        assert_eq!(ed.selected, i.map(|i| frame(rt, i)));
        let to = i.map_or_else(|| ed.fit_camera(), |i| ed.frame_camera(&frame(rt, i)));
        assert_eq!(to, Some(camera(rt)));
    };
    let shift = Mods { shift: true, ..Mods::default() };
    rt.click("nav/next");
    arrived(&mut rt, Some(0));
    rt.click("nav/previous");
    arrived(&mut rt, Some(4));
    press(&mut rt, Key::Text("n".into()), Mods::default());
    arrived(&mut rt, Some(0));
    press(&mut rt, Key::Text("N".into()), shift);
    arrived(&mut rt, Some(4));
    rt.click("nav/fit");
    arrived(&mut rt, None);
    assert!(editor(&rt).shows_overview());
    rt.click("nav/previous");
    arrived(&mut rt, Some(4));
    let key = tick(&rt, 1);
    hover(&mut rt, &key);
    rt.click("nav/preview/art");
    arrived(&mut rt, Some(1));
    // From a layer inside a frame, the next one is that frame's neighbour.
    let child = editor(&rt).index.children(&frame(&rt, 2))[0].clone();
    edit(&mut rt, |ed, _| ed.select(Some(child)));
    assert_eq!(editor(&rt).current_frame(), Some(frame(&rt, 2)));
    rest(&mut rt);
    rt.click("nav/next");
    arrived(&mut rt, Some(3));
}

#[test]
fn any_hand_on_the_camera_ends_a_flight_at_once() {
    type Act = fn(&mut Runtime<App>, (f32, f32));
    let wheel: Act = |rt, (x, y)| rt.wheel_event(WheelEvent::new(-8., -8.).at(x, y));
    let zoom: Act = |rt, (x, y)| rt.wheel_event(WheelEvent::new(0., -20.).at(x, y).mods(Mods { cmd: true, ..Mods::default() }));
    let pinch: Act = |rt, (x, y)| rt.magnify_event(rune::MagnifyEvent::new(0.05).at(x, y));
    let still: Act = |rt, (x, y)| rt.magnify_event(rune::MagnifyEvent::new(0.).at(x, y));
    let drag: Act = |rt, (x, y)| { rt.pointer_move(x, y); rt.pointer_down(x, y); };
    let menu: Act = |rt, (x, y)| rt.secondary_down(x, y);
    let button: Act = |rt, _| rt.click("zoom/in");
    let shortcut: Act = |rt, _| { rt.update(|app, tx| { crate::Command::ZoomOut.run(app, tx); }); };
    let fit: Act = |rt, _| { rt.update(|app, tx| { crate::Command::Fit.run(app, tx); }); };
    for (name, act) in [("wheel", wheel), ("zoom wheel", zoom), ("pinch", pinch), ("a pinch of nothing", still), ("press", drag),
        ("secondary press", menu), ("zoom button", button), ("zoom shortcut", shortcut), ("fit", fit)] {
        let mut rt = board(40, SIZE);
        let key = tick(&rt, 9);
        rt.click(&key);
        for _ in 0..6 { rt.frame(STEP); }
        assert!(editor(&rt).agent_motion.moving_camera(), "{name}: under way");
        // Clear of the frames, so a press selects nothing the inspector could then cover.
        let at = (middle(&rt).0, editor(&rt).viewport[1] + 130.);
        act(&mut rt, at);
        // Rune hands input over with the next frame.
        rt.frame(STEP);
        assert!(!editor(&rt).agent_motion.moving_camera(), "{name} ends it");
        let held = camera(&rt);
        for _ in 0..30 { rt.frame(STEP); }
        assert_eq!(camera(&rt), held, "{name}: it stays where it was left");
    }
}

#[test]
fn a_zoom_that_is_already_at_its_limit_still_ends_a_flight() {
    let mut rt = board(12, SIZE);
    edit(&mut rt, |ed, _| ed.set_camera([0., 0.], 0.0001));
    let key = tick(&rt, 9);
    rt.click(&key);
    edit(&mut rt, |ed, _| {
        assert!(ed.agent_motion.moving_camera());
        let least = ed.zoom;
        ed.zoom = crate::editor::MIN_ZOOM;
        ed.zoom_about([10., 10.], 0.5);
        assert!(!ed.agent_motion.moving_camera(), "nothing to zoom, but it was asked for: {least}");
    });
}

#[test]
fn reduced_motion_lands_without_flying() {
    let mut rt = board(40, SIZE);
    rt.set_system_reduced_motion(true);
    rt.frame(STEP);
    let key = tick(&rt, 9);
    rt.click(&key);
    let id = frame(&rt, 9);
    // The inspector opens beside the frame meanwhile, and it is shown whole in what that leaves.
    for _ in 0..3 { rt.frame(STEP); }
    assert_eq!(editor(&rt).frame_camera(&id), Some(camera(&rt)));
    let there = camera(&rt);
    rest(&mut rt);
    assert_eq!(camera(&rt), there);
    rt.click("nav/fit");
    for _ in 0..3 { rt.frame(STEP); }
    assert!(editor(&rt).shows_overview());
}

#[test]
fn going_somewhere_yourself_stops_following_an_agent() {
    let mut rt = board(12, SIZE);
    let presence = rt.state.presence.clone();
    let design = editor(&rt).design.id.clone();
    let target = frame(&rt, 1);
    presence.begin(&design, &agent("a"), "writeHtml", &[], Some(Intent { page: None, target: Target::Layers(vec![target]) }));
    rt.frame(STEP);
    rt.frame(STEP);
    assert!(editor(&rt).agent_motion.following());
    let key = tick(&rt, 8);
    rt.click(&key);
    assert!(!editor(&rt).agent_motion.following());
    rest(&mut rt);
    let id = frame(&rt, 8);
    assert_eq!(editor(&rt).frame_camera(&id), Some(camera(&rt)), "the agent does not pull the camera back");
}

// ------------------------------------------------------------------------------ Large pages

#[test]
fn the_wheel_runs_through_a_thousand_frames_without_moving_the_camera() {
    let mut rt = board(1000, SIZE);
    let start = |rt: &Runtime<App>| editor(rt).nav.window.get().start;
    let before = camera(&rt);
    assert_eq!((ticks(&rt), start(&rt)), (13, 0));
    let key = tick(&rt, 6);
    hover(&mut rt, &key);
    let (x, y) = rt.find(&key).expect("tick");
    let wheel = |rt: &mut Runtime<App>, dy: f32| {
        rt.wheel_event(WheelEvent::new(0., dy).at(x, y).notch(true));
        rt.frame(STEP);
        rt.frame(STEP);
    };
    wheel(&mut rt, -40.);
    assert_eq!(start(&rt), 4, "a third of the run a step");
    assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, 10)), "the frame now under a resting pointer");
    assert_eq!(ticks(&rt), 13);
    wheel(&mut rt, 40.);
    wheel(&mut rt, 40.);
    assert_eq!(start(&rt), 0, "it stops at the first");
    for _ in 0..300 {
        rt.wheel_event(WheelEvent::new(0., -40.).at(x, y).notch(true));
    }
    rt.frame(STEP);
    assert_eq!(start(&rt), 987, "and at the last");
    assert_eq!((camera(&rt), editor(&rt).selected.is_none()), (before, true));

    // Going far away brings the run along.
    let id = frame(&rt, 500);
    rt.pointer_move(700., 300.);
    rt.frame(0.3);
    rt.update(|app, tx| app.with_editor(|ed, _| ed.go_to_frame(id, tx)));
    rt.frame(STEP);
    assert_eq!(start(&rt), 494);
    assert_eq!(ticks(&rt), 13);
}

#[test]
fn a_trackpad_adds_up_to_a_step() {
    let mut nav = super::FrameNav::default();
    nav.window.set(super::Window { start: 0, shown: 13, total: 100, current: None });
    assert!(!nav.scroll_ticks(-6., false) && !nav.scroll_ticks(-6., false));
    assert!(nav.scroll_ticks(-6., false));
    assert_eq!(nav.window.get().start, 4);
    assert!(!nav.scroll_ticks(-10., false) && !nav.scroll_ticks(10., false), "turning back starts over");
    assert!(nav.scroll_ticks(-1., true), "a notch is a step");
}

#[test]
fn with_every_tick_in_view_the_wheel_is_the_canvases() {
    let mut rt = board(12, SIZE);
    let key = tick(&rt, 5);
    for key in [key.as_str(), "nav/next", "nav/fit", super::scrubber::COUNT] {
        let (x, y) = rt.find(key).expect("control");
        let before = editor(&rt).pan;
        rt.wheel_event(WheelEvent::new(-9., -5.).at(x, y));
        rt.frame(STEP);
        let pan = editor(&rt).pan;
        assert!((pan[0] - before[0] + 9.).abs() < 0.01 && (pan[1] - before[1] + 5.).abs() < 0.01, "{key}: {before:?} {pan:?}");
    }
}

#[test]
fn only_the_frame_in_the_preview_is_ever_rasterized() {
    let mut rt = board(1000, SIZE);
    edit(&mut rt, |ed, _| ed.nav.peeks.connect(Arc::new(|| {})));
    // Not headless, so nothing waits for a raster to finish.
    rt.state.headless = false;
    let queued = |rt: &Runtime<App>| editor(rt).nav.peeks.pending();
    for _ in 0..3 { rt.frame(STEP); }
    assert_eq!(queued(&rt), 0, "nothing off hover");
    let asked = editor(&rt).nav.peeks.generation();
    for i in 0..13 {
        let key = tick(&rt, i);
        hover(&mut rt, &key);
        assert!(queued(&rt) <= 1, "one at a time while running along the ticks");
    }
    edit(&mut rt, |ed, _| { ed.nav.peeks.finish(); });
    let last = frame(&rt, 12);
    for _ in 0..60 {
        rt.frame(STEP);
        std::thread::sleep(std::time::Duration::from_millis(2));
        let ready = editor(&rt).nav.peeks.latest(&super::preview::peek_key(&rt.state.view_theme.get(), editor(&rt), &last)).is_some();
        if ready && queued(&rt) == 0 { break; }
    }
    let key = super::preview::peek_key(&rt.state.view_theme.get(), editor(&rt), &last);
    assert!(editor(&rt).nav.peeks.generation() > asked && editor(&rt).nav.peeks.latest(&key).is_some(), "the last one hovered arrives");

    rt.pointer_move(700., 300.);
    rt.frame(0.3);
    rt.frame(STEP);
    edit(&mut rt, |ed, _| { ed.nav.peeks.finish(); });
    rt.click(super::scrubber::COUNT);
    for _ in 0..5 {
        rt.frame(STEP);
        assert_eq!(queued(&rt), 0, "the grid never asks for one");
    }
    assert!(!tiles(&rt).is_empty() && tiles(&rt).len() < 40, "only what is in view is built: {}", tiles(&rt).len());
}

// -------------------------------------------------------------------------------- Frame grid

fn open_grid(rt: &mut Runtime<App>) {
    rt.click(super::scrubber::COUNT);
    rt.frame(STEP);
    rt.settle_all();
    rt.frame(STEP);
    assert!(shows(rt, super::grid::PANEL));
}

fn search(rt: &mut Runtime<App>, query: &str) {
    edit(rt, |ed, _| if let Some(Popover::Frames { search, .. }) = &mut ed.nav.open { *search = TextEdit::new(query) });
}

fn texts(rt: &Runtime<App>, text: &str) -> bool {
    rt.elements().iter().any(|e| e.text.as_deref() == Some(text))
}

#[test]
fn the_grid_finds_frames_by_name_number_and_what_is_going_on() {
    let mut rt = board(12, SIZE);
    let (third, fifth) = (frame(&rt, 2), frame(&rt, 4));
    edit(&mut rt, |ed, db| {
        for body in ["First", "Second"] { db.create_comment(&ed.design.id, &third, "Screen 3", body).expect("comment"); }
        let done = db.create_comment(&ed.design.id, &fifth, "Screen 5", "Done").expect("comment");
        db.set_comment_resolved(&ed.design.id, &done.id, true).expect("resolved");
        ed.refresh_comments(db);
    });
    let counts: Vec<_> = editor(&rt).frame_index().frames.iter().map(|f| f.comments).collect();
    assert_eq!(counts, [0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0], "threads, and only open ones");
    let presence = rt.state.presence.clone();
    let design = editor(&rt).design.id.clone();
    presence.begin(&design, &agent("a"), "writeHtml", &[], Some(Intent { page: None, target: Target::Layers(vec![fifth.clone()]) }));
    rt.frame(STEP);

    open_grid(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some(super::grid::SEARCH), "more than nine frames start at the search");
    assert_eq!(tiles(&rt).len(), 12);
    search(&mut rt, "  sCREEN 1");
    let found: Vec<_> = [0, 9, 10, 11].map(|i| frame(&rt, i)).into();
    assert_eq!(tiles(&rt), found);
    assert!(texts(&rt, "4 of 12"));
    search(&mut rt, "07");
    assert_eq!(tiles(&rt), [frame(&rt, 6)]);
    search(&mut rt, "nowhere");
    assert!(tiles(&rt).is_empty() && texts(&rt, "No matching frames") && texts(&rt, "0 of 12"));
    search(&mut rt, "");
    rt.click("nav/filter/comments");
    rt.frame(STEP);
    assert_eq!(tiles(&rt), [third]);
    rt.click("nav/filter/agents");
    rt.frame(STEP);
    assert_eq!(tiles(&rt), [fifth]);
    rt.click(super::grid::ALL);
    rt.frame(STEP);
    assert_eq!(tiles(&rt).len(), 12);

    let before = camera(&rt);
    let id = frame(&rt, 7);
    rt.click(&format!("nav/tile/{id}"));
    assert!(!editor(&rt).nav.popover_open(), "picking closes it");
    assert_eq!(editor(&rt).selected, Some(id.clone()));
    rest(&mut rt);
    assert_ne!(camera(&rt), before);
    assert_eq!(editor(&rt).frame_camera(&id), Some(camera(&rt)));
    rt.click(super::scrubber::COUNT);
    rt.frame(STEP);
    assert!(matches!(&editor(&rt).nav.open, Some(Popover::Frames { search, filter: Filter::All }) if search.text.is_empty()), "it starts over");
    rt.click("nav/fit-all");
    rest(&mut rt);
    assert!(editor(&rt).shows_overview() && !editor(&rt).nav.popover_open());
}

#[test]
fn the_grid_works_from_the_keyboard_and_gives_focus_back() {
    let mut rt = board(12, SIZE);
    let none = Mods::default();
    let focused = |rt: &Runtime<App>, i: usize| rt.presented_focus_key() == Some(format!("nav/tile/{}", frame(rt, i)).as_str());
    open_grid(&mut rt);
    for (key, to) in [(Key::Down, 0), (Key::Right, 1), (Key::Down, 4), (Key::Left, 3), (Key::Up, 0)] {
        press(&mut rt, key.clone(), none);
        rt.frame(STEP);
        assert!(focused(&rt, to), "{key:?} to {to}: {:?}", rt.presented_focus_key());
    }
    press(&mut rt, Key::Up, none);
    rt.frame(STEP);
    assert_eq!(rt.presented_focus_key(), Some(super::grid::SEARCH));
    press(&mut rt, Key::Escape, none);
    rt.frame(STEP);
    assert!(!editor(&rt).nav.popover_open());
    assert_eq!(rt.presented_focus_key(), Some(super::scrubber::COUNT));

    open_grid(&mut rt);
    for c in "Screen 12".chars() {
        press(&mut rt, Key::Text(c.to_string()), none);
        assert_eq!(rt.presented_focus_key(), Some(super::grid::SEARCH), "typing {c:?} stays in the search");
    }
    press(&mut rt, Key::Enter, none);
    assert_eq!(editor(&rt).selected, Some(frame(&rt, 11)), "Enter opens the first result");
    rest(&mut rt);
    // Letters belong to the search, not to the canvas's shortcuts.
    open_grid(&mut rt);
    press(&mut rt, Key::Text("n".into()), none);
    assert_eq!(editor(&rt).selected, Some(frame(&rt, 11)));

    let mut few = board(9, SIZE);
    open_grid(&mut few);
    assert_eq!(few.presented_focus_key(), Some(super::grid::ALL));
    let (x, y) = middle(&few);
    few.pointer_move(x + 300., y);
    few.pointer_down(x + 300., y);
    few.pointer_up(x + 300., y);
    few.frame(STEP);
    assert!(!editor(&few).nav.popover_open(), "a press outside closes it");
    assert!(editor(&few).selected.is_none(), "and does nothing else");
}

#[test]
fn a_new_frame_an_agent_is_making_is_marked_as_its_own() {
    let mut rt = board(3, SIZE);
    let presence = rt.state.presence.clone();
    let design = editor(&rt).design.id.clone();
    let place = FramePlacement { left: Some(480.), top: Some(0.), width: 400., height: 300., outset: 0. };
    presence.begin(&design, &agent("a"), "createFrame", &[], Some(Intent { page: None, target: Target::Frame(place) }));
    rt.frame(STEP);
    assert_eq!(editor(&rt).agent_frames(sheet_db::now_ms()), [frame(&rt, 1)]);
}

// ------------------------------------------------------------------------------------- Pages

/// Page 1 with four frames, then two more with two and none.
fn pages() -> Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        insert(ed, db, &markup(4));
        ed.add_page(db);
        insert(ed, db, &markup(2));
        ed.add_page(db);
        ed.set_page(None);
        ed.select(None);
        ed.fitted = false;
    });
    let mut rt = runtime(app, SIZE);
    rest(&mut rt);
    rt
}

fn page_key(rt: &Runtime<App>, i: usize) -> String {
    format!("pages/tile/{}", editor(rt).lists().pages[i].id.as_deref().unwrap_or("main"))
}

fn open_pages(rt: &mut Runtime<App>) {
    rt.click(super::PAGES);
    rt.frame(STEP);
    rt.settle_all();
    rt.frame(STEP);
    assert!(shows(rt, "pages/popover"));
}

#[test]
fn a_page_is_switched_from_the_path_and_shown_whole() {
    let mut rt = pages();
    let second = editor(&rt).lists().pages[1].id.clone();
    // Its camera was left somewhere else.
    edit(&mut rt, |ed, _| {
        ed.set_page(second.clone());
        ed.fitted = true;
        ed.set_camera([-900., 4000.], 2.);
        ed.set_page(None);
    });
    let key = tick(&rt, 1);
    hover(&mut rt, &key);
    rt.click(super::preview::PIN);
    rt.frame(STEP);
    assert!(editor(&rt).nav.pinned);

    open_pages(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("pages/tile/main"), "the current page is where you start");
    assert!(texts(&rt, "4 frames") && texts(&rt, "2 frames") && texts(&rt, "Empty page"));
    assert!(!shows(&rt, "nav/preview"), "one thing at a time");
    let key = page_key(&rt, 1);
    rt.click(&key);
    rt.frame(STEP);
    let ed = editor(&rt);
    assert_eq!(ed.page, second);
    assert_eq!(ed.fit_camera(), Some((ed.pan, ed.zoom)), "not the camera it was left with");
    assert!(!ed.nav.popover_open() && !ed.nav.pinned && !ed.nav.previewing());
    assert_eq!(ticks(&rt), 2);

    // The sidebar and shortcuts still go back to the camera they left.
    edit(&mut rt, |ed, _| ed.set_camera([-50., -60.], 1.5));
    edit(&mut rt, |ed, _| ed.switch_page(None));
    edit(&mut rt, |ed, _| ed.switch_page(second));
    assert_eq!(camera(&rt), ([-50., -60.], 1.5));

    open_pages(&mut rt);
    let key = page_key(&rt, 2);
    rt.click(&key);
    rt.frame(STEP);
    assert!(!shows(&rt, "nav/scrubber") && shows(&rt, super::PAGES), "an empty page can be left again");
}

#[test]
fn the_page_picker_works_from_the_keyboard_and_gives_focus_back() {
    let mut rt = pages();
    let none = Mods::default();
    open_pages(&mut rt);
    for (key, to) in [(Key::Right, 1), (Key::Right, 2), (Key::Up, 0), (Key::Down, 2)] {
        press(&mut rt, key.clone(), none);
        rt.frame(STEP);
        assert_eq!(rt.presented_focus_key(), Some(page_key(&rt, to).as_str()), "{key:?}");
    }
    press(&mut rt, Key::Escape, none);
    rt.frame(STEP);
    assert!(!editor(&rt).nav.popover_open());
    assert_eq!(rt.presented_focus_key(), Some(super::PAGES));
    assert_eq!(editor(&rt).page, None);
}

#[test]
fn the_picker_is_not_the_page_settings_button() {
    let mut rt = pages();
    rt.click(super::PAGES);
    rt.frame(STEP);
    assert!(!editor(&rt).page_inspector);
    if cfg!(not(target_os = "macos")) {
        press(&mut rt, Key::Escape, Mods::default());
        assert!(shows(&rt, "titlebar/page"), "page colour and variables keep their own button");
        let (pages, settings) = (rect(&rt, super::PAGES).expect("pages"), rect(&rt, "titlebar/page").expect("settings"));
        assert!(pages[0] + pages[2] <= settings[0], "the picker comes first");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_hidden_title_bar_stays_while_its_page_picker_is_open() {
    let mut rt = pages();
    rt.update(|app, _| app.prefs.always_show_title_bar = false);
    rt.pointer_move(700., 500.);
    rt.frame(0.3);
    assert!(!shows(&rt, super::PAGES));
    rt.pointer_move(40., 40.);
    rt.frame(STEP);
    open_pages(&mut rt);
    rt.pointer_move(1000., 700.);
    rt.frame(0.3);
    rt.frame(STEP);
    assert!(crate::breadcrumb::picking(&rt.state) && shows(&rt, super::PAGES) && shows(&rt, "pages/popover"));
    press(&mut rt, Key::Escape, Mods::default());
    rt.frame(0.3);
    assert!(!crate::breadcrumb::picking(&rt.state));
}

#[test]
fn page_pictures_are_kept_until_the_document_changes() {
    let mut rt = pages();
    edit(&mut rt, |ed, _| ed.nav.connect(&(Arc::new(|| {}) as Arc<dyn Fn() + Send + Sync>)));
    let draw = |rt: &mut Runtime<App>| {
        for _ in 0..12 { rt.frame(STEP); }
        assert!(!editor(rt).nav.pages.drawing());
        editor(rt).nav.pages.generation()
    };
    assert_eq!(draw(&mut rt), 0, "none until they are looked at");
    open_pages(&mut rt);
    let drawn = draw(&mut rt);
    assert_eq!(drawn, 2, "one for each page that has something on it");
    let picture = |rt: &Runtime<App>, i: usize| {
        let ed = editor(rt);
        ed.page_thumbnail(&ed.lists().pages[i].id, super::pages::ART)
    };
    assert!(picture(&rt, 0).is_some() && picture(&rt, 1).is_some());
    press(&mut rt, Key::Escape, Mods::default());
    open_pages(&mut rt);
    assert_eq!(draw(&mut rt), drawn, "opening again draws nothing");

    edit(&mut rt, |ed, db| insert(ed, db, "<main style='position:absolute;left:0;top:900px;width:400px;height:300px;background:#c00'></main>"));
    assert!(picture(&rt, 1).is_none(), "an old one is never shown for the page as it is now");
    assert_eq!(draw(&mut rt), drawn + 2, "a new revision draws them again");
    assert!(picture(&rt, 0).is_some() && picture(&rt, 1).is_some());
}

#[test]
fn a_page_picture_shows_all_of_its_own_page() {
    let rt = pages();
    let ed = editor(&rt);
    let page = ed.lists().pages[1].id.clone();
    let prepared = sheet_render::lay_out_recorded(&ed.doc, &page, &ed.images);
    let pixels = sheet_render::capture::page_thumbnail(ed.doc.clone(), prepared, &page, (158., 101.), 6., 1., &ed.images)
        .expect("drawn").expect("not empty");
    let rgba = pixels.rgba();
    let (w, h) = pixels.size();
    // Two 400-wide frames 80 apart are both there, left and right of the gap between them.
    let ink = |x: u32| rgba[((h / 2 * w + x) * 4 + 3) as usize] > 128;
    assert!(ink(w / 4) && ink(w * 3 / 4) && !ink(w / 2), "{w}×{h}");
}

// ------------------------------------------------------------------------- One thing at a time

#[test]
fn menus_and_popovers_close_each_other_and_a_pinned_preview_comes_back() {
    let mut rt = pages();
    let key = tick(&rt, 1);
    hover(&mut rt, &key);
    rt.click(super::preview::PIN);
    rt.frame(STEP);
    rt.click(super::scrubber::COUNT);
    rt.frame(STEP);
    rt.settle_all();
    assert!(shows(&rt, super::grid::PANEL) && !shows(&rt, "nav/preview"));
    press(&mut rt, Key::Escape, Mods::default());
    rt.frame(STEP);
    assert!(shows(&rt, "nav/preview") && editor(&rt).nav.pinned, "it was only out of the way");

    rt.click("zoom/menu");
    rt.frame(STEP);
    rt.settle_all();
    assert!(rt.state.menu.is_some() && !shows(&rt, "nav/preview"));
    rt.update(|app, tx| super::scrubber::open_grid(app, tx));
    rt.frame(STEP);
    assert!(rt.state.menu.is_none() && editor(&rt).nav.popover_open());
    rt.update(|app, tx| super::pages::open(app, tx));
    rt.frame(STEP);
    assert!(matches!(editor(&rt).nav.open, Some(Popover::Pages)));
    rt.update(|app, _| crate::breadcrumb::pick_project(app, crate::breadcrumb::PROJECT));
    rt.frame(STEP);
    assert!(rt.state.menu.is_some() && !editor(&rt).nav.popover_open());
}

#[test]
fn escape_unpins_only_after_everything_it_already_did() {
    let mut rt = board(12, SIZE);
    let key = tick(&rt, 1);
    hover(&mut rt, &key);
    rt.click(super::preview::PIN);
    let (x, y) = middle(&rt);
    rt.pointer_move(x, y);
    rt.frame(STEP);
    let escape = |rt: &mut Runtime<App>| press(rt, Key::Escape, Mods::default());
    edit(&mut rt, |ed, _| ed.tool = Tool::Rect);
    escape(&mut rt);
    assert!(editor(&rt).tool == Tool::Select && editor(&rt).nav.pinned, "the tool first");
    rt.click("zoom/menu");
    rt.frame(STEP);
    escape(&mut rt);
    assert!(rt.state.menu.is_none() && editor(&rt).nav.pinned, "a menu first");
    let before = camera(&rt);
    escape(&mut rt);
    assert!(!editor(&rt).nav.previewing() && !editor(&rt).nav.pinned);
    assert_eq!(camera(&rt), before, "Escape never moves the camera");
}

#[test]
fn tabbing_along_the_ticks_previews_them_and_enter_goes() {
    let mut rt = board(4, SIZE);
    let key = tick(&rt, 1);
    rt.update({ let key = key.clone(); move |_, tx| tx.focus(key, true) });
    rt.frame(STEP);
    rt.frame(STEP);
    assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, 1)));
    press(&mut rt, Key::Tab, Mods::default());
    rt.frame(STEP);
    assert_eq!(editor(&rt).nav.peek, Some(frame(&rt, 2)));
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(editor(&rt).selected, Some(frame(&rt, 2)));
}

#[test]
fn the_preview_width_and_grid_columns_follow_the_canvas() {
    let canvas = |width, height| geometry::Canvas {
        flat: true, width, height, layers: 0., inspector: 0., floating: None, rulers: false, agents: 0., top: 46.,
    };
    let s = canvas(1400., 800.).dock(12, [46., 46.]).scrubber.expect("scrubber");
    assert_eq!(canvas(1400., 800.).preview(&s, true).width, 246.);
    assert_eq!(canvas(500., 800.).preview(&s, true).width, 218.);
    assert_eq!(canvas(1400., 490.).preview(&s, true).width, 220.);
    assert_eq!([404.9, 405.].map(super::grid::columns), [2, 3]);
}

#[test]
fn switching_pages_from_a_selected_frame_fits_the_wider_viewport() {
    let mut rt = pages();
    let first = frame(&rt, 0);
    edit(&mut rt, |ed, _| {
        ed.right_open = true;
        ed.select(Some(first));
    });
    settle(&mut rt);
    let narrow_canvas = editor(&rt).viewport[2];

    let second = editor(&rt).lists().pages[1].id.clone().expect("second page");
    open_pages(&mut rt);
    rt.click(&format!("pages/tile/{second}"));
    settle(&mut rt);

    assert!(editor(&rt).viewport[2] > narrow_canvas, "clearing selection closes the docked inspector");
    assert!(editor(&rt).fitted);
    assert_eq!(camera(&rt), editor(&rt).fit_camera().expect("fit camera"));
}

#[test]
fn reentering_an_interactive_frame_in_live_clears_the_navigation_override() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        insert(ed, db, concat!(
            "<main data-name='Interactive' style='position:absolute;left:0;top:0;width:400px;height:300px;background:#dde'><button>Go</button></main>",
            "<main data-name='Static' style='position:absolute;left:480px;top:0;width:400px;height:300px;background:#edd'><p>Note</p></main>",
            "<main data-name='Third' style='position:absolute;left:960px;top:0;width:400px;height:300px;background:#ded'><p>End</p></main>",
        ));
        ed.select(None);
        ed.fitted = false;
    });
    let mut rt = runtime(app, SIZE);
    rest(&mut rt);
    let interactive = frame(&rt, 0);
    let static_frame = frame(&rt, 1);

    rt.update(|app, tx| {
        let mut db_ed = |ed: &mut Editor, db: &sheet_db::Db| ed.enter_live_canvas(db, tx);
        app.with_editor(&mut db_ed);
    });
    rt.frame(STEP);
    rt.update({
        let interactive = interactive.clone();
        move |app, tx| if let Some(ed) = app.editor_mut() { ed.go_to_frame(interactive, tx); }
    });
    rest(&mut rt);
    assert_eq!(editor(&rt).current_frame(), Some(interactive.clone()));

    // Navigate to overview, then click directly back into the previously entered interactive frame.
    rt.update(|app, tx| if let Some(ed) = app.editor_mut() { ed.go_to_overview(tx); });
    rest(&mut rt);
    assert_eq!(editor(&rt).current_frame(), None);

    let [fx, fy, fw, fh] = editor(&rt).displayed_rect(&interactive).expect("rect");
    let [vx, vy, ..] = editor(&rt).viewport;
    let [px, py] = editor(&rt).pan;
    let zoom = editor(&rt).zoom;
    let sx = vx + px + (fx + fw * 0.5) * zoom;
    let sy = vy + py + (fy + fh * 0.5) * zoom;
    rt.pointer_down(sx, sy);
    rt.frame(STEP);
    rt.pointer_up(sx, sy);
    rt.frame(STEP);

    assert_eq!(editor(&rt).current_frame(), Some(interactive.clone()), "clicking the interactive frame restores it as current");
    assert_eq!(editor(&rt).frame_beside(false), Some(static_frame.clone()), "next frame steps from the re-entered frame");

    // Overview followed by hovering over the playable frame keeps overview; clicking its label activates it.
    rt.update(|app, tx| if let Some(ed) = app.editor_mut() { ed.go_to_overview(tx); });
    rest(&mut rt);
    assert_eq!(editor(&rt).current_frame(), None);
    rt.pointer_move(sx, sy);
    rt.frame(STEP);
    assert_eq!(editor(&rt).current_frame(), None, "hovering a playable frame does not clear the overview override");

    rt.click(&format!("frame-label/{interactive}"));
    rt.frame(STEP);
    assert_eq!(editor(&rt).current_frame(), Some(interactive), "clicking a playable frame title restores it as current");
    assert_eq!(editor(&rt).frame_beside(false), Some(static_frame), "next frame steps from the title-activated frame");
}

#[test]
fn deselect_cancels_design_flight_and_active_page_pick_resets_to_overview() {
    let mut rt = board(40, SIZE);
    let key = tick(&rt, 9);
    rt.click(&key);
    for _ in 0..4 { rt.frame(STEP); }
    assert!(editor(&rt).agent_motion.moving_camera());
    rt.update(|app, tx| { crate::Command::Deselect.run(app, tx); });
    rt.frame(STEP);
    assert!(!editor(&rt).agent_motion.moving_camera(), "deselect cancels an active Design flight");

    // Picking the active page from the page popover clears current-frame state and fits overview.
    let first = frame(&rt, 0);
    edit(&mut rt, |ed, _| ed.select(Some(first)));
    settle(&mut rt);
    open_pages(&mut rt);
    rt.click("pages/tile/main");
    settle(&mut rt);
    assert_eq!(editor(&rt).selected, None);
    assert!(editor(&rt).shows_overview());
}

#[test]
fn navigating_to_static_frame_or_overview_releases_live_input_focus() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        insert(ed, db, concat!(
            "<main data-name='Form' style='position:absolute;left:0;top:0;width:400px;height:300px;background:#dde'><input type='text' style='width:200px;height:40px'></main>",
            "<main data-name='Static' style='position:absolute;left:480px;top:0;width:400px;height:300px;background:#edd'><p>Note</p></main>",
            "<main data-name='Third' style='position:absolute;left:960px;top:0;width:400px;height:300px;background:#ded'><p>End</p></main>",
        ));
        ed.left_open = false;
        ed.select(None);
        ed.fitted = false;
    });
    let mut rt = runtime(app, SIZE);
    rest(&mut rt);
    let form = frame(&rt, 0);
    let static_frame = frame(&rt, 1);
    let third = frame(&rt, 2);

    rt.update(|app, tx| {
        let mut f = |ed: &mut Editor, db: &sheet_db::Db| ed.enter_live_canvas(db, tx);
        app.with_editor(&mut f);
    });
    rt.frame(STEP);
    rt.update({
        let form = form.clone();
        move |app, tx| if let Some(ed) = app.editor_mut() { ed.go_to_frame(form, tx); }
    });
    rest(&mut rt);

    // Click inside the input so Live holds focused prototype input state.
    let [fx, fy, ..] = editor(&rt).displayed_rect(&form).expect("rect");
    let [vx, vy, ..] = editor(&rt).viewport;
    let [px, py] = editor(&rt).pan;
    let zoom = editor(&rt).zoom;
    let (ix, iy) = (vx + px + (fx + 40.) * zoom, vy + py + (fy + 20.) * zoom);
    rt.pointer_down(ix, iy);
    rt.frame(STEP);
    rt.pointer_up(ix, iy);
    rt.frame(STEP);
    assert!(editor(&rt).prototype.as_ref().and_then(|p| p.focused.as_ref()).is_some(), "input focused in Live");

    // Navigate to static frame: prototype focus releases so pressing N steps to Third.
    rt.update({
        let static_frame = static_frame.clone();
        move |app, tx| if let Some(ed) = app.editor_mut() { ed.go_to_frame(static_frame, tx); }
    });
    rest(&mut rt);
    assert!(editor(&rt).prototype.as_ref().and_then(|p| p.focused.as_ref()).is_none());
    press(&mut rt, Key::Text("n".into()), Mods::default());
    rest(&mut rt);
    assert_eq!(editor(&rt).current_frame(), Some(third));
}

#[test]
fn opening_and_filtering_the_grid_scrolls_the_current_frame_into_view() {
    let mut rt = board(120, SIZE);
    let deep = frame(&rt, 90);
    edit(&mut rt, |ed, _| ed.select(Some(deep.clone())));
    settle(&mut rt);

    open_grid(&mut rt);
    settle(&mut rt);
    let tile_key = format!("nav/tile/{deep}");
    assert!(shows(&rt, &tile_key), "current frame tile scrolls into view on open");
    assert_eq!(rt.presented_focus_key(), Some(super::grid::SEARCH), "search keeps focus on large pages");

    // Switching to Comments (none match) and back to All reveals the current tile again.
    rt.click("nav/filter/comments");
    settle(&mut rt);
    assert!(!shows(&rt, &tile_key));
    rt.click(super::grid::ALL);
    settle(&mut rt);
    assert!(shows(&rt, &tile_key), "clearing the filter reveals the current frame again");
}
