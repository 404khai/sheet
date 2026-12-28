//! Live input is scoped to one frame at a time. The editor keeps its own
//! selection, document and camera while the session moves between frames.

use rune::{Cursor, Drag, Phase, Tx};
use sheet_model::NodeId;

use super::{Editor, Prototype, parent_chain, targets};
use crate::editor::{Gesture, Tool};

impl Prototype {
    /// Whether pointing at another frame may start it. A clicked frame keeps the
    /// session while it has a focused field, an open menu or something running.
    fn yields(&self) -> bool {
        self.active.is_none() && (self.entered.as_ref() != Some(&self.current)
            || self.focused.is_none() && self.placed.is_empty() && self.leaving.is_empty() && self.hovers.is_empty()
                && self.timers.is_empty() && self.momentum.is_none() && self.touch.is_none() && !self.animating)
    }
}

impl Editor {
    pub(crate) fn playable_root(&self, frame: &str) -> bool {
        self.can_play(frame, frame)
    }

    pub(crate) fn presenting(&self) -> bool {
        self.prototype.as_ref().is_some_and(|p| !p.inline)
    }

    pub(crate) fn enter_live_canvas(&mut self, db: &sheet_db::Db, tx: &mut Tx) {
        if self.live_canvas || self.presenting() || !self.gesture.is_idle() || self.scrub.is_some() {
            return;
        }
        self.commit_canvas_text(db);
        if self.canvas_text.is_some() { return; }
        self.set_tool(db, Tool::Select);
        if self.tool != Tool::Select || !self.has_playable_frames() { return; }
        self.stop_motion();
        self.agent_motion.camera_input(tx);
        self.hovered = None;
        self.live_canvas = true;
        tx.blur();
        if let Some(frame) = self.play_frame() {
            self.activate_inline(frame, tx);
        }
    }

    /// Picking an editing tool or a layer in the sidebar returns to authoring.
    pub(crate) fn leave_live_canvas(&mut self) {
        if self.live_canvas && !self.presenting() {
            self.live_canvas = false;
            self.hovered = None;
            self.stop_prototype();
        }
    }

    fn inline_frame_at(&self, point: [f32; 2]) -> Option<NodeId> {
        let frame = self.frame_at(point)?;
        (self.prototype.as_ref().is_some_and(|p| p.current == frame)
            || self.can_play(&frame, &frame)).then_some(frame)
    }

    pub(crate) fn activate_inline(&mut self, frame: NodeId, tx: &mut Tx) {
        if let Some(play) = self.prototype.as_mut().filter(|p| p.current == frame) {
            play.entered = Some(frame);
            return;
        }
        let entered = Some(frame.clone());
        let mut play = if let Some(mut play) = self.prototype.take() {
            // Carry input values, toggles and scroll positions, but no pressed,
            // focused or hovered state, into the next frame.
            self.play_focus(&mut play, None, false, tx);
            play.press(None);
            play.current = frame;
            play.trail.clear();
            play.camera = None;
            play.basis = None;
            play
        } else {
            Box::new(Prototype::new(self, frame))
        };
        play.inline = true;
        play.entered = entered;
        play.reset_frame(&self.doc, tx.clock());
        play.refresh(self, tx.clock());
        self.invalidate_play(&mut play);
        self.show_prototype(play);
    }

    pub(crate) fn inline_hover(&mut self, point: Option<[f32; 2]>, tx: &mut Tx) {
        let over = point.and_then(|p| self.inline_frame_at(p));
        let changed = self.hovered != over;
        self.hovered = over;
        if let Some(frame) = &self.hovered && self.prototype.as_ref().is_none_or(|p| p.current != *frame && p.yields()) {
            let entered = self.prototype.as_ref().and_then(|p| p.entered.clone());
            self.activate_inline(frame.clone(), tx);
            if let Some(play) = &mut self.prototype { play.entered = entered; }
        }
        if let Some(play) = &self.prototype {
            let at = point.filter(|_| self.hovered.as_ref() == Some(&play.current));
            if changed {
                tx.chain_step(|tx| self.prototype_hover(at, tx));
            } else {
                self.prototype_hover(at, tx);
            }
        } else if !changed {
            tx.live_only();
        }
    }

    pub(crate) fn live_cursor(&self) -> Cursor {
        if matches!(self.gesture, Gesture::Panning { .. }) { return Cursor::Grabbing; }
        let Some(play) = &self.prototype else {
            return if self.hovered.is_some() { Cursor::Pointer } else { Cursor::Default };
        };
        let Some((doc, ..)) = &play.render else { return Cursor::Default };
        if let Some(id) = &play.hovered && !play.can_activate(doc, id) { return Cursor::Default; }
        for id in parent_chain(doc, play.hovered.as_deref(), &play.current) {
            let Some(node) = doc.element(&id) else { continue };
            if targets::text_field(node) { return Cursor::Text; }
            if super::focusable(doc, &id) || sheet_model::controls::is_control(node) {
                return Cursor::Pointer;
            }
        }
        if self.hovered.as_ref().is_some_and(|id| *id != play.current) { Cursor::Pointer } else { Cursor::Default }
    }

    /// Capture the press for its entire lifetime, including a release outside
    /// the frame. An empty part of the canvas is always available to drag.
    pub(crate) fn inline_drag(&mut self, at: [f32; 2], drag: &Drag, tx: &mut Tx) {
        if drag.phase == Phase::Down {
            self.agent_motion.camera_input(tx);
            let Some(frame) = self.inline_frame_at(at) else {
                self.hovered = None;
                if let Some(mut play) = self.prototype.take() {
                    self.play_focus(&mut play, None, false, tx);
                    play.hovered = None;
                    play.press(None);
                    play.refresh(self, tx.clock());
                    self.invalidate_play(&mut play);
                    self.show_prototype(play);
                }
                self.gesture = Gesture::Panning { pan_at_press: self.pan };
                return;
            };
            self.hovered = Some(frame.clone());
            self.activate_inline(frame, tx);
            // The very first press must already see :hover and hit the live control.
            tx.chain_step(|tx| self.prototype_hover(Some(at), tx));
        }
        self.prototype_drag(at, drag, tx);
    }

    pub(crate) fn inline_wheel(&mut self, point: [f32; 2], delta: [f32; 2], tx: &mut Tx) -> bool {
        self.prototype.as_ref().is_some_and(|play| play.entered.as_ref() == Some(&play.current) && self.inline_frame_at(point).as_ref() == Some(&play.current))
            && self.prototype_wheel(point, delta, tx.clock())
    }
}

#[cfg(test)]
mod tests {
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
        let text = editor(&rt).index.children(&editor(&rt).page_frames()[0])[0].clone();
        click(&mut rt, &text);
        assert!(session(&rt).inline && editor(&rt).live_frame(&text).is_some());
        rt.click("canvas/mode/design");
        rt.frame(0.8);
        assert!(!editor(&rt).live_canvas && editor(&rt).prototype.is_none());
    }
}
