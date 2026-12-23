//! Geometry for read-only MCP tools. Keep only sendable data, outside the
//! request workers. A styled tree, decoded images and a full layout are needed
//! only for the duration of a miss.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use sheet_db::Db;
use sheet_model::{Document, NodeId, PageId};
use sheet_render::Images;

use crate::tools::design_images;

#[derive(Clone)]
pub(super) struct Geometry {
    #[cfg(test)]
    pub patched: bool,
    independent: HashSet<NodeId>,
    rects: HashMap<NodeId, [f32; 4]>,
    pub flows: HashMap<NodeId, &'static str>,
    pub sizes: sheet_css::ContainerSizes,
}

impl Geometry {
    pub fn rect(&self, id: &str) -> Option<[f32; 4]> {
        self.rects.get(id).copied()
    }
}

type Slot = Arc<OnceLock<(Arc<Geometry>, bool)>>;

struct Previous {
    root: NodeId,
    geometry: Arc<Geometry>,
}

struct Entry {
    doc: Weak<Document>,
    page: PageId,
    stamp: i64,
    slot: Slot,
    previous: Option<Previous>,
}

/// Owned by one server, shared by its request workers, and released with it.
#[derive(Default)]
pub(super) struct PageCache {
    recent: Mutex<Vec<Entry>>,
}

impl PageCache {
    /// After a committed node patch, offer the previous page to the next reader.
    /// Never do layout on the writer. The old document is not kept alive, and an
    /// asset change, an intervening edit, or a concurrent cold read can discard the hint.
    pub(super) fn inherit_frame(
        &self,
        before: &Arc<Document>,
        after: &Arc<Document>,
        changed: &[NodeId],
    ) {
        if before.roots.len() < 2
            || before.roots != after.roots
            || !before.components.is_empty()
            || !before.instances.is_empty()
            || changed.is_empty()
        {
            return;
        }
        let key = Arc::downgrade(before);
        let next = Arc::downgrade(after);
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        let Some(i) = recent
            .iter()
            .position(|e| e.doc.ptr_eq(&key) && e.page.is_none())
        else {
            return;
        };
        let Some((geometry, true)) = recent[i].slot.get() else {
            return;
        };
        if geometry.independent.is_empty()
            || recent.iter().any(|e| e.doc.ptr_eq(&next))
            || !Arc::ptr_eq(&before.index(), &after.index())
        {
            return;
        }
        // Parent links and order are unchanged. Every touched node must belong
        // to one previously free-positioned frame that still draws on Page 1.
        let mut root = None;
        for id in changed {
            let mut at = id.as_str();
            // Even an imported document with a detached cycle must not
            // strand other readers on the cache lock.
            let mut remaining = after.nodes.len();
            while let Some(parent) = after.nodes.get(at).and_then(|n| n.parent_id()) {
                if remaining == 0 {
                    return;
                }
                remaining -= 1;
                at = parent;
            }
            if !geometry.independent.contains(at)
                || root.is_some_and(|r| r != at)
                || after.is_page_node(at)
            {
                return;
            }
            root = Some(at);
        }
        let Some(root) = root else { return };
        let previous = Previous {
            root: root.to_owned(),
            geometry: geometry.clone(),
        };
        let stamp = recent[i].stamp;
        let old = std::mem::replace(
            &mut recent[i],
            Entry {
                doc: next,
                page: None,
                stamp,
                slot: Slot::default(),
                previous: Some(previous),
            },
        );
        drop(recent);
        drop(old);
    }

    /// Give concurrent reads of the same revision a common initializer. Different
    /// pages never hold the directory lock while loading assets or running layout.
    fn slot(&self, doc: &Arc<Document>, page: &PageId, stamp: i64) -> Slot {
        const MAX_PAGES: usize = 4;
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        let key = Arc::downgrade(doc);
        recent.retain(|e| e.doc.strong_count() > 0 && (!e.doc.ptr_eq(&key) || e.stamp == stamp));
        if let Some(hit) = recent
            .iter()
            .find(|e| e.doc.ptr_eq(&key) && &e.page == page)
        {
            return hit.slot.clone();
        }
        if recent.len() == MAX_PAGES {
            recent.remove(0);
        }
        let slot = Slot::default();
        recent.push(Entry {
            doc: key,
            page: page.clone(),
            stamp,
            slot: slot.clone(),
            previous: None,
        });
        slot
    }
}

/// A single request can span multiple pages. Its images and geometry stay
/// consistent for that request, even when they cannot be reused by another.
pub(super) struct Boxes<'d> {
    doc: &'d Arc<Document>,
    db: &'d Db,
    cache: &'d PageCache,
    images: Option<(Option<i64>, Images)>,
    pages: HashMap<PageId, Arc<Geometry>>,
    width: Option<f32>,
}

impl<'d> Boxes<'d> {
    pub fn new(doc: &'d Arc<Document>, db: &'d Db, cache: &'d PageCache) -> Self {
        Self {
            doc,
            db,
            cache,
            images: None,
            pages: HashMap::new(),
            width: None,
        }
    }

    /// Lay every page out `width` wide instead of at its page box, the way a capture at
    /// that width does. `@media` rules resolve against this viewport, so a reader gets
    /// the numbers the paint used. A chosen width has no cache: the geometry is its own.
    pub fn at_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The viewport `page` is laid out and `@media` rules are resolved in.
    pub fn viewport(&self, page: &PageId) -> (f32, f32) {
        let (width, height) = sheet_render::page_box(self.doc, page);
        (self.width.unwrap_or(width), height)
    }

    pub fn rect(&mut self, id: &str) -> Option<[f32; 4]> {
        self.page(&sheet_render::page_of(self.doc, id)).rect(id)
    }

    pub fn page(&mut self, page: &PageId) -> &Arc<Geometry> {
        let Self {
            doc,
            db,
            cache,
            images,
            pages,
            width,
        } = self;
        pages.entry(page.clone()).or_insert_with(|| {
            let stamp = db.asset_stamp().ok();
            if images.as_ref().is_some_and(|(s, _)| *s != stamp) {
                *images = None;
            }
            if let Some(width) = *width {
                let (_, images) = images.get_or_insert_with(|| (stamp, design_images(db, doc)));
                let (styled, layout) = sheet_render::lay_out_in(doc, page, (width, sheet_render::page_box(doc, page).1), images);
                let mut geometry = fresh(&styled, &layout);
                realize(&mut geometry, &styled, &layout);
                return Arc::new(geometry);
            }
            let cell = stamp.map_or_else(Slot::default, |s| cache.slot(doc, page, s));
            let (geometry, reusable) = cell.get_or_init(|| {
                let (_, images) = images.get_or_insert_with(|| (stamp, design_images(db, doc)));
                let mut previous = cache
                    .recent
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter_mut()
                    .find(|e| Arc::ptr_eq(&e.slot, &cell))
                    .and_then(|e| e.previous.take());
                let (((styled, layout), external), failed) = Images::failing(|| {
                    Images::external(|| {
                        if let Some(prev) = &previous {
                            let roots = std::slice::from_ref(&prev.root);
                            let (styled, layout) = sheet_render::lay_out_roots(
                                doc,
                                roots,
                                sheet_render::page_box(doc, page),
                                images,
                            );
                            if layout.by_node.contains_key(&prev.root)
                                && styled
                                    .by_id
                                    .get(&prev.root)
                                    .is_some_and(|&i| sheet_render::anchored_root(&styled.nodes[i].style))
                            {
                                return (styled, layout);
                            }
                            // It left absolute positioning, disappeared, or now
                            // participates in flow. Sibling positions can change.
                            previous = None;
                        }
                        sheet_render::lay_out(doc, page, images)
                    })
                });
                let mut geometry = match previous {
                    Some(prev) => {
                        let mut g = Arc::unwrap_or_clone(prev.geometry);
                        #[cfg(test)]
                        { g.patched = true; }
                        // Removed boxes (e.g. display:none) must not survive the splice.
                        for id in doc.descendants(&doc.index(), &prev.root) {
                            g.rects.remove(&id);
                            g.sizes.remove(&id);
                            g.flows.remove(&id);
                        }
                        g.sizes.remove(&prev.root);
                        g.flows.remove(&prev.root);
                        g.sizes
                            .extend(sheet_render::container_sizes(&styled, &layout));
                        g
                    }
                    None => {
                        let mut geometry = fresh(&styled, &layout);
                        // An in-flow sibling can grow the containing block beyond
                        // the page box. Isolating a bottom-anchored root would move it.
                        if page.is_none()
                            && layout.size == sheet_render::page_box(doc, page)
                            && !styled.sibling_selectors
                            && !styled.container_queries
                            && let Some(root) =
                                layout.boxes.first().filter(|b| b.children.len() > 1)
                        {
                            for &i in &root.children {
                                let b = &layout.boxes[i];
                                let node = &styled.nodes[b.styled];
                                if !b.anonymous
                                    && sheet_render::anchored_root(&node.style)
                                    && let Some(id) = node.node_id()
                                {
                                    geometry.independent.insert(id.to_owned());
                                }
                            }
                        }
                        geometry
                    }
                };
                realize(&mut geometry, &styled, &layout);
                let reusable =
                    !external && !failed && stamp.is_some() && stamp == db.asset_stamp().ok();
                (Arc::new(geometry), reusable)
            });
            // File/URL contents can change without a database write. A failure
            // must also be retryable on the next request.
            if !reusable && stamp.is_some() {
                cache
                    .recent
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|e| !Arc::ptr_eq(&e.slot, &cell));
            }
            geometry.clone()
        })
    }
}

/// A geometry with nothing to reuse from an earlier revision.
fn fresh(styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout) -> Geometry {
    Geometry {
        #[cfg(test)]
        patched: false,
        independent: HashSet::new(),
        rects: HashMap::with_capacity(layout.by_node.len()),
        flows: HashMap::new(),
        sizes: sheet_render::container_sizes(styled, layout),
    }
}

/// The laid-out rects and the flex or grid direction of every element in `layout`.
fn realize(geometry: &mut Geometry, styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout) {
    for node in &styled.nodes {
        use sheet_css::style::FlexDirection;
        let Some(id) = node.node_id() else { continue };
        let flow = if node.style.display.is_grid() {
            " grid"
        } else if node.style.display.is_flex() {
            match node.style.flex_direction {
                FlexDirection::Row => " flex-row",
                FlexDirection::RowReverse => " flex-row-reverse",
                FlexDirection::Column => " flex-col",
                FlexDirection::ColumnReverse => " flex-col-reverse",
            }
        } else { continue };
        geometry.flows.insert(id.to_owned(), flow);
    }
    geometry.rects.extend(
        layout.by_node.iter().map(|(id, &i)| (id.clone(), layout.boxes[i].rect.map(f32::round))),
    );
}
