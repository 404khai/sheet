//! Live input is scoped to one frame at a time. The editor keeps its own
//! selection, document and camera while the session moves between frames.

use rune::{Cursor, Drag, Phase, Tx};
use sheet_model::NodeId;

use super::{Editor, Prototype, parent_chain, targets};
use crate::editor::{Gesture, Tool};

impl Prototype {
    /// Whether pointing at another frame may start it. A clicked frame keeps the
    /// session while it has a focused field, an open menu, a navigation
    /// history or something running. Crossing a neighbour must not lose Back.
    fn yields(&self) -> bool {
        let shows = |id: &NodeId| self.render.as_ref().and_then(|(doc, ..)| doc.element(id))
            .is_some_and(|e| !e.attributes.contains_key("hidden"));
        let popup = || self.placed.keys().chain(self.hovers.iter().map(|(_, target)| target)).any(shows);
        self.active.is_none() && self.touch.is_none() && (self.entered.as_ref() != Some(&self.current)
            || self.trail.is_empty() && self.focused.is_none() && self.leaving.is_empty() && !popup()
                && self.timers.is_empty() && self.momentum.is_none() && !self.animating)
    }
}

impl Editor {
    pub(crate) fn playable_root(&self, frame: &str) -> bool {
        self.responds_live(frame)
    }

    pub(crate) fn presenting(&self) -> bool {
        self.prototype.as_ref().is_some_and(|p| !p.inline)
    }

    /// The frame the pointer or navigation last entered in Live, which is the one in use.
    pub(crate) fn live_frame_entered(&self) -> Option<&NodeId> {
        self.prototype.as_ref().filter(|p| p.inline)?.entered.as_ref()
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
        if let Some(frame) = self.selected_live_frame() {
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
            || self.responds_live(&frame)).then_some(frame)
    }

    pub(crate) fn activate_inline(&mut self, frame: NodeId, tx: &mut Tx) {
        self.nav.clear_live();
        self.mount_inline(frame, tx);
    }

    fn mount_inline(&mut self, frame: NodeId, tx: &mut Tx) {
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
            self.mount_inline(frame.clone(), tx);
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

    /// Clears transient Live focus and press state for editor navigation without dispatching
    /// prototype blur actions that could replace the requested destination.
    pub(crate) fn clear_inline_focus(&mut self, tx: &mut Tx) {
        if let Some(mut play) = self.prototype.take() {
            play.focused = None;
            play.key_focus = false;
            play.hovered = None;
            play.press(None);
            play.camera = None;
            play.refresh(self, tx.clock());
            self.invalidate_play(&mut play);
            self.show_prototype(play);
        }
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
mod tests;
