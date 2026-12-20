use super::{Duration, Editor, Glide, MARGIN, MAX_ZOOM, MIN_ZOOM, Tx};

pub(crate) struct InsertReveal {
    id: String,
    target: Target,
    flight: Option<(f64, [f32; 2], Glide)>,
}

enum Target {
    Artwork([f32; 4]),
    #[cfg(target_os = "macos")]
    BesideInspector,
}

impl Editor {
    pub(crate) fn reveal_insert(&mut self, rect: [f32; 4]) {
        let Some(id) = self.selected.clone() else { return };
        self.agent_motion.pause_follow();
        self.agent_motion.insert = Some(InsertReveal { id, target: Target::Artwork(rect), flight: None });
        self.fitted = true;
    }

    /// If the inspector would cover the entire selection, slide just enough of
    /// it back into view. Never recenter or zoom a partially visible drawing.
    #[cfg(target_os = "macos")]
    pub(crate) fn uncover_selection(&mut self) {
        if self.agent_motion.moving_camera() || self.right != crate::editor::RightTab::Design { return; }
        let Some([x, ..]) = self.selection_area() else { return };
        if x * self.zoom + self.pan[0] < self.viewport[2] { return; }
        let Some(id) = self.selected.clone() else { return };
        self.agent_motion.insert = Some(InsertReveal { id, target: Target::BesideInspector, flight: None });
    }

    pub(super) fn step_insert(&mut self, mut insert: InsertReveal, tx: &mut Tx) -> bool {
        if self.prototype.is_some() || self.selected.as_ref() != Some(&insert.id) {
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
        if vw < 1. || vh < 1. {
            self.agent_motion.insert = Some(insert);
            return false;
        }
        #[cfg(target_os = "macos")]
        if matches!(insert.target, Target::BesideInspector) && !self.inspector_open() { return false; }
        if insert.flight.is_none_or(|(_, previous, _)| previous != size) {
            let from = (self.to_page([vw * 0.5, vh * 0.5]), self.zoom);
            let glide = match insert.target {
                Target::Artwork([x, y, w, h]) => {
                    let fit = ((vw - 2. * MARGIN) / w.max(1.)).min((vh - 2. * MARGIN) / h.max(1.)).clamp(MIN_ZOOM, MAX_ZOOM);
                    let to = ([x + w * 0.5, y + h * 0.5], self.zoom.max(1.).min(fit));
                    Glide::new(from, to, size)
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
            insert.flight = Some((tx.clock(), size, glide));
        }
        let Some((started, _, glide)) = insert.flight else { return false };
        let age = if self.agent_motion.reduced.get() { glide.length } else { (tx.clock() - started) as f32 };
        let (pan, zoom, landed) = glide.at(age, size);
        self.set_camera(pan, zoom);
        if !landed {
            self.agent_motion.insert = Some(insert);
            tx.wake_after(Duration::ZERO);
        }
        true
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
