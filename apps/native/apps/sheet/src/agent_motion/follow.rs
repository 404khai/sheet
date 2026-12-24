//! Following an agent. The camera flies to each place an agent writes, pulling
//! back for a long jump, the way you would watch over someone's shoulder. Any pan
//! or zoom of your own pauses it. Pick an agent beside zoom to follow again.

use std::time::Duration;
use rune::time::Instant;

mod insert;
pub(super) use insert::InsertReveal;

use rune::Tx;
use sheet_server::Agent;

use super::{AgentMotion, Area, writes};
use crate::editor::{Editor, MAX_ZOOM, MIN_ZOOM};

/// Leave space for the zoom controls and tool dock.
const MARGIN: f32 = 72.;
const TOP: f32 = 60.;
/// A target this much of the canvas across is legible where it is.
const LEGIBLE: f32 = 0.3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Follow {
    #[default]
    On,
    /// You moved the camera, or clicked the followed agent.
    Paused,
}

/// A flight between two cameras, as the page point at the canvas centre and a zoom.
#[derive(Clone, Copy, Debug)]
pub(super) struct Glide {
    pub(super) start: Instant,
    from: ([f32; 2], f32),
    to: ([f32; 2], f32),
    /// How far the camera pulls back at mid-flight: 0 for a short hop.
    lift: f32,
    length: f32,
    /// The target moves straight across the screen to its place, so it stays in view.
    steady: bool,
}

fn ease(t: f32) -> f32 {
    let p = t.clamp(0., 1.);
    if p < 0.5 { 4. * p * p * p } else { 1. - (2. - 2. * p).powi(3) / 2. }
}

impl Glide {
    fn distance(from: ([f32; 2], f32), to: ([f32; 2], f32), viewport: [f32; 2]) -> f32 {
        let ([a, b], z0) = from;
        let ([c, d], z1) = to;
        ((c - a).abs() / viewport[0].max(1.)).max((d - b).abs() / viewport[1].max(1.)) * z0.min(z1)
    }

    pub(super) fn new(from: ([f32; 2], f32), to: ([f32; 2], f32), viewport: [f32; 2]) -> Self {
        let screens = Self::distance(from, to, viewport);
        Self {
            start: Instant::now(),
            from,
            to,
            lift: ((screens - 0.6) * 0.6).clamp(0., 0.9),
            length: 0.55 + 0.3 * (screens / 3.).min(1.),
            steady: false,
        }
    }

    fn approach(from: ([f32; 2], f32), to: ([f32; 2], f32), viewport: [f32; 2]) -> Self {
        Self { lift: 0., steady: true, ..Self::new(from, to, viewport) }
    }

    fn follow(from: ([f32; 2], f32), to: ([f32; 2], f32), viewport: [f32; 2]) -> Self {
        let screens = Self::distance(from, to, viewport);
        Self {
            start: Instant::now(),
            from,
            to,
            lift: ((screens - 0.65) * 0.7).clamp(0., 12.),
            length: 0.34 + 0.32 * (screens / 4.).min(1.),
            steady: false,
        }
    }

    /// The camera at `age` seconds: a pan, a zoom, and whether the flight has landed.
    pub(super) fn at(&self, age: f32, [vw, vh]: [f32; 2]) -> ([f32; 2], f32, bool) {
        let p = ease(age / self.length);
        let ([a, b], z0) = self.from;
        let ([c, d], z1) = self.to;
        let zoom = (z0.ln() + (z1.ln() - z0.ln()) * p).exp() / (1. + self.lift * 4. * p * (1. - p));
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let left = if self.steady { (1. - p) * z0 / zoom } else { 1. - p };
        let center = [c - (c - a) * left, d - (d - b) * left];
        ([vw * 0.5 - center[0] * zoom, vh * 0.5 - center[1] * zoom], zoom, age >= self.length)
    }
}

impl AgentMotion {
    pub fn following(&self) -> bool {
        self.follow == Follow::On
    }

    pub(crate) fn pause_follow(&mut self) {
        if self.present() {
            self.follow = Follow::Paused;
        }
        self.glide = None;
    }
}

impl Editor {
    pub(super) fn toggle_follow(&mut self, agent: &Agent) {
        if self.agent_motion.following() && self.agent_motion.leader.as_ref() == Some(agent) {
            self.agent_motion.pause_follow();
            return;
        }
        if !self.participants().any(|a| a == agent) {
            return;
        }
        self.agent_motion.clear();
        self.agent_motion.choose(Some(agent.clone()));
        self.agent_motion.follow = Follow::On;
        self.agent_motion.resume_at = None;
        let live = self.agents.iter().find(|a| &a.agent == agent).cloned();
        self.agent_motion.observed = live.as_ref().map(|a| (a.call, a.phase));
        // A fast call may already be inspecting the result. Return to the saved
        // artwork, unless the agent has since started writing somewhere else.
        if let Some(edit) = self.agent_motion.recent.iter().find(|edit| &edit.agent == agent)
            && live.as_ref().is_none_or(|a| !writes(a) || edit.call == Some(a.call))
        {
            let layer = edit.layer.clone();
            if let Some(page) = edit.page.clone() {
                self.go_to_agent_page(page);
            }
            if let Some(rect) = layer.as_deref().and_then(|id| self.agent_box(id)) {
                self.glide_to(rect);
            }
        } else if let Some(a) = live {
            self.trace_activity(&a);
        }
    }

    pub(super) fn glide_to(&mut self, rect: [f32; 4]) {
        if !self.can_follow() { return; }
        let Some(to) = self.camera_for(rect) else {
            self.agent_motion.glide = None;
            return;
        };
        if self.agent_motion.glide.is_some_and(|flight| flight.to == to) {
            return;
        }
        let [_, _, vw, vh] = self.viewport;
        let from = (self.to_page([vw * 0.5, vh * 0.5]), self.zoom);
        let glide = Glide::follow(from, to, [vw, vh]);
        if self.agent_motion.reduced.get() {
            let (pan, zoom, _) = glide.at(glide.length, [vw, vh]);
            self.set_camera(pan, zoom);
            self.fitted = true;
        } else {
            self.agent_motion.glide = Some(glide);
        }
    }

    /// Where the camera would go to show page rect `rect`, or `None` when it is
    /// already in view at a legible size.
    pub(super) fn camera_for(&self, [x, y, w, h]: [f32; 4]) -> Option<([f32; 2], f32)> {
        let [_, _, vw, vh] = self.viewport;
        if vw < 1. || vh < 1. || !(w.is_finite() && h.is_finite()) {
            return None;
        }
        let fit = ((vw - 2. * MARGIN) / w.max(1.)).min((vh - TOP - MARGIN) / h.max(1.)).clamp(MIN_ZOOM, 1.);
        let z = self.zoom;
        let [sx, sy] = [x * z + self.pan[0], y * z + self.pan[1]];
        let (sw, sh) = (w * z, h * z);
        let visible = sx >= 0. && sy >= TOP - 1. && sx + sw <= vw && sy + sh <= vh - MARGIN + 1.;
        let legible = sw >= vw * LEGIBLE || sh >= vh * LEGIBLE;
        if visible && (legible || z >= fit * 0.98) {
            return None;
        }
        // Keep your zoom when the target fits and reads at it; only travel.
        let zoom = if z <= fit && legible { z } else { fit };
        let pan = [vw * 0.5 - (x + w * 0.5) * zoom, (TOP + vh - MARGIN) * 0.5 - (y + h * 0.5) * zoom];
        Some(([(vw * 0.5 - pan[0]) / zoom, (vh * 0.5 - pan[1]) / zoom], zoom))
    }

    /// Starts a flight to the newest place a followed agent writes, and moves the
    /// camera along one in flight.
    pub fn step_follow(&mut self, tx: &mut Tx) -> bool {
        if std::mem::take(&mut self.agent_motion.scroll_to_page) && self.pages_expanded {
            tx.scroll_into_view(format!("page-row/{}", self.page.as_deref().unwrap_or("main")));
        }
        if let Some(insert) = self.agent_motion.insert.take() {
            return self.step_insert(insert, tx);
        }
        if !self.can_follow() {
            self.agent_motion.glide = None;
            return false;
        }
        let target = self.agent_motion.trace.as_ref().filter(|t| t.follows).and_then(|t| match t.rects.first() {
            Some(&area @ Area::Layer(rect)) => Some((t.call, area, rect)),
            _ => None,
        });
        if self.viewport[2] > 0. && self.viewport[3] > 0.
            && let Some((call, area, rect)) = target
            && self.agent_motion.followed != Some((call, area))
        {
            self.agent_motion.followed = Some((call, area));
            self.glide_to(rect);
        }
        let Some(glide) = self.agent_motion.glide else { return false };
        // Do not spend the reveal while the new layers are still off screen.
        // At 80% of this ease-in-out flight the camera is nearly at rest.
        if let Some(reveal) = &mut self.agent_motion.reveal {
            let arrival = glide.start + Duration::from_secs_f32(glide.length * 0.8);
            reveal.started = reveal.started.max(arrival);
            if let Some(trace) = &mut self.agent_motion.trace && matches!(trace.phase, super::Beat::Applied) {
                trace.start = trace.start.max(arrival);
            }
        }
        let [_, _, vw, vh] = self.viewport;
        let age = if self.agent_motion.reduced.get() { glide.length } else { glide.start.elapsed().as_secs_f32() };
        let (pan, zoom, landed) = glide.at(age, [vw, vh]);
        self.set_camera(pan, zoom);
        self.fitted = true;
        if landed {
            self.agent_motion.glide = None;
        } else {
            tx.wake_after(Duration::ZERO);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_flight_pulls_back_and_lands_exactly() {
        let viewport = [1200., 800.];
        let glide = Glide::follow(([0., 0.], 1.), ([6000., 0.], 0.8), viewport);
        assert!(glide.lift > 0.5, "a jump of several screens pulls back");
        let (_, mid, _) = glide.at(glide.length * 0.5, viewport);
        assert!(mid < 0.8 * 0.75, "zoom at mid-flight {mid}");
        let (pan, zoom, landed) = glide.at(glide.length, viewport);
        assert!(landed);
        assert!((zoom - 0.8).abs() < 1e-4);
        assert!((pan[0] - (600. - 6000. * 0.8)).abs() < 0.01 && (pan[1] - 400.).abs() < 0.01);
        let hop = Glide::follow(([0., 0.], 1.), ([200., 0.], 1.), viewport);
        assert_eq!(hop.lift, 0., "a short hop never zooms out");
    }

    #[test]
    fn the_camera_leaves_a_legible_target_alone_and_frames_a_distant_one() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let ed = app.editor_mut().expect("editor");
        ed.viewport = [0., 0., 1200., 800.];
        ed.set_camera([0., 0.], 1.);
        assert_eq!(ed.camera_for([100., 100., 600., 400.]), None);
        let (center, zoom) = ed.camera_for([5000., 3000., 1600., 1000.]).expect("off screen");
        assert!(zoom < 1. && zoom > 0.4, "zoomed to fit, {zoom}");
        assert!((center[0] - 5800.).abs() < 1.);
        // Far below at a small size: fly there and zoom in, never past 100%.
        ed.set_camera([0., 0.], 0.1);
        let (_, zoom) = ed.camera_for([100., 9000., 300., 200.]).expect("tiny");
        assert_eq!(zoom, 1.);
    }
}
