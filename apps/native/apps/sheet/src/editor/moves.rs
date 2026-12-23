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

    /// Moves free-positioned layers, each given with its left and top at the press, `by` page
    /// points as one undo step.
    pub fn commit_move(&mut self, db: &Db, layers: &[(NodeId, f32, f32)], by: [f32; 2]) {
        let patches = layers.iter().map(|(id, left, top)| {
            let mut styles = BTreeMap::from([("left".into(), Some(fmt_px(left + by[0]))), ("top".into(), Some(fmt_px(top + by[1])))]);
            if layers.len() == 1 {
                self.keep_constraints(id, &mut styles);
            } else {
                self.shift_constraints(id, by, &mut styles);
            }
            (id.clone(), styles)
        }).collect();
        self.patch_layers(db, patches, "Move");
    }

    /// Moves flow layers to `drop`, in the order they have now, as one undo step.
    pub fn commit_flow_drops(&mut self, db: &Db, ids: &[NodeId], drop: FlowDrop) {
        let mut ids: Vec<_> = ids.iter().filter(|id| self.can_move(id)).filter_map(|id| Some((id, self.doc.nodes.get(id)?.order()))).collect();
        ids.sort_by(|a, b| a.1.total_cmp(&b.1));
        let step = drop.room / ids.len().max(1) as f64;
        let mut orders: Vec<_> = ids.iter().enumerate().map(|(i, (id, _))| ((*id).clone(), drop.order + step * i as f64)).collect();
        let moved = orders.len();
        let siblings = drop.parent.as_ref().map_or_else(|| self.doc.visible_roots(&None), |id| self.index.children(id).to_vec());
        let mut line: Vec<_> = siblings.into_iter().filter(|id| !orders.iter().any(|(moved, _)| moved == id)).collect();
        let at = drop.before.as_ref().and_then(|next| line.iter().position(|id| id == next)).unwrap_or(line.len());
        let order = |id: &NodeId| self.doc.nodes.get(id).map(Node::order);
        let around = line[..at].last().and_then(order).into_iter().chain(orders.iter().map(|(_, order)| *order)).chain(line.get(at).and_then(order));
        if !around.is_sorted_by(|a, b| a < b) {
            // Repeated drops in one place used up the orders there: space every sibling out again.
            line.splice(at..at, orders.into_iter().map(|(id, _)| id));
            orders = line.into_iter().enumerate().map(|(i, id)| (id, (i + 1) as f64 * 1024.0)).collect();
        }
        let ops = orders.into_iter().map(|(id, order)| Operation::NodeMove { id, parent_id: drop.parent.clone(), order }).collect();
        self.commit_drag(db, "Move layer", ops, moved);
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
        self.commit_drag(db, label, ops, moved);
    }

    /// Saves a drag of `moved` layers, and says why the rest of the selection did not follow.
    fn commit_drag(&mut self, db: &Db, label: &str, ops: Vec<Operation>, moved: usize) {
        if moved == 0 {
            return;
        }
        // Layers left in another container leave the selection once this saves.
        let left = self.selection().count().saturating_sub(moved);
        let Some(inverse) = self.commit(db, &Transaction::new(label, ops)) else { return };
        self.record_undo(inverse);
        if left > 0 {
            let layers = if left == 1 { "1 selected layer".to_owned() } else { format!("{left} selected layers") };
            self.status = Some(format!("{layers} stayed put. Locked layers don't move, and layers in a layout move separately from free-positioned ones."));
        }
    }
}

#[cfg(test)]
mod tests;
