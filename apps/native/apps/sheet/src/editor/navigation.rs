use super::{Document, Editor, Gesture, HashMap, HashSet, Node, NodeId, Operation, Transaction};
use sheet_db::Db;
use std::sync::{Arc, Weak};

/// One conservative rectangle per run of siblings. Keep the document's
/// order, so narrowing the search cannot reorder equal z-indices.
#[derive(Default)]
pub(super) struct FrameBounds {
    layout: Weak<sheet_layout::Layout>,
    by_parent: HashMap<usize, Siblings>,
}

struct Siblings {
    blocks: Vec<[f32; 4]>,
    widest: f32,
}

impl Siblings {
    const BLOCK: usize = 64;

    fn new(ed: &Editor, parent: usize) -> Self {
        let boxes = &ed.layout.boxes;
        let mut widest = 0_f32;
        let blocks = boxes[parent].children.chunks(Self::BLOCK).map(|indices| {
            let mut bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
            for &i in indices {
                let b = &boxes[i];
                widest = widest.max(b.rect[2]);
                // SVG overflow is unbounded. Distance to a transformed
                // frame is measured in its own coordinates when zooming.
                if b.unclipped_svg || !ed.styled.nodes[b.styled].style.transforms().is_empty() {
                    bounds = [f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY];
                    continue;
                }
                let [x, y, w, h] = b.rect;
                for [left, top, right, bottom] in [b.paint_bounds, b.hit_bounds, [x, y, x + w, y + h]] {
                    bounds[0] = bounds[0].min(left);
                    bounds[1] = bounds[1].min(top);
                    bounds[2] = bounds[2].max(right);
                    bounds[3] = bounds[3].max(bottom);
                }
            }
            bounds
        }).collect();
        Self { blocks, widest }
    }

    /// Leave the original slice in place if nothing was excluded.
    fn filter(&self, frames: &[usize], include: impl Fn([f32; 4]) -> bool) -> Option<Vec<usize>> {
        let mut out: Option<Vec<usize>> = None;
        for (i, (&bounds, block)) in self.blocks.iter().zip(frames.chunks(Self::BLOCK)).enumerate() {
            if !include(bounds) {
                out.get_or_insert_with(|| frames[..i * Self::BLOCK].to_vec());
            } else if let Some(out) = &mut out {
                out.extend_from_slice(block);
            }
        }
        out
    }
}

impl Editor {
    fn frame_blocks(&self, parent: usize) -> Option<std::cell::RefMut<'_, Siblings>> {
        let frames = &self.layout.boxes[parent].children;
        if frames.len() < 1024 { return None; }
        let mut index = self.frame_bounds.borrow_mut();
        // A layout replacement or an in-place Arc::make_mut invalidates
        // the weak identity without keeping an old tree alive.
        if index.layout.as_ptr() != Arc::as_ptr(&self.layout) {
            index.layout = Arc::downgrade(&self.layout);
            index.by_parent.clear();
        }
        Some(std::cell::RefMut::map(index, |index| {
            index.by_parent.entry(parent).or_insert_with(|| Siblings::new(self, parent))
        }))
    }

    pub(crate) fn indexed_width(&self, parent: usize) -> Option<f32> {
        self.frame_blocks(parent).map(|index| index.widest)
    }

    pub(crate) fn frame_candidates(&self, parent: usize, [l, t, r, b]: [f32; 4]) -> Option<Vec<usize>> {
        self.frame_blocks(parent)?.filter(&self.layout.boxes[parent].children, |[x0, y0, x1, y1]| {
            x1 >= l && y1 >= t && x0 <= r && y0 <= b
        })
    }

    /// The closest frame in any one block bounds the distance we need to
    /// search. A screen-sized query would cover every frame at fit zoom.
    pub(super) fn zoom_candidates(&self, parent: usize, [x, y]: [f32; 2]) -> Option<Vec<usize>> {
        let index = self.frame_blocks(parent)?;
        let frames = &self.layout.boxes[parent].children;
        let distance = |[l, t, r, b]: [f32; 4]| {
            let dx = (l - x).max(x - r).max(0.);
            let dy = (t - y).max(y - b).max(0.);
            dx * dx + dy * dy
        };
        let (block, _) = index.blocks.iter().enumerate()
            .min_by(|(_, a), (_, b)| distance(**a).total_cmp(&distance(**b)))?;
        let start = block * Siblings::BLOCK;
        let sample = &frames[start..frames.len().min(start + Siblings::BLOCK)];
        let (nearest, _) = self.nearest_zoom_limit([x, y], sample);
        // Include ties and allow for rounding in the block's right/bottom edges.
        let radius = nearest.sqrt() + 0.5;
        index.filter(frames, |bounds| distance(bounds) <= radius * radius)
    }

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

    /// Top-level frames on the current page, in document (layer) order.
    pub fn page_frames(&self) -> Vec<NodeId> {
        let roots: Vec<NodeId> = match &self.page {
            Some(page) => self.index.children(page).to_vec(),
            None => self.doc.visible_roots(&None),
        };
        roots
            .into_iter()
            .filter(|id| self.doc.element(id).is_some() && !self.doc.is_page_node(id) && self.doc.hidden_by(id).is_none())
            .collect()
    }

    /// Which top-level frame contains the primary selection, when one does.
    fn frame_index_of_selection(&self, frames: &[NodeId]) -> Option<usize> {
        let mut at = self.selected.as_deref()?;
        loop {
            if let Some(i) = frames.iter().position(|frame| frame == at) {
                return Some(i);
            }
            if self.page.as_deref() == Some(at) {
                return None;
            }
            at = self.doc.nodes.get(at)?.parent_id()?;
        }
    }

    /// Select the next or previous top-level frame and fit the viewport to it.
    /// Wraps around; does nothing when the page has no frames.
    pub fn cycle_frame(&mut self, previous: bool) {
        let frames = self.page_frames();
        if frames.is_empty() {
            return;
        }
        let at = self.frame_index_of_selection(&frames);
        let index = if previous {
            at.map_or(frames.len() - 1, |i| (i + frames.len() - 1) % frames.len())
        } else {
            at.map_or(0, |i| (i + 1) % frames.len())
        };
        let target = frames[index].clone();
        self.select(Some(target.clone()));
        self.expand_to(&target);
        self.zoom_to_selection();
    }
}
