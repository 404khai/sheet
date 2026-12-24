//! Compare layout boxes, including siblings displaced by an edit.
use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;
use sheet_model::Document;

use crate::tools::{Ctx, Out, ToolError, design_images};
use sheet_render::Images;

fn distances([x, y, w, h]: [f32; 4], [left, top, width, height]: [f32; 4]) -> [f32; 4] {
    [
        left - x,
        top - y,
        x + w - (left + width),
        y + h - (top + height),
    ]
}

fn crossings(
    doc: &Document,
    frame: &str,
    images: &Images,
) -> Result<Vec<(String, [f32; 4])>, ToolError> {
    let (_, layout) = sheet_render::lay_out(doc, &sheet_render::page_of(doc, frame), images);
    let rect = |id: &str| {
        layout
            .by_node
            .get(id)
            .map(|&i| layout.boxes[i].rect.map(f32::round))
    };
    let bounds = rect(frame).ok_or_else(|| {
        ToolError("The frame needs a layout box before and after the edit.".into())
    })?;
    let mut result = Vec::new();
    for id in doc.descendants(&doc.index(), frame) {
        if doc.element(&id).is_none() {
            continue;
        }
        let Some(rect) = rect(&id) else { continue };
        let edges = distances(rect, bounds);
        if edges.iter().any(|&px| px > 0.0) {
            result.push((id, edges));
        }
    }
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
        let (old, old_incomplete) = measure(|| crossings(before, frame, &images));
        let existing: HashMap<_, _> = old?.into_iter().collect();
        let (new, new_incomplete) = measure(|| crossings(&after, frame, &images));
        let mut warnings = Vec::new();
        let mut total = 0;
        for (id, edges) in new? {
            let previous = existing.get(&id).copied().unwrap_or_default();
            for (i, pixels) in edges.into_iter().enumerate() {
                if pixels > 0.0 && previous[i] <= 0.0 {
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
