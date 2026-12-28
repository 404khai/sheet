//! Live runs one frame as a document of its own: the frame and the page box it
//! sits in. Hovering, pressing, scrolling and animating then cost that frame,
//! however many layers its page or its file has. The canvas paints it over the
//! committed page, whose other frames never notice.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use sheet_css::StyledTree;
use sheet_css::cascade::Sheets;
use sheet_layout::Layout;
use sheet_model::{Document, NodeId};

use super::{Editor, Frame, Prototype, frame_for, scroll_boxes, tree_ids};

#[derive(Default)]
pub(super) struct Stage {
    version: u64,
    /// What media rules see while the current frame plays: smaller for a maximized phone.
    viewport: (f32, f32),
    /// `None` for a frame that needs the rest of its page to lay out.
    scopes: HashMap<NodeId, Option<Arc<Document>>>,
    page: Option<Arc<Document>>,
    /// Frames the session has left, which keep their switches, text and scroll.
    rested: HashMap<NodeId, (u64, Frame)>,
}

impl Stage {
    fn sync(&mut self, ed: &Editor, viewport: (f32, f32)) {
        if self.version != ed.version || self.viewport != viewport {
            *self = Self { version: ed.version, viewport, ..Default::default() };
        }
    }

    pub(super) fn scope(&mut self, ed: &Editor, frame: &str) -> Option<Arc<Document>> {
        if let Some(scope) = self.scopes.get(frame) { return scope.clone(); }
        let scope = isolate(ed, frame, self.viewport).map(Arc::new);
        self.scopes.insert(frame.to_owned(), scope.clone());
        scope
    }

    fn page(&mut self, ed: &Editor) -> Arc<Document> {
        self.page.get_or_insert_with(|| {
            let roots = ed.doc.visible_roots(&ed.page);
            let ids: Vec<_> = roots.iter().flat_map(|id| tree_ids(&ed.doc, id)).collect();
            Arc::new(ed.doc.project(roots, ids))
        }).clone()
    }
}

/// The frame with its page box, without checking that it lays out alone.
/// A rule counts when its media query holds at any of `viewports`.
pub(super) fn project(ed: &Editor, frame: &str, viewports: &[(f32, f32)]) -> Document {
    let mut ids = tree_ids(&ed.doc, frame);
    // `.screen:nth-child(2)` and `.screen + .screen` count the frames beside this one.
    let beside = ed.doc.element(frame).is_some_and(|e| viewports.iter().any(|&v| Sheets::compile_cached(&ed.doc, v).reads_siblings_of(e)));
    let mut roots = match &ed.page {
        Some(page) => {
            if beside { ids.extend(ed.index.children(page).iter().filter(|id| *id != frame).cloned()); }
            ids.push(page.clone());
            return ed.doc.project(vec![page.clone()], ids);
        }
        None if beside => ed.doc.visible_roots(&None),
        None => vec![frame.to_owned()],
    };
    ids.extend(roots.iter().filter(|id| *id != frame).cloned());
    roots.dedup();
    ed.doc.project(roots, ids)
}

fn isolate(ed: &Editor, frame: &str, viewport: (f32, f32)) -> Option<Document> {
    let e = ed.doc.element(frame)?;
    if e.parent_id.as_deref() != ed.page.as_deref() { return None; }
    let viewports = [sheet_render::page_box(&ed.doc, &ed.page), viewport];
    let page = ed.page.as_deref().and_then(|id| ed.doc.element(id));
    // `.screen:hover + .screen` and `.page:hover .screen` restyle frames this one does not hold.
    if viewports.iter().any(|&v| {
        let sheets = Sheets::compile_cached(&ed.doc, v);
        sheets.input_reaches_siblings_of(e) || sheets.input_reaches_page(page)
    }) {
        return None;
    }
    let parent = match &ed.page {
        Some(page) => {
            let &i = ed.layout.by_node.get(page)?;
            if !ed.styled.nodes[ed.layout.boxes[i].styled].style.transforms().is_empty() { return None; }
            i
        }
        None => 0,
    };
    let &at = ed.layout.by_node.get(frame)?;
    let boxes = &ed.layout.boxes;
    if boxes[parent].children.as_slice() != [at] && !sheet_render::anchored_root(&ed.styled.nodes[boxes[at].styled].style) {
        return None;
    }
    let doc = project(ed, frame, &viewports);
    let size = sheet_render::page_box(&doc, &ed.page);
    let (styled, layout) = sheet_render::lay_out_live_in(&doc, &ed.page, size, &ed.images, Default::default());
    let alone = *layout.by_node.get(frame)?;
    // The committed page is the reference. Anything it does differently, such as
    // a flow layout that stretches the page, keeps the frame on the page's path.
    same((&ed.styled, &ed.layout, at), (&styled, &layout, alone)).then_some(doc)
}

fn same(page: (&StyledTree, &Layout, usize), alone: (&StyledTree, &Layout, usize)) -> bool {
    let mut stack = vec![(page.2, alone.2)];
    while let Some((i, j)) = stack.pop() {
        let (a, b) = (&page.1.boxes[i], &alone.1.boxes[j]);
        let (p, q) = (&page.0.nodes[a.styled], &alone.0.nodes[b.styled]);
        if a.anonymous != b.anonymous || a.children.len() != b.children.len() || p.node_id() != q.node_id()
            || a.rect.iter().zip(b.rect).any(|(a, b)| (a - b).abs() > 0.01)
            || !(Arc::ptr_eq(&p.style, &q.style) || p.style == q.style)
        {
            return false;
        }
        stack.extend(a.children.iter().copied().zip(b.children.iter().copied()));
    }
    true
}

/// Whether `frame` still stands among the page's other frames as committed: out of
/// their flow, and as far to the front. `styled` holds it as it is now.
pub(super) fn keeps_place(ed: &Editor, styled: &StyledTree, frame: &str) -> bool {
    let style = |tree: &StyledTree| tree.by_id.get(frame).map(|&i| tree.nodes[i].style.clone());
    let (Some(was), Some(now)) = (style(&ed.styled), style(styled)) else { return true };
    let parent = ed.page.as_ref().map_or(Some(0), |page| ed.layout.by_node.get(page).copied());
    let alone = parent.is_some_and(|i| ed.layout.boxes[i].children.len() < 2);
    alone || was.position == now.position && was.z_index == now.z_index && sheet_render::anchored_root(&now)
}

impl Prototype {
    /// Whether what the session changed on `frame` itself could matter beside it, or
    /// make what stands beside it matter.
    fn ties_siblings(&self, ed: &Editor, frame: &str) -> bool {
        let (Some(attrs), Some(e)) = (self.attrs.get(frame), ed.doc.element(frame)) else { return false };
        let mut live = e.clone();
        for (name, value) in attrs {
            match value {
                Some(value) => { live.attributes.insert(name.into(), value.clone()); }
                None => { live.attributes.remove(name.as_str()); }
            }
        }
        [sheet_render::page_box(&ed.doc, &ed.page), self.viewport(ed)].into_iter().any(|v| {
            let sheets = Sheets::compile_cached(&ed.doc, v);
            sheets.ties_siblings_of(e) || sheets.ties_siblings_of(&live)
        })
    }

    /// The document the current frame runs in. Frames left with changes are laid
    /// out at rest; the whole page runs only when a frame cannot stand alone.
    pub(super) fn set_stage(&mut self, ed: &Editor) -> Arc<Document> {
        self.stage.sync(ed, self.viewport(ed));
        let on_page = |id: &NodeId| frame_for(&ed.doc, id)
            .filter(|f| *f != self.current && ed.doc.nodes.get(f).is_some_and(|n| n.parent_id() == ed.page.as_deref()));
        let touched: HashSet<NodeId> = self.attrs.keys().chain(self.texts.keys()).chain(self.placed.keys())
            .chain(self.animation_names.keys()).chain(self.scroll.keys()).filter_map(on_page).collect();
        for frame in self.changed.iter().filter_map(on_page) { self.stage.rested.remove(&frame); }
        // The page's own mode, attributes and styles reach every frame on it.
        let page_touched = ed.page.as_ref().is_some_and(|page| self.mode.is_some() || self.attrs.contains_key(page)
            || self.placed.contains_key(page) || self.animation_names.contains_key(page));
        let tied = touched.iter().chain([&self.current]).any(|f| self.ties_siblings(ed, f));
        let scope = self.stage.scope(ed, &self.current)
            .filter(|_| !page_touched && !tied && touched.iter().all(|f| self.stage.scope(ed, f).is_some()));
        let was = std::mem::replace(&mut self.isolated, scope.is_some());
        self.repaint |= self.render.is_some() && self.isolated && !was;
        let Some(scope) = scope else { return self.run_whole(ed) };
        self.stage.rested.retain(|frame, _| touched.contains(frame));
        for frame in touched {
            if self.stage.rested.contains_key(&frame) { continue; }
            let Some(doc) = self.stage.scope(ed, &frame) else { continue };
            let doc = self.runtime_doc(ed, &doc, &frame);
            let size = sheet_render::page_box(&doc, &ed.page);
            let (styled, layout) = sheet_render::lay_out_live_in(&doc, &ed.page, size, &ed.images, Default::default());
            if !keeps_place(ed, &styled, &frame) { return self.run_whole(ed); }
            let mut rest = (Arc::new(doc), Arc::new(styled), Arc::new(layout));
            scroll_boxes(&mut rest, &self.scroll);
            self.stage.rested.insert(frame, (crate::editor::next_frame_gen(), rest));
        }
        scope
    }

    /// Runs the whole page, for a frame that cannot stand alone.
    pub(super) fn run_whole(&mut self, ed: &Editor) -> Arc<Document> {
        self.isolated = false;
        self.stage.rested.clear();
        self.stage.page(ed)
    }

    /// The live version of `frame`, when it differs from the committed page.
    pub(crate) fn overlay(&self, frame: &str) -> Option<(u64, &Frame)> {
        if !self.isolated { return None; }
        if frame == self.current { return Some((self.paint_gen, self.render.as_ref()?)); }
        self.stage.rested.get(frame).map(|(generation, frame)| (*generation, frame))
    }

    pub(crate) fn overlays(&self) -> impl Iterator<Item = (&NodeId, u64, &Frame)> {
        self.render.as_ref().map(|frame| (&self.current, self.paint_gen, frame)).into_iter()
            .chain(self.stage.rested.iter().map(|(id, (generation, frame))| (id, *generation, frame)))
            .filter(|_| self.isolated)
    }

    /// `frame` as the session has it at rest, when that differs from the committed page.
    pub(super) fn session_frame(&self, frame: &str) -> Option<&Frame> {
        if !self.isolated || frame == self.current { return self.basis.as_ref(); }
        self.stage.rested.get(frame).map(|(_, frame)| frame)
    }

    pub(crate) fn whole_page(&self) -> Option<&Frame> {
        self.render.as_ref().filter(|_| !self.isolated)
    }
}

impl Editor {
    /// The live version of the frame that holds `id`.
    pub(crate) fn live_frame(&self, id: &str) -> Option<&Frame> {
        let play = self.prototype.as_ref()?;
        play.whole_page().or_else(|| Some(play.overlay(&frame_for(&self.doc, id)?)?.1))
    }

    /// The topmost frame at `point`, following menus and scrolled content that
    /// reach outside a live frame's committed box.
    pub(super) fn frame_at(&self, point: [f32; 2]) -> Option<NodeId> {
        let play = self.prototype.as_deref();
        if let Some((_, styled, layout)) = play.and_then(Prototype::whole_page) {
            return frame_for(&self.doc, &self.hit_layout(styled, layout, 0, point, true)?);
        }
        let parent = match &self.page {
            Some(page) => *self.layout.by_node.get(page)?,
            None => 0,
        };
        let outer = &self.layout.boxes[parent];
        let outer_style = &self.styled.nodes[outer.styled].style;
        if parent != 0 && !outer_style.transforms().is_empty() {
            return frame_for(&self.doc, &self.hit_layout(&self.styled, &self.layout, 0, point, true)?);
        }
        let inside = |[x, y, w, h]: [f32; 4]| point[0] >= x && point[0] <= x + w && point[1] >= y && point[1] <= y + h;
        if parent != 0 && (!outer_style.visible || outer_style.opacity <= 0.001
            || crate::frame_cache::clips(outer_style) && !inside(outer.rect))
        {
            return None;
        }
        let id_of = |i: usize| self.styled.nodes[self.layout.boxes[i].styled].node_id();
        let live = |i: usize| play.and_then(|play| play.overlay(id_of(i)?));
        let [x, y] = point;
        let near = self.frame_candidates(parent, [x - 0.5, y - 0.5, x + 0.5, y + 0.5]);
        let mut under: Vec<usize> = near.as_deref().unwrap_or(&outer.children).iter().copied().filter(|&i| {
            let [l, t, r, b] = self.layout.boxes[i].hit_bounds;
            x >= l - 0.5 && x <= r + 0.5 && y >= t - 0.5 && y <= b + 0.5
        }).collect();
        under.extend(play.into_iter().flat_map(Prototype::overlays).filter_map(|(id, ..)| self.layout.by_node.get(id)));
        under.sort_unstable();
        under.dedup();
        sheet_render::paint::in_paint_order(&self.layout, &self.styled, &under).iter().rev().find_map(|&i| {
            let hit = match live(i) {
                Some((_, (_, styled, layout))) => {
                    let &root = layout.by_node.get(id_of(i)?)?;
                    self.hit_layout(styled, layout, root, point, true)
                }
                None => self.hit_layout(&self.styled, &self.layout, i, point, true),
            }?;
            frame_for(&self.doc, &hit)
        })
    }
}
