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
    groups: Vec<[f32; 4]>,
    widest: f32,
    direct: bool,
}

impl Siblings {
    const BLOCK: usize = 16;
    const GROUP: usize = 32;

    fn new(ed: &Editor, parent: usize) -> Self {
        let boxes = &ed.layout.boxes;
        // A flex reorder, anonymous line or display:contents can make the
        // layout children differ from the document's direct children. Only
        // substitute one for the other when their order and membership agree.
        let children = &boxes[parent].children;
        let direct = children.iter().map(|&i| boxes[i].styled)
            .eq(ed.styled.nodes[boxes[parent].styled].children.iter().copied())
            && children.iter().all(|&i| !boxes[i].anonymous);
        let mut widest = 0_f32;
        let blocks: Vec<_> = children.chunks(Self::BLOCK).map(|indices| {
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
        let groups = blocks.chunks(Self::GROUP).map(|chunk| {
            chunk.iter().copied().fold(chunk[0], |[l, t, r, b], [x, y, u, v]| {
                [l.min(x), t.min(y), r.max(u), b.max(v)]
            })
        }).collect();
        Self { blocks, groups, widest, direct }
    }

    /// Leave the original slice in place if nothing was excluded.
    fn filter(&self, frames: &[usize], include: impl Fn([f32; 4]) -> bool) -> Option<Vec<usize>> {
        let mut out: Option<Vec<usize>> = None;
        for (group, &bounds) in self.groups.iter().enumerate() {
            let first = group * Self::GROUP;
            if !include(bounds) {
                out.get_or_insert_with(|| frames[..first * Self::BLOCK].to_vec());
                continue;
            }
            for (j, &block) in self.blocks[first..].iter().take(Self::GROUP).enumerate() {
                let i = (first + j) * Self::BLOCK;
                if !include(block) {
                    out.get_or_insert_with(|| frames[..i].to_vec());
                } else if let Some(out) = &mut out {
                    out.extend_from_slice(&frames[i..frames.len().min(i + Self::BLOCK)]);
                }
            }
        }
        out
    }
}

/// Test the child's border box against the parent's padding box before the
/// parent transform. For a rotated or skewed child the two rectangles must
/// overlap along both the parent's axes and the child's own axes.
fn intersects_clip(rect: [f32; 4], style: &sheet_css::ComputedStyle, [x, y, w, h]: [f32; 4]) -> bool {
    if w <= 0. || h <= 0. || rect[2] <= 0. || rect[3] <= 0. { return false; }
    let overlaps = |[l, t, width, height]: [f32; 4]| l < x + w && t < y + h && l + width > x && t + height > y;
    if style.transforms().is_empty() { return overlaps(rect); }
    let transform = sheet_render::paint::BoxTransform::new(rect, style);
    if !overlaps(transform.bounds(rect)) { return false; }

    let corners = [[x, y], [x + w, y], [x, y + h], [x + w, y + h]].map(|p| transform.unproject(p));
    (0..2).all(|axis| {
        corners.iter().flatten().any(|p| p[axis] > rect[axis])
            && corners.iter().flatten().any(|p| p[axis] < rect[axis] + rect[axis + 2])
    })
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

    /// Direct siblings in layer order. Animated and Play previews
    /// can move layers outside the bounds in the committed layout.
    pub(crate) fn sibling_candidates(&self, parent: Option<&str>, view: [f32; 4]) -> Option<Vec<usize>> {
        if self.motion_frame.is_some() || self.prototype.is_some() { return None; }
        let i = match parent {
            Some(id) => *self.layout.by_node.get(id)?,
            None => 0,
        };
        if !self.frame_blocks(i)?.direct { return None; }
        // The index is in the parent's layout coordinates. The query is in
        // page coordinates, so a transform anywhere above the children matters.
        let parent = self.layout.boxes[i].styled;
        if std::iter::successors(Some(parent), |&j| self.styled.nodes[j].parent)
            .any(|j| !self.styled.nodes[j].style.transforms().is_empty())
        {
            return None;
        }
        self.frame_candidates(i, view)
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
        // A sample need only bound the distance. Prefer the nearest block
        // in the nearest group, then filter all groups against that bound.
        let closest = |items: &[[f32; 4]]| items.iter().enumerate()
            .min_by(|(_, a), (_, b)| distance(**a).total_cmp(&distance(**b))).map(|(i, _)| i);
        let first = closest(&index.groups)? * Siblings::GROUP;
        let block = first + closest(&index.blocks[first..index.blocks.len().min(first + Siblings::GROUP)])?;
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
        self.select_layers(layers);
    }

    fn select_layers(&mut self, layers: Vec<NodeId>) {
        let mut layers = layers.into_iter();
        self.select(layers.next());
        self.additional_selection.extend(layers);
        self.refresh_common_styles();
    }

    /// Only a hit on the frame itself counts as blank space. Text, shapes, instances
    /// and frames held as part of a multi-selection keep their ordinary drag.
    pub fn frame_background(&self, id: &str) -> bool {
        self.doc.element(id).is_some_and(|e| e.parent_id == self.page && e.namespace == sheet_model::Namespace::Html)
            && !self.in_instance.contains(id)
            && (self.additional_selection.is_empty() || !self.is_selected(id))
            && self.index.children(id).iter().any(|child| self.doc.element(child).is_some() && self.layout.by_node.contains_key(child))
    }

    /// The press fixes the sibling set even if the pointer leaves the frame.
    /// Walk the styled children in document order, independent of layer panel folds.
    pub fn select_marquee(&mut self, frame: Option<&str>, [x, y, w, h]: [f32; 4], add: bool) {
        let parent = match frame {
            Some(id) => {
                let Some(&i) = self.styled.by_id.get(id) else { return };
                i
            }
            None => self.frame_parent(),
        };
        let scope = frame.or(self.page.as_deref());
        let container = &self.styled.nodes[parent];
        let clip = scope.filter(|_| crate::frame_cache::clips(&container.style))
            .and_then(|id| self.layout.by_node.get(id))
            .map(|&i| sheet_render::css_geom::padding_box(self.layout.boxes[i].rect, &container.style));
        let inside = |i: usize| {
            let id = self.frame_id(i)?;
            let style = &self.styled.nodes[i].style;
            if !style.visible || style.opacity <= 0.001 { return None; }
            let [l, t, width, height] = Self::projected_rect(&self.styled, &self.layout, id)?;
            let enclosed = width > 0. && height > 0. && l >= x && t >= y && l + width <= x + w && t + height <= y + h;
            if !enclosed { return None; }
            if let Some(clip) = clip {
                let rect = self.layout.boxes[*self.layout.by_node.get(id)?].rect;
                if !intersects_clip(rect, style, clip) { return None; }
            }
            self.can_move(id).then(|| id.to_owned())
        };
        let mut layers: Vec<_> = if let Some(near) = self.sibling_candidates(scope, [x, y, x + w, y + h]) {
            near.into_iter().filter_map(|i| inside(self.layout.boxes[i].styled)).collect()
        } else {
            container.children.iter().copied().filter_map(inside).collect()
        };
        if add && layers.is_empty() { return; }
        // Shift-click starts over in a different container. Within one container
        // keep the primary and never toggle off overlapping hits.
        if add && self.selected.as_ref().and_then(|id| self.doc.nodes.get(id)).is_some_and(|n| n.parent_id() == scope) {
            let selected: HashSet<_> = self.selection().collect();
            layers.retain(|id| !selected.contains(id));
            if layers.is_empty() { return; }
            self.focus_selection();
            self.additional_selection.extend(layers);
            self.refresh_common_styles();
        } else {
            self.select_layers(layers);
        }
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
            || matches!(self.gesture, Gesture::Panning { .. } | Gesture::Resizing { .. } | Gesture::Styling { .. } | Gesture::ZoomMarquee { .. } | Gesture::Selecting { .. })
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

    // The cascade keeps visible layers in preorder, including display:none
    // elements, with hidden layers omitted. During an open-page resize the
    // page wrapper may be absent and its children are directly under scope.
    fn frame_parent(&self) -> usize {
        self.page.as_ref().and_then(|id| self.styled.by_id.get(id)).copied().unwrap_or(0)
    }

    fn frame_id(&self, index: usize) -> Option<&str> {
        let node = &self.styled.nodes[index];
        node.tag()?;
        node.node_id()
    }

    /// Top-level frames on the current page, in document (layer) order.
    pub fn page_frames(&self) -> impl Iterator<Item = &str> {
        self.styled.nodes[self.frame_parent()].children.iter().filter_map(|&i| self.frame_id(i))
    }

    fn selected_frame_index(&self, parent: usize) -> Option<usize> {
        let mut i = *self.styled.by_id.get(self.selected.as_ref()?)?;
        while let Some(p) = self.styled.nodes[i].parent {
            if p == parent {
                self.frame_id(i)?;
                return self.styled.nodes[parent].children.binary_search(&i).ok();
            }
            i = p;
        }
        None
    }

    /// Select the next or previous top-level frame and fit the viewport to it.
    /// Wraps around; does nothing when the page has no frames.
    pub fn cycle_frame(&mut self, previous: bool) {
        let parent = self.frame_parent();
        let children = &self.styled.nodes[parent].children;
        let at = self.selected_frame_index(parent);
        let target = if previous {
            let (before, after) = children.split_at(at.unwrap_or(children.len()));
            before.iter().rev().chain(after.iter().rev()).find_map(|&i| self.frame_id(i))
        } else {
            let (before, after) = children.split_at(at.map_or(0, |i| i + 1));
            after.iter().chain(before).find_map(|&i| self.frame_id(i))
        };
        let Some(target) = target else { return };
        // A top-level frame has no layer ancestors to unfold.
        self.select(Some(target.to_owned()));
        self.zoom_to_selection();
    }
}
