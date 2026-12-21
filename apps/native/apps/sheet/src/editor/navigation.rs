use super::{Document, Editor, Gesture, HashSet, Node, NodeId, Operation, Transaction};
use sheet_db::Db;

impl Editor {
    pub fn layer_has_children(&self, id: &str) -> bool {
        match self.index.children(id) {
            [] => false,
            [only] => self.in_instance.contains(id) || self.doc.element(only).is_some(),
            _ => true,
        }
    }

    pub fn read_folds(db: &Db, design: &str, doc: &Document) -> Result<HashSet<NodeId>, sheet_db::DbError> {
        if let Some(ids) = db.saved_collapsed_layers(design)? {
            return Ok(ids.into_iter().collect());
        }
        const OVERVIEW: usize = 12;
        let index = doc.index();
        let mut folded = HashSet::new();
        let pages = doc.roots.iter().filter(|id| doc.is_page_node(id)).map(|id| index.children(id));
        for roots in std::iter::once(doc.roots.as_slice()).chain(pages) {
            let groups = roots.iter().filter(|id| !doc.is_page_node(id) && match index.children(id) {
                [] => false,
                [only] => doc.element(only).is_some(),
                _ => true,
            });
            if groups.clone().nth(OVERVIEW - 1).is_some() {
                folded.extend(groups.cloned());
            }
        }
        Ok(folded)
    }

    /// Select a single sibling set, skipping hidden and locked layers as canvas hits do.
    pub fn select_page_layers(&mut self) {
        let layers: Vec<_> = self.rows.iter()
            .filter(|(id, depth)| *depth == 0 && self.can_move(id) && self.doc.hidden_by(id).is_none())
            .map(|(id, _)| id.clone()).collect();
        let mut layers = layers.into_iter();
        self.select(layers.next());
        self.additional_selection.extend(layers);
        self.refresh_common_styles();
        self.rows_gen += 1;
    }

    pub fn fold_page_layers(&mut self, db: &Db, collapse: bool) {
        if collapse {
            self.collapsed.extend(self.rows.windows(2)
                .filter(|pair| pair[0].1 == 0 && pair[1].1 > 0)
                .map(|pair| pair[0].0.clone()));
        } else {
            self.collapsed.retain(|id| sheet_render::page_of(&self.doc, id) != self.page);
        }
        self.save_layer_folds(db);
    }

    pub fn selection_area(&self) -> Option<[f32; 4]> {
        self.selection().filter_map(|id| {
            self.displayed_rect(id).or_else(|| {
                let Node::Text(text) = self.doc.nodes.get(id)? else { return None };
                self.displayed_rect(text.parent_id.as_deref()?)
            })
        }).reduce(|[x, y, w, h], [l, t, width, height]| {
            let (left, top) = (x.min(l), y.min(t));
            [left, top, (x + w).max(l + width) - left, (y + h).max(t + height) - top]
        })
    }

    /// Explicit navigation wins over an insert flight or an agent glide.
    pub fn reveal_selection_now(&mut self) {
        self.agent_motion.cancel_insert();
        self.agent_motion.pause_follow();
        self.reveal_selection();
    }

    pub fn reveal_selection(&mut self) {
        if !self.fitted || self.prototype.is_some() || self.agent_motion.moving_camera()
            || matches!(self.gesture, Gesture::Panning { .. } | Gesture::Resizing { .. } | Gesture::Styling { .. } | Gesture::ZoomMarquee { .. })
        { return; }
        let Some(rect) = self.selection_area() else { return };
        let mut pan = self.pan;
        for axis in 0..2 {
            let start = rect[axis] * self.zoom + pan[axis];
            let size = rect[axis + 2] * self.zoom;
            let viewport = self.viewport[axis + 2];
            let inset = if axis == 0 { 20.0 } else { 28.0 };
            let trailing = if axis == 1 && size + 108.0 < viewport { 80.0 } else { inset };
            let end = viewport - trailing;
            if end <= inset { continue; }
            let new_start = if size <= end - inset {
                start.clamp(inset, (end - size).max(inset))
            } else if start >= end || start + size <= inset {
                (viewport - size) * 0.5
            } else {
                start
            };
            pan[axis] += new_start - start;
        }
        if pan != self.pan { self.set_camera(pan, self.zoom); }
    }

    pub fn toggle_layer_state(&mut self, db: &Db, id: &str, lock: bool) {
        let mut state = self.doc.layer_state(id);
        let label = if lock {
            state.locked = !state.locked;
            if state.locked { "Lock layer" } else { "Unlock layer" }
        } else {
            state.hidden = !state.hidden;
            if state.hidden { "Hide layer" } else { "Show layer" }
        };
        self.transact(db, Transaction::new(label, vec![Operation::LayerSetState { id: id.to_owned(), state }]));
        if !state.hidden && self.is_selected(id) { self.reveal_selection(); }
    }

    pub fn find_layers(&self) -> Vec<NodeId> {
        let Some(search) = self.layer_find.as_ref().map(|q| q.text.trim()).filter(|q| !q.is_empty()) else { return Vec::new() };
        let query = search.to_lowercase();
        let matches = |s: &str| s.to_lowercase().contains(&query);
        let mut results = Vec::new();
        let mut pending = self.doc.visible_roots(&self.page);
        pending.reverse();
        while let Some(id) = pending.pop() {
            let kids = self.index.children(&id);
            let simple = matches!(kids, [only] if matches!(self.doc.nodes.get(only), Some(Node::Text(_))));
            if self.page.as_ref() != Some(&id) && (matches(&self.doc.layer_name(&id))
                || simple && matches!(self.doc.nodes.get(&kids[0]), Some(Node::Text(t)) if matches(&t.text))
                || self.doc.element(&id).is_some_and(|e| e.styles.values().any(|v| matches(v)))
                || self.doc.instance_rooted_at(&id).and_then(|i| self.doc.components.get(&i.component_id)).is_some_and(|c| matches(&c.name)))
            {
                results.push(id);
            }
            if !simple { pending.extend(kids.iter().rev().cloned()); }
        }
        results
    }
}
