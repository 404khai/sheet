//! Pages: Page 1 is every root that is not a page node; each `data-sheet-page` root is its own.

use crate::ops::NodePatch;
use crate::{Document, NAME_ATTRIBUTE, Node, NodeId, Operation, PAGE_ATTRIBUTE, STAGE_MAIN_KEY};

pub const IMPLICIT_PAGE_NAME: &str = "Page 1";
pub const DEFAULT_PAGE_WIDTH: f64 = 1_440.0;
pub const DEFAULT_PAGE_HEIGHT: f64 = 900.0;

/// `None` is Page 1, which has no node of its own.
pub type PageId = Option<NodeId>;

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub id: PageId,
    pub name: String,
}

impl Document {
    pub fn is_page_node(&self, id: &str) -> bool {
        self.nodes.get(id).is_some_and(page_node)
    }

    pub fn pages(&self) -> Vec<Page> {
        let mut out = vec![Page {
            id: None,
            name: self.metadata.page_one_name.clone().unwrap_or_else(|| IMPLICIT_PAGE_NAME.into()),
        }];
        for id in self.sorted_roots(page_node) {
            if let Some(Node::Element(e)) = self.nodes.get(&id)
                && let Some(name) = e.attributes.get(PAGE_ATTRIBUTE)
                && e.parent_id.is_none()
            {
                out.push(Page { id: Some(id), name: if name.is_empty() { "Untitled page".into() } else { name.clone() } });
            }
        }
        out
    }

    /// Top-level nodes drawn on `page`.
    pub fn visible_roots(&self, page: &PageId) -> Vec<NodeId> {
        self.visible_root_ids(page).into_owned()
    }

    /// Borrow the authored list when it already contains just this page's
    /// roots in order. Imported ties retain their authored order. Missing,
    /// unsorted or mixed-page roots keep the normal filter and stable sort.
    pub fn visible_root_ids<'a>(&'a self, page: &'a PageId) -> std::borrow::Cow<'a, [NodeId]> {
        use std::borrow::Cow;
        match page {
            Some(id) if self.is_page_node(id) => Cow::Borrowed(std::slice::from_ref(id)),
            Some(_) => Cow::Borrowed(&[]),
            None => {
                let mut previous: Option<f64> = None;
                let ready = self.roots.iter().all(|id| {
                    let Some(node) = self.nodes.get(id) else { return false };
                    let order = node.order();
                    !page_node(node) && previous.replace(order).is_none_or(|last| !last.total_cmp(&order).is_gt())
                });
                if ready { Cow::Borrowed(&self.roots) } else { Cow::Owned(self.sorted_roots(|node| !page_node(node))) }
            }
        }
    }

    pub fn is_bounded_page(&self, page: &PageId) -> bool {
        match page {
            None => false,
            Some(id) => self.element(id).is_some_and(|e| e.styles.get("overflow").map(String::as_str) == Some("hidden")),
        }
    }

    pub fn stage_color(&self, page: &PageId) -> Option<&str> {
        let key = page.as_deref().unwrap_or(STAGE_MAIN_KEY);
        self.metadata.stage_colors.as_ref()?.get(key).map(String::as_str)
    }

    /// The box Page 1's roots lay out in, as the editor sizes it.
    pub fn page_box(&self) -> (f64, f64) {
        match self.metadata.page {
            Some(p) => (p.width, p.height),
            None => (DEFAULT_PAGE_WIDTH, DEFAULT_PAGE_HEIGHT),
        }
    }
}

fn page_node(node: &Node) -> bool {
    matches!(node, Node::Element(e) if e.parent_id.is_none() && e.attributes.contains_key(PAGE_ATTRIBUTE))
}

/// Where a layer dropped on another row goes: before it, inside it (last child), or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    Before,
    Inside,
    After,
}

impl Document {
    /// The parent and order a layer dragged onto `target` takes, as the TS `planLayerMove`
    /// decides it. `None` for the target drops it at the end of `page`'s top level. Refuses
    /// (returns `None`) a drop onto itself, into its own subtree, or of a page node.
    pub fn plan_layer_move(&self, id: &str, target: Option<(&str, DropZone)>, page: &PageId) -> Option<(Option<NodeId>, f64)> {
        self.nodes.get(id)?;
        if self.is_page_node(id) {
            return None;
        }
        let Some((target, zone)) = target else {
            let parent = page.clone();
            let order = self.ordered_children(parent.as_deref()).into_iter().filter(|n| n.id() != id).map(Node::order).fold(0.0, f64::max) + 1024.0;
            return Some((parent, order));
        };
        // The target, or any of its ancestors, being `id` makes a cycle.
        let mut cur = Some(target);
        while let Some(c) = cur {
            if c == id {
                return None;
            }
            cur = self.nodes.get(c).and_then(Node::parent_id);
        }
        let t = self.nodes.get(target)?;
        if zone == DropZone::Inside || self.is_page_node(target) {
            if !matches!(t, Node::Element(_)) {
                return None;
            }
            let order = self.ordered_children(Some(target)).into_iter().filter(|n| n.id() != id).map(Node::order).fold(0.0, f64::max) + 1024.0;
            return Some((Some(target.to_owned()), order));
        }
        let parent = t.parent_id().map(str::to_owned);
        let sibs: Vec<f64> = self.ordered_children(parent.as_deref()).into_iter().filter(|n| n.id() != id).map(Node::order).collect();
        let at = t.order();
        let order = match zone {
            DropZone::Before => match sibs.iter().rev().find(|o| **o < at) {
                Some(prev) => (prev + at) / 2.0,
                None => at - 1024.0,
            },
            _ => match sibs.iter().find(|o| **o > at) {
                Some(next) => (at + next) / 2.0,
                None => at + 1024.0,
            },
        };
        Some((parent, order))
    }

    /// The operations that delete `page` and everything on it. Page 1 has no node, so deleting
    /// it clears its layers and promotes the next page into its place. Refuses (returns `None`)
    /// the last remaining page or a page that no longer exists.
    pub fn plan_page_delete(&self, page: &PageId) -> Option<Vec<Operation>> {
        let pages = self.pages();
        if pages.len() < 2 {
            return None;
        }
        let Some(id) = page else {
            let next = pages.get(1)?.id.clone()?;
            let mut ops: Vec<Operation> = self.visible_roots(&None).into_iter().map(|id| Operation::NodeDelete { id }).collect();
            let promoted = Some(next.clone());
            let name = pages.get(1).map(|p| p.name.clone());
            let color = self.stage_color(&promoted).map(str::to_owned);
            if color.is_some() {
                ops.push(Operation::PageSetStage { page_id: promoted.clone(), color: None });
            }
            if self.is_bounded_page(&promoted) {
                ops.push(Operation::NodePatch {
                    id: next,
                    patch: NodePatch::Element {
                        tag: None,
                        attributes: [(PAGE_ATTRIBUTE.into(), None), (NAME_ATTRIBUTE.into(), name.clone())].into(),
                        styles: Default::default(),
                    },
                });
            } else {
                for child in self.ordered_children(Some(&next)) {
                    ops.push(Operation::NodeMove { id: child.id().to_owned(), parent_id: None, order: child.order() });
                }
                ops.push(Operation::NodeDelete { id: next });
            }
            ops.push(Operation::PageSetName { name });
            if color.as_deref() != self.stage_color(&None) {
                ops.push(Operation::PageSetStage { page_id: None, color });
            }
            return Some(ops);
        };
        self.is_page_node(id).then(|| vec![Operation::NodeDelete { id: id.clone() }])
    }
}
