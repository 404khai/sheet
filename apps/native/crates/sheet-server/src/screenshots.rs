//! Coalesce identical agent screenshot requests for the same committed document.
//! Exports still render directly. Retain compressed PNG bytes only.

use std::sync::{Arc, Mutex, OnceLock, Weak};

use serde_json::{Value, json};
use sheet_db::Db;
use sheet_model::Document;
use sheet_render::capture::{Preview, PreviewOptions, preview};
use sheet_render::{CaptureOptions, Captured, ImageFormat, Images};

use crate::tools::{ToolError, design_images, opt_str};

#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq)]
pub(super) struct View {
    width: f32,
    ratio: f32,
    root: Option<String>,
}

impl View {
    pub fn from_args(args: &Value) -> Self {
        Self {
            width: args
                .get("width")
                .and_then(Value::as_f64)
                .unwrap_or(1440.0)
                .clamp(200.0, 3840.0) as f32,
            ratio: args
                .get("pixelRatio")
                .and_then(Value::as_f64)
                .unwrap_or(1.0)
                .clamp(1.0, 3.0) as f32,
            root: opt_str(args, "rootId").map(str::to_owned),
        }
    }

    fn options<'a>(&'a self, format: ImageFormat, images: &'a Images) -> CaptureOptions<'a> {
        CaptureOptions {
            root: self.root.as_deref(),
            width: self.width,
            pixel_ratio: self.ratio,
            format,
            images,
        }
    }

    pub fn render(&self, db: &Db, doc: Arc<Document>, format: ImageFormat) -> Result<Captured, ToolError> {
        let images = design_images(db, &doc);
        Ok(sheet_render::capture(doc, &self.options(format, &images))?)
    }
}

#[derive(Clone, PartialEq)]
struct Request {
    view: View,
    preview: PreviewOptions,
    revision: i64,
    draft: Option<String>,
}

impl Request {
    fn from_args(args: &Value, revision: i64) -> Result<Self, ToolError> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Region { x: f32, y: f32, width: f32, height: f32 }

        let scale = match args.get("previewScale") {
            None => 1.,
            Some(v) => v.as_f64().ok_or("Pass previewScale as a number from 0.01 to 1.")? as f32,
        };
        let limit = args.get("maxPixels").map(|v| {
            v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("Pass maxPixels as a positive integer.")
        }).transpose()?;
        let region = args.get("region").map(|v| {
            v.as_object().and_then(|_| serde::Deserialize::deserialize(v).ok())
                .map(|r: Region| [r.x, r.y, r.width, r.height])
                .ok_or("Pass region as {x, y, width, height} in CSS pixels from the root's top left.")
        }).transpose()?;
        Ok(Self {
            view: View::from_args(args),
            preview: PreviewOptions::new(scale, limit, region)?,
            revision,
            draft: opt_str(args, "draftId").map(str::to_owned),
        })
    }
}

pub(super) fn metadata(shot: &Preview) -> Value {
    let [x, y, width, height] = shot.region;
    let skipped = shot.skipped_images.iter().map(|image| {
        json!({ "nodeId": image.node_id, "reason": image.reason })
    }).collect::<Vec<_>>();
    json!({
        "mimeType": "image/png", "width": shot.image.width, "height": shot.image.height,
        "region": { "x": x, "y": y, "width": width, "height": height },
        "scale": shot.scale, "complete": skipped.is_empty(), "skippedImages": skipped,
    })
}

type Slot = Arc<OnceLock<Result<Arc<Preview>, String>>>;

struct Shot {
    doc: Weak<Document>,
    request: Request,
    stamp: i64,
    slot: Slot,
}

#[derive(Default)]
struct Directory {
    // Pending draws are bounded by the number of request workers, independently
    // of the byte and count limits on retained, compressed images.
    pending: Vec<Shot>,
    recent: Vec<Shot>,
}

#[derive(Default)]
pub(super) struct Screenshots(Mutex<Directory>);

impl Screenshots {
    pub fn png(
        &self,
        db: &Db,
        doc: &Arc<Document>,
        revision: i64,
        args: &Value,
    ) -> Result<Arc<Preview>, ToolError> {
        self.get_or_draw(db, doc, Request::from_args(args, revision)?, |request| {
            let images = Images::web(design_images(db, doc).asset_source());
            let opts = request.view.options(ImageFormat::Png, &images);
            Ok(preview(doc.clone(), &opts, request.preview)?)
        })
    }

    fn get_or_draw(
        &self,
        db: &Db,
        doc: &Arc<Document>,
        request: Request,
        draw: impl FnOnce(&Request) -> Result<Preview, ToolError>,
    ) -> Result<Arc<Preview>, ToolError> {
        const MAX_ITEMS: usize = 4;
        const MAX_BYTES_PER_ITEM: usize = 1024 * 1024;
        let Ok(stamp) = db.asset_stamp() else {
            return draw(&request).map(Arc::new);
        };
        let key = Arc::downgrade(doc);
        let slot = {
            let mut shots = self.0.lock().unwrap_or_else(|e| e.into_inner());
            shots.recent.retain(|s| s.doc.strong_count() > 0 && s.stamp == stamp);
            // An initializer that unwound without waiters left only the directory's Arc.
            shots.pending.retain(|s| Arc::strong_count(&s.slot) > 1);
            let hit = shots.recent.iter().chain(&shots.pending)
                .find(|s| s.stamp == stamp && s.doc.ptr_eq(&key) && s.request == request);
            if let Some(hit) = hit {
                hit.slot.clone()
            } else {
                let slot = Slot::default();
                shots.pending.push(Shot {
                    doc: key,
                    stamp,
                    request: request.clone(),
                    slot: slot.clone(),
                });
                slot
            }
        };
        // The lock protects only the directory. Waiters for this exact shot
        // share its result while other requests can resolve their own assets.
        let mut publish = None;
        let shot = slot.get_or_init(|| {
            let (((result, external), failed), awaiting) =
                Images::awaiting(|| Images::failing(|| Images::external(|| draw(&request))));
            let reusable = !external
                && !failed
                && !awaiting
                && result
                    .as_ref()
                    .is_ok_and(|s| s.skipped_images.is_empty() && s.image.bytes.capacity() <= MAX_BYTES_PER_ITEM)
                && db.asset_stamp().ok() == Some(stamp);
            publish = Some(reusable);
            result.map(Arc::new).map_err(|e| e.0)
        });
        // Only the initializer moves the published slot. Hits never lock twice.
        if let Some(keep) = publish {
            let mut shots = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(index) = shots.pending.iter().position(|s| Arc::ptr_eq(&slot, &s.slot)) {
                let finished = shots.pending.swap_remove(index);
                if keep {
                    if shots.recent.len() == MAX_ITEMS {
                        shots.recent.remove(0);
                    }
                    shots.recent.push(finished);
                }
            }
        }
        shot.clone().map_err(ToolError)
    }
}
