use rune::{Key, KeyEvent, Runtime, WheelEvent};

use crate::{App, editor::Editor};
use super::Prototype;

fn editor(rt: &Runtime<App>) -> &Editor {
    rt.state.editor().expect("editor")
}

fn session(rt: &Runtime<App>) -> &Prototype {
    editor(rt).prototype.as_ref().expect("session")
}

fn point(rt: &Runtime<App>, id: &str) -> (f32, f32) {
    let ed = editor(rt);
    let [x, y, w, h] = ed.displayed_rect(id).expect("bounds");
    (ed.viewport[0] + ed.pan[0] + (x + w / 2.) * ed.zoom, ed.viewport[1] + ed.pan[1] + (y + h / 2.) * ed.zoom)
}

fn click(rt: &mut Runtime<App>, id: &str) {
    let (x, y) = point(rt, id);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

fn fixture() -> (Runtime<App>, [String; 3]) {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let id = app.editor().expect("editor").design.id.clone();
    let mut ids = Vec::new();
    app.with_editor(|ed, db| {
        assert!(!ed.live_canvas);
        for (name, html) in [
            ("Settings", "<input type='checkbox' style='position:absolute;left:45px;top:80px;width:50px;height:50px'>"),
            ("Search", "<input type='text' style='position:absolute;left:30px;top:80px;width:180px;height:36px'>"),
            ("About", "<div style='height:140px'>No controls</div>"),
        ] {
            ed.add_frame(db, 320., 460., name);
            let frame = ed.selected.clone().expect("new frame");
            assert!(ed.paste_html(db, html));
            ids.push(ed.index.children(&frame)[0].clone());
        }
        assert!(!ed.live_canvas, "authoring must not switch modes under the pointer");
    });
    app.close_tab(&id);
    app.open(&id);
    let mut rt = Runtime::new(app, crate::view, (1540., 960.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    (rt, ids.try_into().expect("three controls"))
}

#[test]
fn first_click_runs_in_place_and_session_state_follows_the_frame() {
    let (mut rt, [toggle, field, still]) = fixture();
    let ed = editor(&rt);
    assert!(ed.live_canvas && ed.prototype.is_none());
    let camera = (ed.viewport, ed.pan, ed.zoom);
    let revision = ed.revision();
    let saved = ed.doc.clone();
    let frame = ed.doc.nodes[&toggle].parent_id().expect("parent").to_owned();
    let before = ed.displayed_rect(&frame);
    click(&mut rt, &toggle);
    assert!(session(&rt).inline);
    assert!(session(&rt).render.as_ref().unwrap().0.element(&toggle).unwrap().attributes.contains_key("checked"));
    assert_eq!(editor(&rt).displayed_rect(&frame), before, "don't resize a phone on activation");
    assert!(rt.find(&format!("live/outline/{frame}")).is_some());
    assert!(rt.find("prototype/stop").is_none());
    for id in &saved.roots {
        assert!(rt.find(&format!("root/{id}")).is_some(), "all neighbours stay mounted");
    }
    click(&mut rt, &field);
    assert_eq!(session(&rt).focused.as_ref(), Some(&field));
    for key in ["f", " ", "z"] {
        rt.key(KeyEvent { key: Key::Text(key.into()), mods: Default::default() });
    }
    rt.frame(0.016);
    let (live, ..) = editor(&rt).live_frame(&field).expect("live");
    assert_eq!(live.element(&field).unwrap().attributes["value"], "f z");
    let (live, ..) = editor(&rt).live_frame(&toggle).expect("the frame it left keeps its state");
    assert!(live.element(&toggle).unwrap().attributes.contains_key("checked"));
    click(&mut rt, &still);
    assert!(session(&rt).focused.is_none());
    click(&mut rt, &toggle);
    let (live, ..) = editor(&rt).live_frame(&toggle).expect("live");
    assert!(!live.element(&toggle).unwrap().attributes.contains_key("checked"));
    let (live, ..) = editor(&rt).live_frame(&field).expect("live");
    assert_eq!(live.element(&field).unwrap().attributes["value"], "f z");
    rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
    rt.frame(0.016);
    let ed = editor(&rt);
    assert!(ed.prototype.is_none() && !ed.live_canvas);
    assert_eq!((ed.viewport, ed.pan, ed.zoom), camera);
    assert_eq!(ed.doc, saved);
    assert_eq!(ed.revision(), revision);
}

#[test]
fn a_neighbour_keeps_its_live_appearance_while_it_fades_out() {
    let (mut rt, [toggle, field, ..]) = fixture();
    click(&mut rt, &toggle);
    click(&mut rt, &field);
    let checked = |rt: &Runtime<App>| {
        let (_, styled, _) = editor(rt).live_frame(&toggle).unwrap();
        styled.nodes[styled.by_id[&toggle]].attributes.contains_key("checked")
    };
    assert!(checked(&rt));
    rt.click("canvas/maximize");
    rt.frame(0.06);
    assert!(editor(&rt).focus_motion.is_some());
    assert!(checked(&rt));
    rt.click("prototype/stop");
    rt.frame(0.35);
    assert!(checked(&rt));
}

#[test]
fn first_draw_keeps_the_frame_anchored_when_the_layers_panel_changes_width() {
    let (mut rt, [toggle, ..]) = fixture();
    crate::workflow_tests::show_layers(&mut rt);
    rt.settle_all();
    rt.frame(0.016);
    click(&mut rt, &toggle);
    let root = format!("root/{}", session(&rt).current);
    for action in ["canvas/maximize", "prototype/stop"] {
        rt.frame(0.4);
        let before = rt.find(&root).expect("frame before");
        let (x, y) = rt.find(action).expect("button");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        let after = rt.find(&root).expect("first frame");
        assert!((before.0 - after.0).abs() <= 1., "{action}: {before:?} -> {after:?}");
        assert!(editor(&rt).focus_motion.is_some());
    }
}

#[test]
fn focus_motion_reverses_from_the_displayed_position_and_respects_reduce_motion() {
    let (mut rt, [toggle, ..]) = fixture();
    click(&mut rt, &toggle);
    let frame = session(&rt).current.clone();
    let root = format!("root/{frame}");
    let screen_x = |rt: &Runtime<App>| rt.presented(&root).expect("presented frame").0[0];
    let initial = screen_x(&rt);
    let camera = editor(&rt).editing_camera();
    rt.click("canvas/maximize");
    rt.frame(0.055);
    let mid = screen_x(&rt);
    let ed = editor(&rt);
    let [x, ..] = ed.displayed_rect(&frame).unwrap();
    let goal = ed.viewport[0] + ed.pan[0] + x * ed.zoom;
    assert!(initial < mid && mid < goal, "{initial} -> {mid} -> {goal}");
    assert_eq!(ed.editing_camera(), camera);
    rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
    rt.frame(0.);
    assert!((screen_x(&rt) - mid).abs() < 1., "reversed at {mid} to {}", screen_x(&rt));
    rt.frame(0.3);
    assert!(editor(&rt).focus_motion.is_none());
    assert!((screen_x(&rt) - initial).abs() < 0.1);
    rt.update(|app, tx| {
        app.editor().unwrap().agent_motion.reduced.set(true);
        app.toggle_play(tx);
        let ed = app.editor().unwrap();
        assert!(ed.presenting() && ed.focus_motion.is_none());
        assert_eq!(ed.live_pan.get(), ed.pan);
        assert_eq!(ed.live_zoom.get(), ed.zoom);
    });
}

#[test]
fn maximize_stays_clear_of_the_mode_switch_and_leaves_with_the_frame() {
    let (mut rt, [toggle, ..]) = fixture();
    click(&mut rt, &toggle);
    let ed = editor(&rt);
    let [x, y, w, ..] = ed.displayed_rect(&session(&rt).current).unwrap();
    let [vx, vy, vw, ..] = ed.viewport;
    let dx = vw - 18. - ed.pan[0] - (x + w) * ed.zoom;
    let dy = -50. - ed.pan[1] - y * ed.zoom;
    rt.wheel_event(WheelEvent::new(dx, dy).at(vx + 5., vy + 120.));
    rt.frame(0.016);
    let ([_, top, ..], _) = rt.presented("canvas/maximize").expect("visible expand");
    let ([_, y, _, h], _) = rt.presented("canvas/mode").expect("switch");
    assert!(top >= y + h, "controls overlap at {top} and {}", y + h);
    rt.wheel_event(WheelEvent::new(w + 80., 0.).at(vx + 5., vy + 120.));
    rt.frame(0.016);
    assert!(rt.find("canvas/maximize").is_none());
    rt.wheel_event(WheelEvent::new(-w - 80., 0.).at(vx + 5., vy + 120.));
    rt.frame(0.016);
    assert!(rt.find("canvas/maximize").is_some());
}

#[test]
fn sliding_the_mode_thumb_previews_the_choice_until_release() {
    let (mut rt, [toggle, ..]) = fixture();
    click(&mut rt, &toggle);
    let (right, y) = rt.find("canvas/mode/live").unwrap();
    let (left, _) = rt.find("canvas/mode/design").unwrap();
    rt.pointer_move(right, y);
    rt.pointer_down(right, y);
    let middle = (right + left) * 0.5;
    rt.pointer_move(middle, y);
    rt.frame(0.016);
    let (thumb, _) = rt.find("canvas/mode/pill").expect("sliding thumb");
    assert!((middle - thumb).abs() < 1., "thumb {thumb} should follow pointer at {middle}");
    rt.pointer_move(left, y);
    rt.frame(0.016);
    assert!(editor(&rt).live_canvas);
    rt.cancel_pointer();
    rt.frame(0.22);
    assert!(editor(&rt).mode_drag.is_none());
    assert!(session(&rt).render.as_ref().unwrap().0.element(&toggle).unwrap().attributes.contains_key("checked"));
    rt.pointer_move(right, y);
    rt.pointer_down(right, y);
    rt.pointer_move(left, y);
    rt.pointer_up(left, y);
    rt.frame(0.22);
    assert!(!editor(&rt).live_canvas && editor(&rt).prototype.is_none());
    assert!((rt.find("canvas/mode/pill").unwrap().0 - left).abs() < 1.);
}

#[test]
fn maximize_restores_the_live_session_and_design_reenables_authoring() {
    let (mut rt, [toggle, ..]) = fixture();
    assert!(rt.find("canvas/mode/live").is_some());
    assert!(rt.find("canvas/maximize").is_none());
    click(&mut rt, &toggle);
    let ed = editor(&rt);
    let camera = (ed.pan, ed.zoom);
    let original = ed.doc.clone();
    rt.click("canvas/maximize");
    rt.frame(0.35);
    assert!(editor(&rt).presenting());
    assert!(rt.find("canvas/mode").is_none());
    assert!(session(&rt).render.as_ref().unwrap().0.element(&toggle).unwrap().attributes.contains_key("checked"));
    rt.click("prototype/stop");
    rt.frame(0.35);
    assert!(session(&rt).inline);
    assert_eq!((editor(&rt).pan, editor(&rt).zoom), camera);
    assert!(session(&rt).render.as_ref().unwrap().0.element(&toggle).unwrap().attributes.contains_key("checked"));
    rt.click("canvas/mode/design");
    assert!(editor(&rt).prototype.is_none() && !editor(&rt).live_canvas);
    click(&mut rt, &toggle);
    assert!(editor(&rt).selected.is_some());
    assert_eq!(editor(&rt).doc, original);
    rt.click("canvas/mode/live");
    assert!(editor(&rt).live_canvas);
    assert!(rt.find("resize:11").is_none());
    assert!(session(&rt).render.as_ref().unwrap().0.element(&toggle).unwrap().attributes.get("checked").is_none());
}

#[test]
fn scrolling_an_inline_list_stops_at_its_edge_without_panning_the_canvas() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut list = String::new();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 760., 460., "Account");
        let frame = ed.selected.clone().expect("frame");
        assert!(ed.paste_html(db, "<div style='overflow-y:scroll;width:240px;height:120px'><div style='height:480px'>Entries</div></div>"));
        list = ed.index.children(&frame)[0].clone();
        ed.select(Some(frame));
    });
    let mut rt = Runtime::new(app, crate::view, (1440., 960.), rune::Env::default());
    rt.frame(0.);
    rt.update(|app, tx| app.with_editor(|ed, db| ed.enter_live_canvas(db, tx)));
    rt.frame(0.016);
    let (x, y) = point(&rt, &list);
    let pan = editor(&rt).pan;
    for _ in 0..2 {
        rt.wheel_event(WheelEvent::new(0., -520.).at(x, y));
        rt.frame(0.016);
        assert_eq!(session(&rt).scroll[&list][1], 360.);
        assert_eq!(editor(&rt).pan, pan);
    }
}

#[test]
fn release_is_captured_and_canvas_navigation_does_not_edit_or_reset() {
    let (mut rt, [toggle, field, still]) = fixture();
    let (x, y) = point(&rt, &toggle);
    let (x2, y2) = point(&rt, &field);
    let ed = editor(&rt);
    let start = ed.pan;
    let revision = ed.revision();
    rt.pointer_down(x, y);
    rt.pointer_move(x2, y2);
    rt.pointer_up(x2, y2);
    rt.frame(0.016);
    assert!(session(&rt).active.is_none());
    assert!(session(&rt).render.as_ref().unwrap().0.element(&toggle).unwrap().attributes.get("checked").is_none());
    let (x, y) = point(&rt, &still);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 24., y + 37.);
    rt.pointer_up(x + 24., y + 37.);
    rt.frame(0.016);
    let ed = editor(&rt);
    assert_eq!(ed.pan, [start[0] + 24., start[1] + 37.]);
    assert_eq!(ed.editing_camera(), Some((None, ed.pan, ed.zoom)));
    rt.wheel_event(WheelEvent::new(0., 28.).at(x, y));
    rt.frame(0.016);
    assert_eq!(editor(&rt).pan[1], start[1] + 65.);
    assert_eq!(editor(&rt).revision(), revision);
}

fn control_scene(html: &str, size: (f32, f32)) -> (Runtime<App>, [String; 2]) {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut ids = Vec::new();
    app.with_editor(|ed, db| {
        ed.add_frame(db, size.0, size.1, "First");
        let frame = ed.selected.clone().expect("frame");
        assert!(ed.paste_html(db, html));
        ids.push(ed.index.children(&frame)[0].clone());
        ids.insert(0, frame);
    });
    let mut rt = Runtime::new(app, crate::view, (1540., 960.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    (rt, ids.try_into().expect("frame and layer"))
}

#[test]
fn an_action_restyles_its_target_in_another_frame() {
    use sheet_model::{Operation, Transaction, interactions::{Action, Interaction, Transition, Trigger}};

    let (mut rt, [first, button]) = control_scene("<style>.lamp[data-state=on]{opacity:.4}</style><button class='lamp' style='position:absolute;left:40px;top:80px;width:120px;height:40px'>Turn on</button>", (320., 460.));
    let mut second = String::new();
    let mut lamp = String::new();
    rt.state.with_editor(|ed, db| {
        ed.add_frame(db, 320., 460., "Second");
        second = ed.selected.clone().expect("frame");
        assert!(ed.paste_html(db, "<div class='lamp' style='height:80px'>Lamp</div>"));
        lamp = ed.index.children(&second)[0].clone();
    });
    let opacity = |rt: &Runtime<App>, id: &str| {
        let ed = editor(rt);
        let styled = ed.live_frame(id).map_or(&ed.styled, |(_, styled, _)| styled);
        styled.nodes[styled.by_id[id]].style.opacity
    };
    // What the canvas repaints: the page, or only the frames drawn over it.
    let painted = |rt: &Runtime<App>, id: &str| {
        let ed = editor(rt);
        let frame = super::super::frame_for(&ed.doc, id).expect("frame");
        (ed.canvas_gen, session(rt).overlay(&frame).map(|(generation, _)| generation))
    };
    // Navigating refreshes twice, and a change to the frame it leaves must be redrawn as well.
    for (navigate, target) in [(false, &lamp), (true, &button)] {
        rt.state.with_editor(|ed, db| {
            ed.leave_live_canvas();
            let click = |id: &str, action| Interaction { id: id.into(), trigger: Trigger::Click, action };
            let mut interactions = vec![click("on", Action::SetAttribute { target: target.clone(), name: "data-state".into(), value: Some("on".into()) })];
            if navigate { interactions.push(click("go", Action::Navigate { frame: second.clone(), transition: Transition::Instant })); }
            ed.transact(db, Transaction::new("Link", vec![Operation::InteractionSet { id: button.clone(), interactions }]));
        });
        rt.update(|app, tx| app.with_editor(|ed, db| ed.enter_live_canvas(db, tx)));
        rt.update(|app, tx| app.with_editor(|ed, _| ed.activate_inline(first.clone(), tx)));
        rt.frame(0.016);
        assert_eq!(opacity(&rt, target), 1.);
        // Hovering first leaves only the click to redraw the page.
        let (x, y) = point(&rt, &button);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        let drawn = painted(&rt, target);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(opacity(&rt, target), 0.4);
        assert_ne!(painted(&rt, target), drawn, "the other frame must be redrawn");
        assert_eq!(session(&rt).current, if navigate { second.clone() } else { first.clone() });
    }
}

#[test]
fn returning_to_the_canvas_clamps_scroll_to_the_authored_frame() {
    let (mut rt, [frame, _]) = control_scene("<div style='height:2000px;flex-shrink:0'><input type='checkbox'></div>", (402., 2000.));
    rt.update(|app, tx| app.with_editor(|ed, db| ed.enter_live_canvas(db, tx)));
    rt.update(|app, tx| app.with_editor(|ed, _| ed.activate_inline(frame.clone(), tx)));
    rt.frame(0.016);
    rt.click("canvas/maximize");
    rt.frame(0.4);
    let (x, y) = {
        let ed = editor(&rt);
        (ed.viewport[0] + ed.viewport[2] / 2., ed.viewport[1] + ed.viewport[3] / 2.)
    };
    rt.wheel_event(WheelEvent::new(0., -300.).at(x, y));
    rt.frame(0.016);
    assert!(session(&rt).scroll[&frame][1] > 0., "a maximized phone scrolls");
    rt.click("prototype/stop");
    rt.frame(0.4);
    let play = session(&rt);
    assert!(play.inline);
    assert_eq!(play.scroll[&frame], [0., 0.]);
    let (_, _, layout) = play.render.as_ref().unwrap();
    let root = &layout.boxes[layout.by_node[&frame]];
    assert_eq!(layout.boxes[root.children[0]].rect[1], root.rect[1], "the top of the content is back");
}

#[test]
fn live_and_maximized_eligibility_use_their_own_viewports() {
    for (query, live) in [("min-width:600px", true), ("max-width:599px", false)] {
        let html = format!("<style>@media ({query}){{.tile:hover{{opacity:.4}}}}</style><div class='tile' style='height:80px'>Tile</div>");
        let (rt, [frame, _]) = control_scene(&html, (402., 874.));
        let ed = editor(&rt);
        assert!(ed.has_playable_frames(), "Live is offered on every phone screen");
        assert_eq!(ed.opens_live(), live, "{query}");
        assert_eq!(ed.can_play(&frame, &frame), !live, "{query}");
    }
}

#[test]
fn frame_and_tab_shortcuts_work_in_live_mode_unless_a_field_has_focus() {
    let (mut rt, [_, field, still]) = fixture();
    let press = |rt: &mut Runtime<App>, key: Key, mods: rune::Mods| {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.016);
    };
    let none = rune::Mods::default();
    click(&mut rt, &field);
    press(&mut rt, Key::Text("n".into()), none);
    assert!(editor(&rt).live_canvas);
    assert_eq!(session(&rt).render.as_ref().unwrap().0.element(&field).unwrap().attributes["value"], "n");
    click(&mut rt, &still);
    let before = editor(&rt).current_frame();
    press(&mut rt, Key::Text("n".into()), none);
    let ed = editor(&rt);
    assert!(ed.live_canvas && ed.selected.is_none(), "going to another frame keeps Live running");
    assert!(ed.current_frame().is_some() && ed.current_frame() != before);

    let first = editor(&rt).design.id.clone();
    rt.state.create();
    let second = editor(&rt).design.id.clone();
    assert_ne!(first, second);
    rt.state.open(&first);
    rt.update(|app, tx| app.with_editor(|ed, db| ed.enter_live_canvas(db, tx)));
    assert!(editor(&rt).live_canvas);
    press(&mut rt, Key::Tab, rune::Mods { ctrl: true, ..none });
    assert_eq!(editor(&rt).design.id, second);
}

#[test]
fn an_animation_that_shortens_a_list_moves_its_content_but_keeps_the_scroll_position() {
    let (mut rt, [frame, list]) = control_scene("<div style='overflow-y:scroll;width:240px;height:120px'>
        <style>@keyframes shrink{from{height:480px}to{height:100px}}</style>
        <div style='height:480px;animation:shrink 10s linear infinite'>Entries</div></div>", (760., 460.));
    rt.update(|app, tx| app.with_editor(|ed, db| ed.enter_live_canvas(db, tx)));
    rt.update(|app, tx| app.with_editor(|ed, _| ed.activate_inline(frame.clone(), tx)));
    rt.frame(0.016);
    let (x, y) = point(&rt, &list);
    rt.wheel_event(WheelEvent::new(0., -520.).at(x, y));
    rt.frame(0.016);
    assert_eq!(session(&rt).scroll[&list][1], 360.);
    for _ in 0..5 { rt.frame(1.); }
    let play = session(&rt);
    let (_, _, layout) = play.render.as_ref().unwrap();
    let list_box = &layout.boxes[layout.by_node[&list]];
    let entries = layout.boxes[*list_box.children.last().unwrap()].rect;
    let list_rect = list_box.rect;
    assert!(entries[3] < 400. && entries[3] > 120., "halfway: {entries:?}");
    let gap = (entries[1] + entries[3]) - (list_rect[1] + list_rect[3]);
    assert!(gap.abs() < 1., "the end of the content meets the end of the list, not {gap}");
    assert_eq!(play.scroll[&list][1], 360.);
}

/// Two frames on an added page. Clicking the button in the first runs `action`.
fn linked_frames(second: &str, action: impl FnOnce(&str) -> sheet_model::interactions::Action) -> (Runtime<App>, String, [String; 2]) {
    use sheet_model::{Operation, Transaction, interactions::{Interaction, Trigger}};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut button = String::new();
    let mut other = Vec::new();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        for html in ["<button style='position:absolute;left:40px;top:80px;width:120px;height:40px'>Go</button>", second] {
            ed.add_frame(db, 320., 460., "Frame");
            let frame = ed.selected.clone().expect("frame");
            assert!(ed.paste_html(db, html));
            let layer = ed.index.children(&frame)[0].clone();
            if button.is_empty() { button = layer; } else { other = vec![frame, layer]; }
        }
        ed.transact(db, Transaction::new("Link", vec![Operation::InteractionSet { id: button.clone(), interactions: vec![
            Interaction { id: "go".into(), trigger: Trigger::Click, action: action(&other[0]) },
        ] }]));
        ed.select(None);
    });
    let mut rt = Runtime::new(app, crate::view, (1540., 960.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.update(|app, tx| app.with_editor(|ed, db| ed.enter_live_canvas(db, tx)));
    rt.frame(0.016);
    (rt, button, other.try_into().expect("second frame"))
}

#[test]
fn a_mode_action_restyles_the_other_frames_on_its_page() {
    let (mut rt, button, [_, tile]) = linked_frames(
        "<style>[data-theme='night'] .tile{opacity:.4}</style><div class='tile' style='height:80px'>Tile</div>",
        |_| sheet_model::interactions::Action::SetVariableMode { mode: "night".into() });
    let (x, y) = point(&rt, &button);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let drawn = editor(&rt).canvas_gen;
    rt.pointer_up(x, y);
    rt.frame(0.016);
    let (_, styled, _) = session(&rt).render.as_ref().unwrap();
    assert_eq!(styled.nodes[styled.by_id[&tile]].style.opacity, 0.4);
    assert_ne!(editor(&rt).canvas_gen, drawn);
}

#[test]
fn a_frame_enabled_by_an_action_can_be_used() {
    let (mut rt, button, [frame, toggle]) = linked_frames(
        "<input type='checkbox' style='position:absolute;left:45px;top:80px;width:50px;height:50px'>",
        |frame| sheet_model::interactions::Action::SetAttribute { target: frame.into(), name: "disabled".into(), value: None });
    rt.state.with_editor(|ed, db| {
        ed.transact(db, sheet_model::Transaction::new("Disable", vec![sheet_model::Operation::NodePatch {
            id: frame.clone(),
            patch: sheet_model::ops::NodePatch::Element { tag: None, attributes: [("disabled".into(), Some(String::new()))].into(), styles: Default::default() },
        }]));
    });
    rt.frame(0.016);
    assert!(!editor(&rt).playable_root(&frame));
    click(&mut rt, &toggle);
    assert!(editor(&rt).prototype.is_none(), "it is disabled until the action runs");
    click(&mut rt, &button);
    assert!(editor(&rt).playable_root(&frame));
    click(&mut rt, &toggle);
    assert_eq!(session(&rt).current, frame);
    assert!(session(&rt).render.as_ref().unwrap().0.element(&toggle).unwrap().attributes.contains_key("checked"));
}

#[test]
fn a_tall_phone_without_controls_only_plays_maximized() {
    for (height, content, live) in [(2000., 2000, false), (500., 600, true)] {
        let (rt, [frame, _]) = control_scene(&format!("<div style='height:{content}px;flex-shrink:0'>Story</div>"), (402., height));
        let ed = editor(&rt);
        assert_eq!(ed.opens_live(), live, "{height}");
        assert!(ed.can_play(&frame, &frame), "{height}");
    }
}

#[test]
fn hovering_a_frame_restyles_others_through_siblings_or_the_page() {
    for css in ["div:hover + div{opacity:.4}", "[data-sheet-page]:hover > :nth-child(2){opacity:.4}"] {
        let (mut rt, button, [frame, _]) = linked_frames(
            &format!("<style>{css}</style><div style='height:80px'>Tile</div>"),
            |frame| sheet_model::interactions::Action::ScrollTo { target: frame.into() });
        let (x, y) = point(&rt, &button);
        rt.pointer_move(x, y);
        rt.frame(0.016);
        let (_, styled, _) = session(&rt).whole_page().expect("the frames run together");
        assert_eq!(styled.nodes[styled.by_id[&frame]].style.opacity, 0.4, "{css}");
    }
}

/// Two phone screens on an added page, in a file whose rules read siblings and containers.
fn screens() -> (Runtime<App>, [String; 2], [Vec<String>; 2]) {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut frames = Vec::new();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        let page = ed.page.clone();
        let screen = |x: usize| format!("<main class='screen' style='position:absolute;left:{x}px;top:0;width:390px;height:800px'>{}</main>",
            "<div class='row'><p>Row</p><input type='checkbox' style='width:20px;height:20px'></div>".repeat(3));
        let html = format!("<style>.screen{{container-type:inline-size;background:#fff}}.row{{height:60px;background:#eee}}.row + .row{{margin-top:8px}}
            .row:hover{{background:#0000ff}}@container (min-width:300px){{.row{{height:70px}}}}</style>{}{}", screen(0), screen(440));
        let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: page.as_deref() }).expect("html");
        ed.transact(db, sheet_model::Transaction::new("Screens", plan.operations));
        frames = ed.index.children(page.as_deref().expect("page")).to_vec();
    });
    let mut rt = Runtime::new(app, crate::view, (1540., 960.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.settle_all();
    rt.click("canvas/mode/live");
    rt.frame(0.4);
    rt.settle_all();
    let rows = frames.iter().map(|f| editor(&rt).index.children(f).to_vec()).collect::<Vec<_>>();
    (rt, frames.try_into().expect("two"), rows.try_into().expect("two"))
}

#[test]
fn a_live_frame_runs_alone_whatever_its_page_and_rules() {
    let (mut rt, frames, rows) = screens();
    let before = (editor(&rt).layout.clone(), editor(&rt).styled.clone());
    let checkbox = |rt: &Runtime<App>, row: &str| editor(rt).index.children(row)[1].clone();
    let first = checkbox(&rt, &rows[0][1]);
    click(&mut rt, &first);
    rt.settle_all();
    let ed = editor(&rt);
    let (doc, styled, layout) = ed.live_frame(&first).expect("live").clone();
    assert!(session(&rt).whole_page().is_none(), "sibling rules and containers stay inside a frame");
    assert!(doc.nodes.len() < ed.doc.nodes.len() && !layout.by_node.contains_key(&frames[1]));
    for row in &rows[0] {
        assert_eq!(layout.boxes[layout.by_node[row]].rect, ed.layout.boxes[ed.layout.by_node[row]].rect);
    }
    let blue = |styled: &sheet_css::StyledTree, id: &str| styled.nodes[styled.by_id[id]].style.background_color.to_hex() == "#0000ff";
    assert!(blue(&styled, &rows[0][1]) && !blue(&styled, &rows[0][2]));
    assert!(std::sync::Arc::ptr_eq(&before.0, &ed.layout) && std::sync::Arc::ptr_eq(&before.1, &ed.styled), "the page itself never lays out again");
    let painted = ed.canvas_gen;

    let second = checkbox(&rt, &rows[1][0]);
    click(&mut rt, &second);
    rt.settle_all();
    let ed = editor(&rt);
    assert_eq!(session(&rt).current, frames[1]);
    assert_eq!(ed.canvas_gen, painted, "moving to another frame repaints only the two");
    for id in [&first, &second] {
        let (doc, ..) = ed.live_frame(id).expect("both keep their state");
        assert!(doc.element(id).expect("box").attributes.contains_key("checked"));
    }
    let (_, styled, _) = ed.live_frame(&first).expect("rested");
    assert!(!blue(styled, &rows[0][1]), "the pointer left it");
}

#[test]
fn pointing_at_a_frame_starts_it_without_taking_focus_or_the_wheel() {
    let (mut rt, frames, rows) = screens();
    let (x, y) = point(&rt, &rows[0][1]);
    rt.pointer_move(x, y);
    rt.frame(0.016);
    let blue = |rt: &Runtime<App>, id: &str| {
        let (_, styled, _) = editor(rt).live_frame(id).expect("live");
        styled.nodes[styled.by_id[id]].style.background_color.to_hex() == "#0000ff"
    };
    assert!(blue(&rt, &rows[0][1]), "hover shows before any click");
    assert!(session(&rt).entered.is_none());
    let (x, y) = point(&rt, &rows[1][2]);
    rt.pointer_move(x, y);
    rt.frame(0.016);
    assert!(session(&rt).current == frames[1] && blue(&rt, &rows[1][2]));

    let checkbox = editor(&rt).index.children(&rows[0][0])[1].clone();
    click(&mut rt, &checkbox);
    assert_eq!(session(&rt).entered.as_ref(), Some(&frames[0]));
    if session(&rt).focused.is_some() {
        rt.pointer_move(x, y);
        rt.frame(0.016);
        assert_eq!(session(&rt).current, frames[0], "a focused control keeps its frame");
    }
}

#[test]
fn a_still_phone_screen_offers_live_but_opens_in_design() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let id = app.editor().expect("editor").design.id.clone();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 390., 844., "Phone");
        assert!(ed.paste_html(db, "<div style='height:140px'>Nothing to press yet</div>"));
    });
    app.close_tab(&id);
    app.open(&id);
    let mut rt = Runtime::new(app, crate::view, (1540., 960.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.settle_all();
    assert!(!editor(&rt).live_canvas);
    rt.click("canvas/mode/live");
    rt.frame(0.4);
    assert!(editor(&rt).live_canvas);
    let text = editor(&rt).index.children(editor(&rt).page_frames().next().expect("phone"))[0].clone();
    click(&mut rt, &text);
    assert!(session(&rt).inline && editor(&rt).live_frame(&text).is_some());
    rt.click("canvas/mode/design");
    rt.frame(0.8);
    assert!(!editor(&rt).live_canvas && editor(&rt).prototype.is_none());
}

/// Two overlapping frames where a button in the first, `under`, toggles `class` on it.
fn overlapping(css: &str) -> (Runtime<App>, String, [String; 2]) {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut found = None;
    app.with_editor(|ed, db| {
        let html = format!("<style>.on{{{css}}}</style>
            <main style='position:absolute;left:0;top:0;z-index:0;width:400px;height:400px;background:#fff'><button style='width:80px;height:40px'>Go</button></main>
            <main style='position:absolute;left:200px;top:0;z-index:1;width:400px;height:400px;background:#eee'></main>");
        let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("html");
        ed.transact(db, sheet_model::Transaction::new("Frames", plan.operations));
        let frames: [String; 2] = ed.doc.visible_roots(&None).try_into().expect("two");
        let button = ed.index.children(&frames[0])[0].clone();
        ed.transact(db, sheet_model::Transaction::new("Toggle", vec![sheet_model::Operation::InteractionSet { id: button.clone(), interactions: vec![
            sheet_model::interactions::Interaction {
                id: "go".into(),
                trigger: sheet_model::interactions::Trigger::Click,
                action: sheet_model::interactions::Action::ToggleClass { target: frames[0].clone(), class: "on".into() },
            },
        ] }]));
        found = Some((button, frames));
    });
    let (button, frames) = found.expect("frames");
    let mut rt = Runtime::new(app, crate::view, (1540., 960.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.settle_all();
    if !editor(&rt).live_canvas { rt.click("canvas/mode/live"); rt.frame(0.4); }
    rt.settle_all();
    (rt, button, frames)
}

#[test]
fn a_frame_that_changes_its_place_runs_with_the_page() {
    let (mut rt, button, frames) = overlapping("z-index:2 !important");
    assert_eq!(editor(&rt).frame_at([300., 200.]).as_ref(), Some(&frames[1]));
    click(&mut rt, &button);
    assert!(session(&rt).whole_page().is_some());
    assert_eq!(editor(&rt).frame_at([300., 200.]).as_ref(), Some(&frames[0]), "it is in front now");
    click(&mut rt, &button);
    assert!(session(&rt).whole_page().is_none(), "back in place, it runs alone");
    assert_eq!(editor(&rt).frame_at([300., 200.]).as_ref(), Some(&frames[1]));

    let (mut rt, button, frames) = overlapping("animation:raised 2s infinite}@keyframes raised{from,to{z-index:2}");
    click(&mut rt, &button);
    rt.frame(0.2);
    assert!(session(&rt).whole_page().is_some());
    assert_eq!(editor(&rt).frame_at([300., 200.]).as_ref(), Some(&frames[0]), "its animation raises it");
    let started: Vec<f64> = session(&rt).animations.values().map(|track| track.start).collect();
    rt.frame(0.2);
    assert_eq!(session(&rt).animations.values().map(|track| track.start).collect::<Vec<_>>(), started);

    let (mut rt, button, _) = overlapping("position:static !important");
    click(&mut rt, &button);
    assert!(session(&rt).whole_page().is_some());

    let (mut rt, button, _) = overlapping("background:#f00 !important");
    click(&mut rt, &button);
    assert!(session(&rt).whole_page().is_none());
}

#[test]
fn a_still_tablet_screen_offers_live_but_opens_in_design() {
    for (size, offered) in [((744., 1133.), true), ((1024., 1366.), true), ((800., 3000.), false), ((1440., 900.), false)] {
        let (rt, _) = control_scene("<div style='height:140px'>Still</div>", size);
        assert_eq!((editor(&rt).has_playable_frames(), editor(&rt).opens_live()), (offered, false), "{size:?}");
    }
}

#[test]
fn a_scrolled_phone_stays_clipped_while_the_page_runs_whole() {
    let (mut rt, frames, _) = screens();
    rt.state.with_editor(|ed, db| {
        let html = "<div style='height:2000px;flex-shrink:0'>Long</div>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: Some(&frames[1]) }).expect("html");
        ed.transact(db, sheet_model::Transaction::new("Long", plan.operations));
    });
    rt.frame(0.016);
    let checkbox = |rt: &Runtime<App>, frame: &str| editor(rt).index.children(&editor(rt).index.children(frame)[0])[1].clone();
    let second = checkbox(&rt, &frames[1]);
    click(&mut rt, &second);
    rt.state.with_editor(|ed, _| {
        let mut play = ed.prototype.take().expect("session");
        play.scroll.insert(frames[1].clone(), [0., 120.]);
        play.refresh(ed, 1.);
        ed.prototype = Some(play);
    });
    let first = checkbox(&rt, &frames[0]);
    click(&mut rt, &first);
    rt.state.with_editor(|ed, _| {
        let mut play = ed.prototype.take().expect("session");
        assert!(play.whole_page().is_none());
        play.placed.insert(frames[0].clone(), vec![("z-index", "9".into())]);
        play.refresh(ed, 2.);
        let (_, styled, _) = play.whole_page().expect("it moved in front");
        assert_eq!(styled.nodes[styled.by_id[&frames[1]]].style.overflow_y, sheet_css::style::Overflow::Scroll);
        assert_eq!(play.scroll[&frames[1]], [0., 120.]);
        ed.prototype = Some(play);
    });
}

#[test]
fn live_recognizes_every_expo_preset_even_with_the_casing_off() {
    use sheet_model::frames::FRAME_PRESET_GROUPS;
    for group in FRAME_PRESET_GROUPS.iter().filter(|g| matches!(g.id, "phone" | "tablet")) {
        for &preset in group.presets {
            let mut app = App::init_at(":memory:".into(), true);
            app.create();
            app.with_editor(|ed, db| {
                ed.add_preset_frame(db, preset, false);
                let frame = ed.selected.clone().expect("frame");
                ed.select(None);
                assert!(sheet_server::mobile::available(&ed.doc, &ed.styled, &ed.layout, Some(&frame)));
                assert!(ed.has_playable_frames() && !ed.opens_live(), "{}", preset.name);
                let device = if group.id == "phone" { crate::prototype::Device::Phone } else { crate::prototype::Device::Tablet };
                assert_eq!(ed.screen_device(&frame), Some(device), "{}", preset.name);
            });
        }
    }
}

#[test]
fn an_uncased_pixel_tablet_scrolls_from_a_selected_child_in_live_and_maximized() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        let preset = sheet_model::frames::find_preset("Google Pixel Tablet").unwrap();
        ed.add_preset_frame(db, preset, false);
        assert!(ed.paste_html(db, "<div style='height:1400px'>Feed</div>"));
    });
    let mut rt = Runtime::new(app, crate::view, (1540., 960.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    let child = editor(&rt).selected.clone();
    let camera = editor(&rt).editing_camera();
    rt.click("canvas/mode/live");
    rt.frame(0.25);
    let frame = session(&rt).current.clone();
    for target in ["inline", "maximized"] {
        let (x, y) = point(&rt, &frame);
        let before = session(&rt).scroll.get(&frame).map_or(0., |p| p[1]);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 70.);
        rt.pointer_up(x, y - 70.);
        rt.frame(0.016);
        assert!(session(&rt).scroll[&frame][1] > before, "{target}");
        if target == "inline" { rt.click("canvas/maximize"); rt.frame(0.4); }
    }
    rt.click("prototype/stop");
    rt.frame(0.4);
    rt.click("canvas/mode/design");
    rt.frame(0.25);
    assert_eq!(editor(&rt).selected, child);
    assert_eq!(editor(&rt).editing_camera(), camera);
    assert!(editor(&rt).prototype.is_none());
}

#[test]
fn following_a_link_keeps_back_while_the_pointer_crosses_other_screens() {
    use sheet_model::{Operation, Transaction, interactions::{Action, Interaction, Transition, Trigger}};
    let (mut rt, frames, rows) = screens();
    rt.click("canvas/mode/design");
    rt.state.with_editor(|ed, db| {
        let link = |id: &str, action| Operation::InteractionSet { id: id.into(), interactions: vec![Interaction {
            id: "tap".into(), trigger: Trigger::Click, action,
        }] };
        ed.transact(db, Transaction::new("Link screens", vec![
            link(&rows[0][0], Action::Navigate { frame: frames[1].clone(), transition: Transition::Instant }),
            link(&rows[1][0], Action::Back),
        ]));
    });
    rt.frame(0.35);
    rt.click("canvas/mode/live");
    rt.frame(0.35);
    click(&mut rt, &rows[0][0]);
    assert_eq!(session(&rt).entered.as_ref(), Some(&frames[1]));
    let (x, y) = point(&rt, &rows[0][1]);
    rt.pointer_move(x, y);
    rt.frame(0.016);
    assert_eq!(session(&rt).current, frames[1]);
    click(&mut rt, &rows[1][0]);
    assert_eq!(session(&rt).current, frames[0]);
    assert!(session(&rt).trail.is_empty());
}
