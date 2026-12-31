use super::{Duration, Editor, Glide, LEGIBLE, MARGIN, MAX_ZOOM, MIN_ZOOM, Tx};
use crate::editor::camera_fitting_rect;

/// Selecting only moves the camera below this zoom.
const FAR_OUT: f32 = 0.5;
/// How long a click waits for a second one, so a double click lands where it was aimed.
const DOUBLE_CLICK: f64 = 0.3;
/// Going to a frame can open the inspector beside it, which the canvas is laid out for a frame or
/// two later. A flight stays this long at least, to land where the frame ends up.
const SETTLE: f64 = 0.1;

pub(crate) struct InsertReveal {
    /// The selection this flight shows; selecting something else ends it. Flights between
    /// frames have none, as Live and the whole page go without a selection.
    id: Option<String>,
    target: Target,
    flight: Option<(f64, Extent, Glide)>,
}

/// The canvas a flight was planned for, and how much of it nothing covers.
#[derive(Clone, Copy, PartialEq)]
struct Extent {
    canvas: [f32; 2],
    clear: [f32; 2],
}

enum Target {
    Artwork([f32; 4]),
    Selection { delay: f64, others: Vec<String> },
    #[cfg(target_os = "macos")]
    BesideInspector,
    /// A top-level frame, from the frame navigator or its shortcuts.
    Frame(String),
    /// The whole page, as Zoom to fit shows it.
    Overview,
}

impl Target {
    fn navigates(&self) -> bool {
        matches!(self, Self::Frame(_) | Self::Overview)
    }
}

impl Editor {
    pub(crate) fn reveal_insert(&mut self, rect: [f32; 4]) {
        let Some(id) = self.selected.clone() else { return };
        self.agent_motion.pause_follow();
        self.agent_motion.insert = Some(InsertReveal { id: Some(id), target: Target::Artwork(rect), flight: None });
        self.fitted = true;
    }

    /// Flies to a top-level frame. This is not `camera_input`, which would hold the flight.
    pub(crate) fn fly_to_frame(&mut self, id: String) {
        self.fly(Target::Frame(id));
    }

    /// Pulls back to the whole page.
    pub(crate) fn fly_to_overview(&mut self) {
        self.fly(Target::Overview);
    }

    fn fly(&mut self, target: Target) {
        self.agent_motion.pause_follow();
        self.agent_motion.insert = Some(InsertReveal { id: None, target, flight: None });
        self.fitted = true;
    }

    /// Exactly where a flight between frames lands.
    fn destination(&self, target: &Target) -> Option<([f32; 2], f32)> {
        match target {
            Target::Frame(id) => self.frame_camera(id),
            Target::Overview => self.fit_camera(),
            _ => None,
        }
    }

    /// Where the camera goes to show the selection at a workable size.
    fn selection_camera(&self) -> Option<([f32; 2], f32)> {
        let rect @ [x, y, w, h] = self.selection_area()?;
        let (_, zoom) = camera_fitting_rect(self.viewport, rect, 1., [96., 152.])?;
        Some(([x + w * 0.5, y + h * 0.5], zoom))
    }

    fn selection_is_far(&self) -> bool {
        let [_, _, vw, vh] = self.viewport;
        self.zoom < FAR_OUT && self.fitted && self.prototype.is_none() && self.canvas_text.is_none()
            && self.selection_area().is_some_and(|[_, _, w, h]| w * self.zoom < vw * LEGIBLE && h * self.zoom < vh * LEGIBLE)
    }

    fn approach_selection(&mut self, delay: f64) -> bool {
        let Some(id) = self.selected.clone().filter(|_| self.selection_is_far()) else { return false };
        self.agent_motion.insert = Some(InsertReveal { id: Some(id), target: Target::Selection { delay, others: self.additional_selection.clone() }, flight: None });
        true
    }

    /// After a click on the canvas: from far out, glide to what it selected. The camera stays
    /// with an agent you are following.
    pub(crate) fn approach_click(&mut self) {
        if !(self.agent_motion.present() && self.agent_motion.following()) {
            self.approach_selection(DOUBLE_CLICK);
        }
    }

    /// Brings the selection into view, and closer when zoomed far out. Explicit navigation
    /// wins over an insert flight or an agent glide.
    pub fn go_to_selection(&mut self) {
        self.agent_motion.cancel_insert();
        self.agent_motion.pause_follow();
        if !self.approach_selection(0.) {
            self.reveal_selection();
        }
    }

    /// If the inspector would cover the entire selection, slide just enough of
    /// it back into view. Never recenter or zoom a partially visible drawing.
    #[cfg(target_os = "macos")]
    pub(crate) fn uncover_selection(&mut self) {
        if self.agent_motion.moving_camera() || self.right != crate::editor::RightTab::Design { return; }
        let Some([x, ..]) = self.selection_area() else { return };
        if x * self.zoom + self.pan[0] < self.viewport[2] { return; }
        let Some(id) = self.selected.clone() else { return };
        self.agent_motion.insert = Some(InsertReveal { id: Some(id), target: Target::BesideInspector, flight: None });
    }

    pub(super) fn step_insert(&mut self, mut insert: InsertReveal, tx: &mut Tx) -> bool {
        let navigates = insert.target.navigates();
        let away = if navigates {
            self.presenting()
                || matches!(&insert.target, Target::Frame(id) if !self.live_canvas && self.current_frame().as_deref() != Some(id.as_str()))
        } else {
            self.prototype.is_some() || self.selected != insert.id
        };
        if away || self.canvas_text.is_some()
            || matches!(&insert.target, Target::Selection { others, .. } if *others != self.additional_selection)
        {
            return false;
        }
        if !self.gesture.is_idle() {
            // A press selects on mouse-down. Wait for release, yielding to an actual drag.
            #[cfg(target_os = "macos")]
            if matches!(insert.target, Target::BesideInspector) && insert.flight.is_none() {
                use crate::editor::Gesture;
                let held = match self.gesture {
                    Gesture::Moving { moved, .. } | Gesture::Reordering { moved, .. } => moved == [0., 0.],
                    Gesture::Inert => true,
                    _ => false,
                };
                if held { self.agent_motion.insert = Some(insert); }
            }
            return false;
        }
        let [_, _, vw, vh] = self.viewport;
        let size = [vw, vh];
        let extent = Extent { canvas: size, clear: if navigates { self.clear_canvas() } else { size } };
        if vw < 1. || vh < 1. {
            self.agent_motion.insert = Some(insert);
            return false;
        }
        #[cfg(target_os = "macos")]
        if matches!(insert.target, Target::BesideInspector) && !self.inspector_open() { return false; }
        if insert.flight.is_none_or(|(_, previous, _)| previous != extent) {
            let from = (self.to_page([vw * 0.5, vh * 0.5]), self.zoom);
            // Resized on the way: go on from here, in the time that was left.
            let retimed = |glide: Glide| match insert.flight {
                Some((started, _, old)) if tx.clock() > started => {
                    Glide { length: (old.length - (tx.clock() - started) as f32).max(0.1), ..glide }
                }
                _ => glide,
            };
            let glide = match insert.target {
                Target::Frame(_) | Target::Overview => {
                    let Some((pan, zoom)) = self.destination(&insert.target) else { return false };
                    let to = ([(vw * 0.5 - pan[0]) / zoom, (vh * 0.5 - pan[1]) / zoom], zoom);
                    retimed(Glide::new(from, to, size))
                }
                Target::Artwork([x, y, w, h]) => {
                    let fit = ((vw - 2. * MARGIN) / w.max(1.)).min((vh - 2. * MARGIN) / h.max(1.)).clamp(MIN_ZOOM, MAX_ZOOM);
                    let to = ([x + w * 0.5, y + h * 0.5], self.zoom.max(1.).min(fit));
                    Glide::new(from, to, size)
                }
                Target::Selection { .. } => {
                    let Some(to) = self.selection_camera() else { return false };
                    retimed(Glide::approach(from, to, size))
                }
                #[cfg(target_os = "macos")]
                Target::BesideInspector => {
                    let Some([x, _, w, _]) = self.selection_area() else { return false };
                    let left = x * self.zoom + self.pan[0];
                    if left < vw { return false; }
                    let dx = left + (w * self.zoom).min(vw * 0.5) + 20. - vw;
                    let to = ([from.0[0] + dx / self.zoom, from.0[1]], self.zoom);
                    Glide { length: 0.2, lift: 0., ..Glide::new(from, to, size) }
                }
            };
            let started = match (&insert.target, insert.flight) {
                // The inspector opening beside the canvas must not make a click wait again. When it
                // covers what was clicked, there is nothing left to wait for.
                (Target::Selection { .. }, Some((started, ..))) => {
                    let covered = self.selection_area().is_some_and(|[x, _, w, _]| (x + w) * self.zoom + self.pan[0] > vw);
                    if covered { tx.clock() } else { started.max(tx.clock()) }
                }
                (Target::Selection { delay, .. }, None) => tx.clock() + delay,
                _ => tx.clock(),
            };
            insert.flight = Some((started, extent, glide));
        }
        let Some((started, _, glide)) = insert.flight else { return false };
        if tx.clock() < started {
            self.agent_motion.insert = Some(insert);
            tx.wake_at(started);
            return false;
        }
        let reduced = self.agent_motion.reduced.get();
        let age = if reduced { glide.length } else { (tx.clock() - started) as f32 };
        let (mut pan, mut zoom, mut landed) = glide.at(age, size);
        // Rounding on the way must not leave a fitted page a hair off its fit.
        if landed && let Some(exact) = self.destination(&insert.target) {
            (pan, zoom) = exact;
        }
        let held = landed && navigates && tx.clock() < started + SETTLE;
        landed &= !held;
        let still = (self.pan, self.zoom) == (pan, zoom);
        self.set_camera(pan, zoom);
        if !landed {
            self.agent_motion.insert = Some(insert);
            tx.wake_after(Duration::ZERO);
        }
        // Waiting where it already is draws nothing again.
        !(held && still)
    }
}

#[cfg(test)]
mod tests {
    use crate::App;
    use rune::{Env, Runtime};
    use sheet_icons::Library;

    fn editor() -> Runtime<App> {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut rt = Runtime::new(app, crate::view, (1280., 800.), Env::default());
        rt.poll = Some(crate::poll);
        rt.frame(0.);
        rt.frame(0.016);
        rt
    }

    fn center_error(rt: &Runtime<App>) -> f32 {
        let ed = rt.state.editor().expect("open");
        let [x, y, w, h] = ed.displayed_rect(ed.selected.as_deref().expect("selected")).expect("visible");
        let [_, _, vw, vh] = ed.viewport;
        let x = ed.pan[0] + (x + w * 0.5) * ed.zoom - vw * 0.5;
        let y = ed.pan[1] + (y + h * 0.5) * ed.zoom - vh * 0.5;
        x.hypot(y)
    }

    #[test]
    fn insert_glides_to_the_newest_artwork_and_navigation_interrupts_it() {
        let mut rt = editor();
        rt.update(|s, _| {
            s.with_editor(|ed, db| {
                ed.set_camera([-9000., 15_000.], 0.05);
                ed.insert_icon(db, Library::Lucide, "Heart");
            })
        });
        rt.frame(0.016);
        rt.frame(0.016);
        let initial = center_error(&rt);
        assert!(initial > 1000.);
        for _ in 0..8 {
            rt.frame(0.03);
        }
        let mid = rt.state.editor().expect("open");
        assert_ne!(mid.pan, [-9000., 15_000.]);
        assert!(center_error(&rt) > 1.);
        rt.update(|s, _| s.with_editor(|ed, db| ed.insert_icon(db, Library::Hugeicons, "Heart")));
        for _ in 0..40 {
            rt.frame(0.03);
        }
        assert!(center_error(&rt) < 0.1, "the second icon is centered");
        assert!((rt.state.editor().expect("open").zoom - 1.).abs() < 0.001);
        rt.update(|s, _| s.with_editor(|ed, db| ed.insert_icon(db, Library::Lucide, "Heart")));
        for _ in 0..5 {
            rt.frame(0.03);
        }
        rt.wheel_xy(640., 400., -95., 113.);
        rt.frame(0.016);
        let interrupted = rt.state.editor().expect("open").pan;
        for _ in 0..35 {
            rt.frame(0.03);
        }
        assert_eq!(rt.state.editor().expect("open").pan, interrupted);
        assert!(center_error(&rt) > 50.);
    }

    /// Twelve frames in a grid, seen from far out, with nothing selected.
    fn overview() -> (Runtime<App>, Vec<String>) {
        let mut rt = editor();
        let mut ids = Vec::new();
        rt.update(|s, _| {
            s.with_editor(|ed, db| {
                for i in 0..12 {
                    ed.add_rect(db, [(i % 4) as f32 * 1600., (i / 4) as f32 * 1100., 1440., 900.]);
                    ids.push(ed.selected.clone().expect("frame"));
                }
                ed.select(None);
                ed.fit();
            })
        });
        rt.frame(0.016);
        (rt, ids)
    }

    /// Where a layer's centre is in the window.
    fn center(rt: &Runtime<App>, id: &str) -> (f32, f32) {
        let ed = rt.state.editor().expect("open");
        let [x, y, w, h] = ed.displayed_rect(id).expect("visible");
        let [left, top, ..] = ed.viewport;
        (left + ed.pan[0] + (x + w * 0.5) * ed.zoom, top + ed.pan[1] + (y + h * 0.5) * ed.zoom)
    }

    fn camera(rt: &Runtime<App>) -> ([f32; 2], f32) {
        let ed = rt.state.editor().expect("open");
        (ed.pan, ed.zoom)
    }

    fn click(rt: &mut Runtime<App>, (x, y): (f32, f32)) {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }

    /// Whether a layer's centre is inside the canvas.
    fn on_canvas(rt: &Runtime<App>, id: &str) -> bool {
        let [left, top, w, h] = rt.state.editor().expect("open").viewport;
        let (x, y) = center(rt, id);
        x > left && x < left + w && y > top && y < top + h
    }

    fn settle(rt: &mut Runtime<App>) {
        for _ in 0..50 {
            rt.frame(0.03);
        }
    }

    #[test]
    fn a_click_from_far_out_glides_to_the_frame_and_keeps_it_on_screen() {
        let (mut rt, ids) = overview();
        let start = camera(&rt);
        assert!(start.1 < 0.3);
        let frame = &ids[8];
        let clicked = center(&rt, frame);
        click(&mut rt, clicked);
        assert_eq!(rt.state.editor().expect("open").selected.as_ref(), Some(frame));
        for _ in 0..5 {
            rt.frame(0.04);
        }
        assert_eq!(camera(&rt), start, "waits for a second click");
        for _ in 0..50 {
            rt.frame(0.03);
            assert!(on_canvas(&rt, frame));
        }
        assert!(center_error(&rt) < 0.1);
        let near = camera(&rt);
        assert!(near.1 > start.1 * 2. && near.1 <= 1.);
        // Close enough now, so the next click leaves the camera alone.
        let here = center(&rt, frame);
        click(&mut rt, here);
        settle(&mut rt);
        assert_eq!(camera(&rt), near);
    }

    #[test]
    fn a_frame_the_inspector_covers_slides_back_at_once() {
        let (mut rt, ids) = overview();
        let corner = center(&rt, &ids[11]);
        click(&mut rt, corner);
        let before = camera(&rt);
        for _ in 0..9 {
            rt.frame(0.03);
        }
        assert_ne!(camera(&rt), before, "left before the double click wait was over");
        let mut seen = false;
        for _ in 0..50 {
            rt.frame(0.03);
            let now = on_canvas(&rt, &ids[11]);
            assert!(now || !seen, "left the screen again");
            seen = now;
        }
        assert!(seen && center_error(&rt) < 0.1);
    }

    #[test]
    fn a_drag_a_pan_and_a_near_view_keep_the_camera() {
        let (mut rt, ids) = overview();
        let start = camera(&rt);
        let (x, y) = center(&rt, &ids[0]);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 40., y + 30.);
        rt.frame(0.03);
        rt.pointer_up(x + 40., y + 30.);
        settle(&mut rt);
        assert_eq!(camera(&rt), start, "dragging a frame");
        assert_eq!(rt.state.editor().expect("open").selected.as_ref(), Some(&ids[0]));

        let at = center(&rt, &ids[5]);
        click(&mut rt, at);
        rt.wheel_xy(at.0, at.1, 0., -20.);
        rt.frame(0.03);
        let panned = camera(&rt);
        assert_ne!(panned, start);
        settle(&mut rt);
        assert_eq!(camera(&rt), panned, "panning before it leaves");

        rt.update(|s, _| s.with_editor(|ed, _| ed.set_camera([0., 0.], 0.6)));
        rt.frame(0.03);
        let at = center(&rt, &ids[0]);
        click(&mut rt, at);
        settle(&mut rt);
        assert_eq!(camera(&rt), ([0., 0.], 0.6), "already near");
    }

    /// Selects the first frame from far out and stops part of the way there.
    fn midway() -> (Runtime<App>, Vec<String>) {
        let (mut rt, ids) = overview();
        rt.update(|s, _| s.with_editor(|ed, _| {
            ed.select(Some(ids[0].clone()));
            ed.go_to_selection();
        }));
        let start = camera(&rt);
        for _ in 0..12 {
            rt.frame(0.03);
        }
        assert_ne!(camera(&rt), start);
        assert!(center_error(&rt) > 1.);
        (rt, ids)
    }

    #[test]
    fn selecting_more_or_editing_text_stops_the_glide() {
        let (mut rt, ids) = midway();
        rt.update(|s, _| s.with_editor(|ed, _| ed.select_pointer(ids[1].clone(), true)));
        let stopped = camera(&rt);
        settle(&mut rt);
        assert_eq!(camera(&rt), stopped, "another frame joined the selection");

        let (mut rt, _) = overview();
        rt.update(|s, _| s.with_editor(|ed, db| {
            assert!(ed.add_text(db, [0., 0.]));
            let draft = ed.canvas_text.as_mut().expect("draft");
            draft.edit = rune::TextEdit::new("Title");
            let id = draft.owner.clone();
            ed.commit_canvas_text(db);
            ed.select(Some(id.clone()));
            ed.go_to_selection();
            assert!(ed.agent_motion.moving_camera());
            assert!(ed.begin_canvas_text(&id));
        }));
        let start = camera(&rt);
        settle(&mut rt);
        assert_eq!(camera(&rt), start, "editing text");
    }

    #[test]
    fn dragging_a_layer_row_stops_the_glide() {
        let (mut rt, ids) = overview();
        crate::workflow_tests::show_layers(&mut rt);
        let (x, y) = rt.find(&format!("layer/{}", ids[5])).expect("row");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        for _ in 0..12 {
            rt.frame(0.03);
        }
        rt.pointer_move(x, y + 40.);
        rt.frame(0.03);
        let stopped = camera(&rt);
        settle(&mut rt);
        assert!(rt.state.editor().expect("open").layer_drop.is_some());
        assert_eq!(camera(&rt), stopped);
    }

    #[test]
    fn a_resize_on_the_way_does_not_jump() {
        let (mut rt, _) = midway();
        rt.update(|s, tx| s.with_editor(|ed, _| {
            let before = (ed.pan, ed.zoom);
            ed.viewport[2] -= 200.;
            assert!(ed.step_follow(tx));
            assert!((ed.pan[0] - before.0[0]).abs() < 0.1 && (ed.pan[1] - before.0[1]).abs() < 0.1, "{before:?} to {:?}", ed.pan);
            assert!((ed.zoom - before.1).abs() < 0.001);
        }));
        settle(&mut rt);
        assert!(center_error(&rt) < 0.1);
    }

    #[test]
    fn frame_names_and_layers_glide_from_far_out_too() {
        for layer in [false, true] {
            let (mut rt, ids) = overview();
            if layer {
                rt.update(|s, _| s.with_editor(|ed, _| {
                    ed.select(Some(ids[0].clone()));
                    ed.go_to_selection();
                }));
            } else {
                rt.click(&format!("frame-label/{}", ids[0]));
            }
            settle(&mut rt);
            assert_eq!(rt.state.editor().expect("open").selected.as_ref(), Some(&ids[0]));
            assert!(center_error(&rt) < 0.1, "layer: {layer}");
        }
    }

    #[test]
    fn svg_reveal_centers_the_rendered_artwork_not_the_layout_box() {
        let mut rt = editor();
        rt.update(|s, tx| {
            s.with_editor(|ed, db| {
                ed.agent_motion.reduced.set(true);
                assert!(ed.insert_svg(db, "<svg viewBox='0 0 24 24' style='transform:translateX(2000px)'/>", "Shifted"));
                assert!(ed.step_follow(tx));
                let [x, y, w, h] = ed.displayed_rect(ed.selected.as_deref().expect("svg")).expect("layout");
                let [_, _, vw, vh] = ed.viewport;
                let [cx, cy] = ed.to_page([vw * 0.5, vh * 0.5]);
                assert!((cx - (x + 2000. + w * 0.5)).abs() < 0.1, "center {cx}, nominal x {x}");
                assert!((cy - (y + h * 0.5)).abs() < 0.1);
            })
        });
    }

    #[test]
    fn reduced_motion_fits_large_artwork_without_an_intermediate_camera() {
        let mut rt = editor();
        rt.update(|s, tx| {
            s.with_editor(|ed, db| {
                ed.agent_motion.reduced.set(true);
                ed.set_camera([-2500., 200.], 8.);
                assert!(ed.insert_svg(db, "<svg viewBox='0 0 1900 1200'/>", "Large"));
                assert!(ed.step_follow(tx));
                let [_, _, vw, vh] = ed.viewport;
                assert!(1900. * ed.zoom < vw && 1200. * ed.zoom < vh);
                assert!(!ed.step_follow(tx));
            })
        });
        assert!(center_error(&rt) < 0.1);
    }
}
