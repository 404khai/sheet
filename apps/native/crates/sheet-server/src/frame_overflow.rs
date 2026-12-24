//! Compare layout boxes, including siblings displaced by an edit.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use serde_json::json;
use sheet_model::Document;

use crate::tools::{Ctx, Out, ToolError, design_images};
use sheet_render::Images;

// Nested layout accumulates f32 offsets. Use the same threshold on both
// snapshots so a tiny residual at a flush edge is not a new crossing.
const EDGE_TOLERANCE_PX: f32 = 0.001;

type Edges = HashMap<String, [f32; 4]>;

struct Baseline {
    document: Weak<Document>,
    frame: String,
    edges: Arc<Edges>,
}

// Agents often try several edits against the same saved frame. Keep just the
// last baseline. Neither the document nor image pixels are retained.
#[derive(Default)]
pub(super) struct OverflowCache(Mutex<Option<Baseline>>);

impl OverflowCache {
    fn get(&self, doc: &Arc<Document>, frame: &str) -> Option<Arc<Edges>> {
        let cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let entry = cache.as_ref()?;
        (entry.frame == frame && entry.document.ptr_eq(&Arc::downgrade(doc)))
            .then(|| entry.edges.clone())
    }
}

fn walk_descendants(doc: &Document, frame: &str, mut visit: impl FnMut(&str)) {
    let index = doc.index();
    let mut stack: Vec<&str> = index
        .children(frame)
        .iter()
        .rev()
        .map(String::as_str)
        .collect();
    while let Some(id) = stack.pop() {
        visit(id);
        stack.extend(index.children(id).iter().rev().map(String::as_str));
    }
}

fn distances([x, y, w, h]: [f32; 4], [left, top, width, height]: [f32; 4]) -> [f32; 4] {
    // Keep frame-relative differences precise until the final distance.
    // Rounding an intermediate page coordinate can move a flush edge past the tolerance.
    let dx = f64::from(x) - f64::from(left);
    let dy = f64::from(y) - f64::from(top);
    [
        -dx as f32,
        -dy as f32,
        (dx - (f64::from(width) - f64::from(w))) as f32,
        (dy - (f64::from(height) - f64::from(h))) as f32,
    ]
}

fn crossings(
    doc: &Document,
    frame: &str,
    images: &Images,
) -> Result<Vec<(String, [f32; 4])>, ToolError> {
    let (_, layout) = sheet_render::lay_out(doc, &sheet_render::page_of(doc, frame), images);
    // Rounding page coordinates here can turn a translation into a new crossing.
    let rect = |id: &str| layout.by_node.get(id).map(|&i| layout.boxes[i].rect);
    let bounds = rect(frame).ok_or_else(|| {
        ToolError("The frame needs a layout box before and after the edit.".into())
    })?;
    let mut result = Vec::new();
    walk_descendants(doc, frame, |id| {
        if doc.element(id).is_none() {
            return;
        }
        let Some(rect) = rect(id) else { return };
        let edges = distances(rect, bounds);
        if edges.iter().any(|&px| px > EDGE_TOLERANCE_PX) {
            result.push((id.to_owned(), edges));
        }
    });
    Ok(result)
}

// Parallel frames can briefly share a pending decode. Retry once with the
// same image store, then tell the caller if dimensions are still missing.
fn measure<T>(layout: impl Fn() -> T) -> (T, bool) {
    let run = || Images::awaiting(|| Images::failing(&layout));
    let ((result, failed), pending) = run();
    if !pending {
        return (result, failed);
    }
    let ((result, failed), pending) = run();
    (result, failed || pending)
}

impl Ctx<'_> {
    pub(super) fn frame_overflow(
        &self,
        before: &Arc<Document>,
        after: Document,
        frame: &str,
    ) -> Out {
        let after = Arc::new(after);
        for doc in [before, &after] {
            if doc.element(frame).is_none()
                || doc.is_page_node(frame)
                || doc.nodes[frame]
                    .parent_id()
                    .is_some_and(|id| !doc.is_page_node(id))
            {
                return Err(ToolError(
                    "checkOverflowIn needs a top-level frame present before and after the edit."
                        .into(),
                ));
            }
        }

        // Use the same local images for both layouts. A preview should never
        // fetch a URL, and a transient download must not look like an edit.
        let old_assets = design_images(self.db, before).asset_source();
        let new_assets = design_images(self.db, &after).asset_source();
        let images = Images::embedded(Arc::new(move |id| {
            old_assets(id).or_else(|| new_assets(id))
        }));
        let cache = &self.pages.overflow;
        let (existing, old_incomplete) = if let Some(edges) = cache.get(before, frame) {
            (edges, false)
        } else {
            let (old, incomplete) = measure(|| crossings(before, frame, &images));
            let edges = Arc::new(old?.into_iter().collect::<Edges>());
            // Image availability can change without a document revision.
            // Recompute both layouts with shared images whenever one was used.
            if !incomplete && images.is_empty() {
                *cache.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Baseline {
                    document: Arc::downgrade(before),
                    frame: frame.to_owned(),
                    edges: edges.clone(),
                });
            }
            (edges, incomplete)
        };
        let (new, new_incomplete) = measure(|| crossings(&after, frame, &images));
        let mut warnings = Vec::new();
        let mut total = 0;
        for (id, edges) in new? {
            let previous = existing.get(&id).copied().unwrap_or_default();
            for (i, pixels) in edges.into_iter().enumerate() {
                if pixels > EDGE_TOLERANCE_PX && previous[i] <= EDGE_TOLERANCE_PX {
                    total += 1;
                    if warnings.len() < 20 {
                        let edge = ["left", "top", "right", "bottom"][i];
                        warnings.push(json!({"nodeId":id,"edge":edge,"pixels":pixels}));
                    }
                }
            }
        }
        let mut report = json!({"frameId":frame,"total":total,"warnings":warnings});
        if old_incomplete || new_incomplete {
            report["incomplete"] = json!(true);
        }
        Ok(report)
    }
}

#[test]
fn pending_image_dimensions_are_retried_and_reported() {
    let images = Images::supplied(|_| {});
    let attempts = std::cell::Cell::new(0);
    let (_, incomplete) = measure(|| {
        attempts.set(attempts.get() + 1);
        images.get("pending.png")
    });
    assert!(incomplete);
    assert_eq!(attempts.get(), 2);
}
