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

    /// A geometry hit already knows which Page 1 roots can be styled
    /// independently. A small read need not sort, copy and walk every
    /// other frame again. Keep the whole scope if any root is uncertain.
    pub fn inspect(
        &self, doc: &Document, page: &PageId, ids: &HashSet<NodeId>,
    ) -> HashMap<NodeId, sheet_css::cascade::Inspection> {
        let env = sheet_css::Env { viewport: sheet_render::page_box(doc, page) };
        if page.is_none() && !self.independent.is_empty() {
            let roots: Option<HashSet<&str>> = ids.iter()
                .map(|id| doc.top_of(id).filter(|root| self.independent.contains(*root)))
                .collect();
            if let Some(roots) = roots {
                let roots: Vec<_> = roots.into_iter().map(str::to_owned).collect();
                return sheet_css::StyledTree::inspect_roots(
                    doc, &roots, env, ids, &self.sizes, Default::default(), None,
                );
            }
        }
        sheet_css::StyledTree::inspect(doc, page, env, ids, &self.sizes, Default::default())
    }
}

#[derive(Default)]
struct PageSlot {
    full: OnceLock<(Arc<Geometry>, bool)>,
    floating: OnceLock<bool>,
}

type Slot = Arc<PageSlot>;

/// A cold, sparse style request need not build every frame just to prove
/// the page box has no in-flow children. Prove that from inline declarations
/// only. Rules, templates, flattened display contents and ambiguous roots
/// all use the full cascade. Never reuse this proof across revisions.
fn floating_page(doc: &Document) -> bool {
    if !doc.stylesheets.is_empty() || !doc.components.is_empty() || !doc.instances.is_empty() {
        return false;
    }
    let mut roots: HashSet<_> = doc.nodes.iter().filter(|(_, n)| n.parent_id().is_none()).map(|(id, _)| id).collect();
    roots.len() == doc.roots.len() && doc.roots.iter().all(|id| {
        if !roots.remove(id) { return false; }
        let Some(e) = doc.element(id) else { return false };
        e.id == *id && e.namespace == sheet_model::Namespace::Html
            && e.styles.get("position").is_some_and(|p| matches!(p.trim(), "absolute" | "fixed"))
            && e.styles.get("display").is_none_or(|d| matches!(d.trim(), "block" | "flex" | "grid" | "none"))
            && e.styles.keys().all(|key| key.as_str() != "all" && !key.bytes().any(|b| b.is_ascii_uppercase()))
    })
}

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
    pub(super) overflow: crate::frame_overflow::OverflowCache,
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
        let Some((geometry, true)) = recent[i].slot.full.get() else {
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
}

impl<'d> Boxes<'d> {
    pub fn new(doc: &'d Arc<Document>, db: &'d Db, cache: &'d PageCache) -> Self {
        Self {
            doc,
            db,
            cache,
            images: None,
            pages: HashMap::new(),
        }
    }

    pub fn rect(&mut self, id: &str) -> Option<[f32; 4]> {
        self.page(&sheet_render::page_of(self.doc, id)).rect(id)
    }

    /// Only getComputedStyles uses this short-lived subset. Other tools
    /// can still populate or reuse a complete page on the same cache entry.
    pub fn style_boxes(&mut self, page: &PageId, ids: &HashSet<NodeId>) -> Arc<Geometry> {
        if page.is_none() && self.doc.roots.len() >= 128 && ids.len() * 8 < self.doc.roots.len()
            && let Some(part) = self.floating_boxes(ids)
        {
            return part;
        }
        self.page(page).clone()
    }

    fn floating_boxes(&self, ids: &HashSet<NodeId>) -> Option<Arc<Geometry>> {
        let slot = self.cache.slot(self.doc, &None, self.db.asset_stamp().ok()?);
        if slot.full.get().is_some() || !*slot.floating.get_or_init(|| floating_page(self.doc)) { return None; }
        let independent: HashSet<NodeId> = ids.iter().map(|id| self.doc.top_of(id).map(str::to_owned)).collect::<Option<_>>()?;
        let roots: Vec<_> = independent.iter().cloned().collect();
        let images = design_images(self.db, self.doc);
        let (styled, layout) = sheet_render::lay_out_roots(self.doc, &roots, sheet_render::page_box(self.doc, &None), &images);
        if !roots.iter().all(|id| styled.by_id.get(id).is_some_and(|&i| sheet_render::anchored_root(&styled.nodes[i].style))) {
            return None;
        }
        let rects = ids.iter().filter_map(|id| {
            let i = *layout.by_node.get(id)?;
            Some((id.clone(), layout.boxes[i].rect.map(f32::round)))
        }).collect();
        Some(Arc::new(Geometry {
            #[cfg(test)]
            patched: false,
            independent, rects, flows: HashMap::new(), sizes: sheet_render::container_sizes(&styled, &layout),
        }))
    }

    pub fn page(&mut self, page: &PageId) -> &Arc<Geometry> {
        let Self {
            doc,
            db,
            cache,
            images,
            pages,
        } = self;
        pages.entry(page.clone()).or_insert_with(|| {
            let stamp = db.asset_stamp().ok();
            let cell = stamp.map_or_else(Slot::default, |s| cache.slot(doc, page, s));
            let (geometry, reusable) = cell.full.get_or_init(|| {
                if images.as_ref().is_some_and(|(s, _)| *s != stamp) {
                    *images = None;
                }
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
                        let mut free = HashSet::new();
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
                                    free.insert(id.to_owned());
                                }
                            }
                        }
                        Geometry {
                            #[cfg(test)]
                            patched: false,
                            independent: free,
                            rects: HashMap::with_capacity(layout.by_node.len()),
                            flows: HashMap::new(),
                            sizes: sheet_render::container_sizes(&styled, &layout),
                        }
                    }
                };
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
                // Simple boards can share their box and style indices.
                // Release the other owner before moving out the keys.
                drop(styled);
                let ids = Arc::unwrap_or_clone(layout.by_node);
                geometry.rects.extend(
                    ids.into_iter()
                        .map(|(id, i)| (id, layout.boxes[i].rect.map(f32::round))),
                );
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
