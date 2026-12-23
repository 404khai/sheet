//! Dragging the selection: one layer, or every selected sibling that can go along.

use std::collections::BTreeMap;

use sheet_db::Db;
use sheet_model::{Node, NodeId, Operation, Transaction};

use super::{Editor, FlowDrop, Gesture, fmt_px, style_operation};

impl Editor {
    /// The selected layer a press on `deepest` holds, when several are selected: dragging it
    /// takes the others along, so the press must not select it alone.
    pub fn held_layer(&self, deepest: &str) -> Option<NodeId> {
        if self.additional_selection.is_empty() {
            return None;
        }
        let mut at = Some(deepest);
        while let Some(id) = at {
            if self.is_selected(id) {
                return Some(id.to_owned());
            }
            at = self.doc.nodes.get(id).and_then(Node::parent_id);
        }
        None
    }

    /// The gesture a press on selected layer `id` starts. The other selected layers join when
    /// they are placed the way it is: free-positioned layers move, layers in the flow reorder.
    /// Pages and content bound to a component instance stay put.
    pub fn begin_move(&self, id: &str) -> Gesture {
        let others = || self.selection().filter(|other| *other != id);
        let flows = |id: &str| matches!(self.doc.nodes.get(id), Some(Node::Element(_))) && self.can_move(id) && self.movable(id).is_none();
        if let Some((left, top)) = self.movable(id) {
            let rest: Vec<_> = others().filter_map(|id| self.movable(id).map(|(left, top)| (id.clone(), left, top))).collect();
            let ids: Vec<&str> = std::iter::once(id).chain(rest.iter().map(|(id, ..)| id.as_str())).collect();
            let snap = self.snapping(&ids);
            Gesture::Moving { id: id.to_owned(), left, top, rest, moved: [0.0, 0.0], snap }
        } else if flows(id) {
            Gesture::Reordering { id: id.to_owned(), rest: others().filter(|id| flows(id)).cloned().collect(), moved: [0.0, 0.0], drop: None }
        } else {
            Gesture::Inert
        }
    }

    /// The layers that follow the pointer: those being dragged, else the one a press would drag.
    pub fn dragged(&self) -> Vec<NodeId> {
        match &self.gesture {
            Gesture::Moving { id, rest, .. } => std::iter::once(id).chain(rest.iter().map(|(id, ..)| id)).cloned().collect(),
            Gesture::Reordering { id, rest, .. } => std::iter::once(id).chain(rest).cloned().collect(),
            _ => self.selected.iter().cloned().collect(),
        }
    }

    /// Moves free-positioned layers, each given with its left and top, as one undo step.
    pub fn commit_move(&mut self, db: &Db, layers: &[(NodeId, f32, f32)]) {
        let patches = layers.iter().map(|(id, left, top)| {
            let mut styles = BTreeMap::from([("left".into(), Some(fmt_px(*left))), ("top".into(), Some(fmt_px(*top)))]);
            self.keep_constraints(id, &mut styles);
            (id.clone(), styles)
        }).collect();
        self.patch_layers(db, patches, "Move");
    }

    /// Moves flow layers to `drop`, in the order they have now, as one undo step.
    pub fn commit_flow_drops(&mut self, db: &Db, ids: &[NodeId], drop: FlowDrop) {
        let mut ids: Vec<_> = ids.iter().filter(|id| self.can_move(id)).filter_map(|id| Some((id, self.doc.nodes.get(id)?.order()))).collect();
        ids.sort_by(|a, b| a.1.total_cmp(&b.1));
        let step = drop.room / ids.len().max(1) as f64;
        let ops: Vec<_> = ids.iter().enumerate().map(|(i, (id, _))| Operation::NodeMove {
            id: (*id).clone(), parent_id: drop.parent.clone(), order: drop.order + step * i as f64,
        }).collect();
        if !ops.is_empty() {
            let before = self.revision();
            let moved = ops.len();
            self.transact(db, Transaction::new("Move layer", ops));
            self.note_left_behind(before, moved);
        }
    }

    /// Takes flow layers out of the flow (⌥-drag): `position: absolute` where they were
    /// dropped, `moved` page points from where they were laid out.
    pub fn commit_free_drops(&mut self, db: &Db, ids: &[NodeId], moved: [f32; 2]) {
        let patches = ids.iter().filter_map(|id| Some((id.clone(), self.free_drop_styles(id, moved)?))).collect();
        self.patch_layers(db, patches, "Place freely");
    }

    fn patch_layers(&mut self, db: &Db, patches: Vec<(NodeId, BTreeMap<String, Option<String>>)>, label: &str) {
        let moved = patches.len();
        let ops: Option<Vec<_>> = patches.into_iter().map(|(id, styles)| style_operation(&self.doc, &id, styles)).collect();
        let Some(ops) = ops else {
            self.status = Some("This part of the instance already has a different override. Clear it before restyling.".into());
            return;
        };
        if !ops.is_empty() {
            let before = self.revision();
            self.transact(db, Transaction::new(label, ops));
            self.note_left_behind(before, moved);
        }
    }

    /// Says why part of the selection did not follow a drag that saved.
    fn note_left_behind(&mut self, before: i64, moved: usize) {
        let left = self.selection().count().saturating_sub(moved);
        if left > 0 && !self.additional_selection.is_empty() && self.revision() != before {
            let layers = if left == 1 { "1 selected layer".to_owned() } else { format!("{left} selected layers") };
            self.status = Some(format!("{layers} stayed put. Locked layers don't move, and layers in a layout move separately from free-positioned ones."));
        }
    }
}

#[cfg(test)]
mod tests;
