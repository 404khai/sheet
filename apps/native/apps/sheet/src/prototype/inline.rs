//! Live input is scoped to one frame at a time. The editor keeps its own
//! selection, document and camera while the session moves between frames.

use rune::{Cursor, Drag, Phase, Tx};
use sheet_model::NodeId;

use super::{Editor, Prototype, frame_for, parent_chain, targets};
use crate::editor::{Gesture, Tool};

impl Editor {
    pub(crate) fn playable_root(&self, frame: &str) -> bool {
        self.can_play_live(frame, frame)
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
        if let Some(frame) = self.live_frame() {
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
        // Test the live tree, including open menus and scrolled content. Testing
        // just the active root would also let clicks pass through its neighbours.
        let hit = match self.prototype.as_ref().and_then(|play| play.render.as_ref()) {
            Some((_, styled, layout)) => self.hit_layout(styled, layout, 0, point, true),
            None => self.hit_layout(&self.styled, &self.layout, 0, point, true),
        }?;
        let frame = frame_for(&self.doc, &hit)?;
        (self.prototype.as_ref().is_some_and(|p| p.current == frame)
            || self.can_play_live(&frame, &frame)).then_some(frame)
    }

    pub(crate) fn activate_inline(&mut self, frame: NodeId, tx: &mut Tx) {
        if self.prototype.as_ref().is_some_and(|p| p.current == frame) { return; }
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
        play.reset_frame(&self.doc, tx.clock());
        play.refresh(self, tx.clock());
        self.show_prototype(play);
        self.canvas_gen += 1;
    }

    pub(crate) fn inline_hover(&mut self, point: Option<[f32; 2]>, tx: &mut Tx) {
        let over = point.and_then(|p| self.inline_frame_at(p));
        let changed = self.hovered != over;
        self.hovered = over;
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
                    self.show_prototype(play);
                    self.canvas_gen += 1;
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
        self.prototype.as_ref().is_some_and(|play| self.inline_frame_at(point).as_ref() == Some(&play.current))
            && self.prototype_wheel(point, delta, tx.clock())
    }
}

#[cfg(test)]
mod tests;
