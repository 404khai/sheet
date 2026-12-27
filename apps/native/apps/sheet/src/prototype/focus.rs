//! Keep the real frame under the camera as the editor chrome moves out of the way.
//! Only the presented transform is interpolated. The stored camera, including a
//! save or a tab switch halfway through the motion, is always the destination.

use std::time::Duration;

use rune::{Easing, Live, Tx};
use sheet_model::NodeId;

use super::Editor;

pub(crate) struct FocusMotion {
    pub frame: NodeId,
    pub neighbours: Live<f32>,
    from_alpha: f32,
    from_pan: [f32; 2],
    from_zoom: f32,
    opening: bool,
    start: f64,
    progress: f32,
}

impl Editor {
    /// Only mount neighbours visible at either end of the move. With the
    /// same interpolation for pan and zoom, this also covers every midpoint.
    pub(crate) fn focus_bounds(&self) -> Option<[f32; 4]> {
        let motion = self.focus_motion.as_ref()?;
        let [vx, vy, w, h] = self.viewport;
        let [x, y] = motion.from_pan;
        let z = motion.from_zoom;
        let [l, t, r, b] = self.padded_view()?;
        Some([l.min((vx - x) / z), t.min((vy - y) / z), r.max((vx + w - x) / z), b.max((vy + h - y) / z)])
    }

    pub(super) fn begin_focus(&mut self, frame: &str, opening: bool, clock: f64) {
        if self.agent_motion.reduced.get() || self.viewport[2] <= 0. || self.viewport[3] <= 0. {
            self.finish_focus();
            return;
        }
        let pan = self.live_pan.get();
        let alpha = self.focus_motion.as_ref().map_or(if opening { 1. } else { 0. }, |f| f.neighbours.get());
        // A reversal starts at the displayed position, not at either endpoint.
        self.focus_motion = Some(FocusMotion {
            frame: frame.to_owned(), opening, start: clock, progress: 0.,
            from_pan: [pan[0] + self.viewport[0], pan[1] + self.viewport[1]],
            from_zoom: self.live_zoom.get(), from_alpha: alpha, neighbours: Live::new(alpha),
        });
    }

    /// The new viewport is only known at layout. Reproject the starting
    /// position into it so an open navigator never introduces a sideways jump.
    pub(crate) fn project_focus(&self, left: f32) {
        let Some(motion) = &self.focus_motion else { return };
        let mix = |a: f32, b: f32| a + (b - a) * motion.progress;
        self.live_pan.set([mix(motion.from_pan[0] - left, self.pan[0]),
            mix(motion.from_pan[1] - self.viewport[1], self.pan[1])]);
        self.live_zoom.set(mix(motion.from_zoom, self.zoom));
    }

    pub(crate) fn finish_focus(&mut self) {
        if self.focus_motion.take().is_some() {
            self.live_pan.set(self.pan);
            self.live_zoom.set(self.zoom);
        }
    }

    pub(crate) fn step_focus(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let Some(motion) = &mut self.focus_motion else { return false };
        let duration = if motion.opening { 0.32 } else { 0.27 };
        let t = ((clock - motion.start) / duration).clamp(0., 1.) as f32;
        if t >= 1. || self.agent_motion.reduced.get() {
            self.finish_focus();
            return true;
        }
        motion.progress = Easing::cubic(0.24, 0.78, 0.24, 1.).eval(t);
        let fade = if motion.opening { (t / 0.55).min(1.) } else { ((t - 0.12) / 0.8).clamp(0., 1.) };
        let dest = if motion.opening { 0. } else { 1. };
        motion.neighbours.set(motion.from_alpha + (dest - motion.from_alpha) * Easing::EASE_IN_OUT.eval(fade));
        self.project_focus(self.viewport[0]);
        tx.wake_after(Duration::ZERO);
        false
    }
}
