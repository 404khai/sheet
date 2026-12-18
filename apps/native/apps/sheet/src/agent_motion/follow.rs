//! Following an agent. The camera flies to each place an agent writes, pulling
//! back for a long jump, the way you would watch over someone's shoulder. Any pan
//! or zoom of your own pauses it, and the pill at the top of the canvas resumes it.

use std::time::{Duration, Instant};

mod insert;
pub(super) use insert::InsertReveal;

use rune::{El, Tx, row};

use super::{AgentMotion, Area, dither};
use crate::{
    App,
    editor::{Editor, MAX_ZOOM, MIN_ZOOM},
    icons::{icon, presence_mark},
    theme::{Theme, mo, ty},
    widgets::{Felt, label},
};

/// Room kept around a followed frame, and under the pill at the top.
const MARGIN: f32 = 72.;
const TOP: f32 = 60.;
/// A target this much of the canvas across is legible where it is.
const LEGIBLE: f32 = 0.3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Follow {
    #[default]
    On,
    /// You moved the camera, or pressed the pill's ×.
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
}

fn ease(t: f32) -> f32 {
    let p = t.clamp(0., 1.);
    if p < 0.5 { 4. * p * p * p } else { 1. - (2. - 2. * p).powi(3) / 2. }
}

impl Glide {
    pub(super) fn new(from: ([f32; 2], f32), to: ([f32; 2], f32), viewport: [f32; 2]) -> Self {
        let ([a, b], z0) = from;
        let ([c, d], z1) = to;
        // The distance in screens at the nearer of the two zooms.
        let screens = (c - a).hypot(d - b) * z0.min(z1) / viewport[0].max(viewport[1]).max(1.);
        Self {
            start: Instant::now(),
            from,
            to,
            lift: ((screens - 0.6) * 0.6).clamp(0., 0.9),
            length: 0.55 + 0.3 * (screens / 3.).min(1.),
        }
    }

    /// The camera at `age` seconds: a pan, a zoom, and whether the flight has landed.
    pub(super) fn at(&self, age: f32, [vw, vh]: [f32; 2]) -> ([f32; 2], f32, bool) {
        let p = ease(age / self.length);
        let ([a, b], z0) = self.from;
        let ([c, d], z1) = self.to;
        let center = [a + (c - a) * p, b + (d - b) * p];
        let zoom = (z0.ln() + (z1.ln() - z0.ln()) * p).exp() / (1. + self.lift * 4. * p * (1. - p));
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        ([vw * 0.5 - center[0] * zoom, vh * 0.5 - center[1] * zoom], zoom, age >= self.length)
    }
}

impl AgentMotion {
    pub fn following(&self) -> bool {
        self.follow == Follow::On && !self.reduced.get()
    }

    pub(super) fn pause_follow(&mut self) {
        if self.present {
            self.follow = Follow::Paused;
        }
        self.glide = None;
    }

    fn resume_follow(&mut self) {
        self.follow = Follow::On;
        // Fly to where the agent is now, not only to its next write.
        self.followed = None;
    }
}

impl Editor {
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
        let visible = sx >= 0. && sy >= 0. && sx + sw <= vw && sy + sh <= vh;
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
        if let Some(insert) = self.agent_motion.insert.take() {
            return self.step_insert(insert, tx);
        }
        if !self.agent_motion.following() || self.prototype.is_some() || !self.gesture.is_idle() {
            self.agent_motion.glide = None;
            return false;
        }
        let target = self.agent_motion.trace.as_ref().filter(|t| t.follows).and_then(|t| match t.rects.first() {
            Some(&area @ Area::Layer(rect)) => Some((t.call, area, rect)),
            _ => None,
        });
        if let Some((call, area, rect)) = target
            && self.agent_motion.followed != Some((call, area))
        {
            self.agent_motion.followed = Some((call, area));
            if let Some(to) = self.camera_for(rect) {
                let [_, _, vw, vh] = self.viewport;
                let from = (self.to_page([vw * 0.5, vh * 0.5]), self.zoom);
                self.agent_motion.glide = Some(Glide::new(from, to, [vw, vh]));
            }
        }
        let Some(glide) = self.agent_motion.glide else { return false };
        let [_, _, vw, vh] = self.viewport;
        let (pan, zoom, landed) = glide.at(glide.start.elapsed().as_secs_f32(), [vw, vh]);
        self.set_camera(pan, zoom);
        self.fitted = true;
        if landed {
            self.agent_motion.glide = None;
        } else {
            tx.wake_after(Duration::from_millis(16));
        }
        true
    }
}

/// The pill at the top of the canvas while an agent works here: who you are
/// following, with × to stop, or a button to follow again.
pub(crate) fn pill(t: &Theme, ed: &Editor) -> El {
    let now = sheet_db::now_ms();
    let branch = ed.branch.as_ref().map(|b| b.id.as_str());
    let agent = ed
        .agents
        .iter()
        .filter(|a| dither::working(a, now))
        .filter(|a| a.intent.as_ref().is_none_or(|i| i.draft.as_deref() == branch))
        .max_by_key(|a| a.call);
    let Some(agent) = agent.filter(|_| ed.prototype.is_none() && !ed.agent_motion.reduced.get()) else {
        return rune::el();
    };
    let name = agent.agent.name.clone();
    let following = ed.agent_motion.following();
    let shell = crate::theme::glass(
        t,
        row().key("follow").h(30.).pl(6.).pr(if following { 4. } else { 10. }).gap(6.).radius(15.).continuous_corners().items_center(),
        15.,
        crate::lens::Glass::chrome(t.dark),
    )
    .transition(rune::Transition::scale(0.94).combined(rune::Transition::opacity()))
    .transition_motion(mo::ENTER, mo::EXIT)
    .child(rune::el().size(18., 18.).center().child(presence_mark(agent.agent.kind, 16., t.ink)));
    if following {
        shell
            .label(format!("Following {name}"))
            .child(label(format!("Following {name}"), ty::XS, t.muted_fg))
            .child(
                row().key("follow/stop").size(20., 20.).radius(10.).center().hover(t.hover).focusable(true).felt()
                    .label("Stop following").help("Stop following. Moving the canvas also stops it.")
                    .child(icon("close", 9., t.muted_fg))
                    .on_press(|s: &mut App| {
                        if let Some(e) = s.editor_mut() {
                            e.agent_motion.pause_follow();
                        }
                    }),
            )
    } else {
        shell
            .hover(t.hover).focusable(true).felt().press_scale(mo::PRESS)
            .label(format!("Follow {name}")).help(format!("Move the canvas with {name} as it works"))
            .child(label(format!("Follow {name}"), ty::XS, t.ink))
            .on_press(|s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.agent_motion.resume_follow();
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_flight_pulls_back_and_lands_exactly() {
        let viewport = [1200., 800.];
        let glide = Glide::new(([0., 0.], 1.), ([6000., 0.], 0.8), viewport);
        assert!(glide.lift > 0.5, "a jump of several screens pulls back");
        let (_, mid, _) = glide.at(glide.length * 0.5, viewport);
        assert!(mid < 0.8 * 0.75, "zoom at mid-flight {mid}");
        let (pan, zoom, landed) = glide.at(glide.length, viewport);
        assert!(landed);
        assert!((zoom - 0.8).abs() < 1e-4);
        assert!((pan[0] - (600. - 6000. * 0.8)).abs() < 0.01 && (pan[1] - 400.).abs() < 0.01);
        let hop = Glide::new(([0., 0.], 1.), ([200., 0.], 1.), viewport);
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
