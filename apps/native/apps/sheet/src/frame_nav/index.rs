//! What the navigator knows about each frame, read once per layout. A page of a thousand
//! frames then costs a drawn window nothing to look up.

use std::collections::HashMap;
use std::sync::Arc;

use sheet_db::comments::Anchor;
use sheet_model::{NodeId, PageId};

use crate::comments;
use crate::editor::Editor;

pub(crate) struct Frame {
    pub id: NodeId,
    pub name: String,
    /// Where it is on the page. Zero-sized when it draws nothing.
    pub rect: [f32; 4],
    /// Open threads on it or anything in it.
    pub comments: usize,
}

/// A page's top-level frames in layer order.
#[derive(Default)]
pub(crate) struct FrameIndex {
    pub frames: Vec<Frame>,
    /// What Zoom to fit shows.
    whole: ([f32; 4], bool),
    at: HashMap<NodeId, usize>,
}

/// The layout and comments an index was read from.
#[derive(Clone, PartialEq)]
pub(super) struct Key {
    page: PageId,
    canvas_gen: u64,
    live_gen: u64,
    trees: [usize; 2],
    comments: u64,
}

impl FrameIndex {
    pub fn position(&self, id: &str) -> Option<usize> {
        self.at.get(id).copied()
    }

    pub fn get(&self, id: &str) -> Option<(usize, &Frame)> {
        let i = self.position(id)?;
        Some((i, &self.frames[i]))
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// The frame after `from`, or before it, wrapping. From the whole page that is the first
    /// frame, or the last.
    pub fn beside(&self, from: Option<usize>, previous: bool) -> Option<&Frame> {
        let count = self.len();
        if count == 0 { return None; }
        let i = match (from, previous) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(i), false) => (i + 1) % count,
            (Some(i), true) => (i + count - 1) % count,
        };
        self.frames.get(i)
    }

    /// The topmost frame at a page point.
    fn under(&self, [px, py]: [f32; 2]) -> Option<usize> {
        self.frames.iter().rposition(|f| {
            let [x, y, w, h] = f.rect;
            px >= x && py >= y && px <= x + w && py <= y + h
        })
    }
}

/// A box's place and size as written, when all of it is in pixels.
fn authored_rect(styles: &sheet_model::Props) -> Option<[f32; 4]> {
    let pixels = |name: &str| styles.get(name)?.trim().trim_end_matches("px").parse::<f32>().ok().filter(|v| v.is_finite());
    Some([pixels("left").unwrap_or(0.), pixels("top").unwrap_or(0.), pixels("width")?, pixels("height")?])
}

impl Editor {
    /// The top-level frames of this page.
    pub(crate) fn frame_index(&self) -> Arc<FrameIndex> {
        let key = Key {
            page: self.page.clone(),
            canvas_gen: self.canvas_gen,
            live_gen: self.live_gen,
            trees: [Arc::as_ptr(&self.styled) as usize, Arc::as_ptr(&self.layout) as usize],
            comments: self.nav.comments_gen,
        };
        if let Some((read, index)) = &*self.nav.index.borrow() && *read == key {
            return index.clone();
        }
        let index = Arc::new(self.read_frames());
        *self.nav.index.borrow_mut() = Some((key, index.clone()));
        index
    }

    fn read_frames(&self) -> FrameIndex {
        let frames: Vec<_> = self.page_frames().map(|id| Frame {
            id: id.to_owned(),
            name: self.doc.layer_name(id).replace(['\r', '\n'], " "),
            rect: self.displayed_rect(id).filter(|r| r.iter().all(|v| v.is_finite())).unwrap_or_default(),
            comments: 0,
        }).collect();
        let at = frames.iter().enumerate().map(|(i, f)| (f.id.clone(), i)).collect();
        let mut index = FrameIndex { frames, at, whole: self.whole_page() };
        for anchor in self.open_threads(&self.page) {
            let on = match anchor {
                Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. } if self.doc.nodes.contains_key(node_id) => {
                    self.top_level(node_id).and_then(|id| index.position(&id))
                }
                _ => comments::position(self, anchor).and_then(|at| index.under(at)),
            };
            if let Some(i) = on { index.frames[i].comments += 1; }
        }
        index
    }

    /// Where the frames of any page are, for a map of it. A page that was never laid out is read
    /// from the positions its frames were given.
    pub(super) fn page_map(&self, page: &PageId) -> Arc<FrameIndex> {
        if *page == self.page { return self.frame_index(); }
        let layout = self.page_layout(page);
        let roots = match page {
            Some(id) => std::borrow::Cow::Borrowed(self.index.children(id)),
            None => self.doc.visible_root_ids(page),
        };
        let frames = roots.iter().filter_map(|id| {
            let element = self.doc.element(id)?;
            if self.doc.hidden_by(id).is_some() { return None; }
            let rect = match layout {
                Some(layout) => layout.by_node.get(id).map(|&i| layout.boxes[i].rect),
                None => authored_rect(&element.styles),
            };
            Some(Frame { id: id.clone(), name: String::new(), rect: rect.unwrap_or_default(), comments: 0 })
        }).collect();
        Arc::new(FrameIndex { frames, ..Default::default() })
    }

    /// Threads on `page` that nobody has resolved, counted once however many replies they have.
    pub(super) fn open_threads<'a>(&'a self, page: &'a PageId) -> impl Iterator<Item = &'a Anchor> {
        self.comments.iter().filter(|c| c.resolved_at.is_none())
            .map(|c| &c.anchor).filter(move |anchor| comments::page_at(self, anchor) == *page)
    }

    /// The frame being worked in: the one around the selection, or the one Live last went to.
    pub(crate) fn current_frame(&self) -> Option<NodeId> {
        if self.live_canvas {
            if let Some(at) = &self.nav.live { return at.clone(); }
            if let Some(id) = self.live_frame_entered() { return Some(id.clone()); }
        }
        self.top_level(self.selected.as_deref()?)
    }

    pub(crate) fn frame_beside(&self, previous: bool) -> Option<NodeId> {
        let index = self.frame_index();
        let from = self.current_frame().and_then(|id| index.position(&id));
        index.beside(from, previous).map(|f| f.id.clone())
    }

    /// The camera is exactly where Zoom to fit puts it, with no frame picked out.
    pub(crate) fn shows_overview(&self) -> bool {
        self.current_frame().is_none() && self.camera_around(self.frame_index().whole) == Some((self.pan, self.zoom))
    }
}
