//! Coalesce identical agent screenshot requests for the same committed document.
//! Exports still render directly. Retain compressed PNG bytes only.

use std::sync::{Arc, Mutex, OnceLock, Weak};

use serde_json::{Value, json};
use sheet_db::Db;
use sheet_model::Document;
use sheet_render::capture::{Preview, PreviewOptions, preview};
use sheet_render::{CaptureOptions, Captured, ImageFormat, Images};

use crate::tools::{CONTENT_KEY, ToolError, design_images, load, opt_str, str_arg};

#[cfg(test)]
mod tests;

const PREVIEW_PIXELS: u32 = 1_600_000;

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

    pub fn svg(&self, db: &Db, doc: Arc<Document>, meta: &mut Value) -> Result<Vec<u8>, ToolError> {
        let images = design_images(db, &doc);
        let opts = self.options(ImageFormat::Png, &images);
        let (mut file, skipped) = sheet_render::vector::svg_filtered(doc, &opts, Some(sheet_icons::svg::portable_subtree))?;
        // HTML character references can produce controls forbidden in XML 1.0.
        let invalid = |c: char| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}');
        if file.svg.contains(invalid) {
            file.svg = file.svg.replace(invalid, "\u{fffd}");
            file.notes.push("Characters unsupported in XML were replaced.".into());
        }
        meta["width"] = json!(file.width);
        meta["height"] = json!(file.height);
        meta["complete"] = json!(skipped.is_empty() && file.notes.is_empty());
        meta["skippedImages"] = skipped_images(&skipped);
        meta["warnings"] = json!(file.notes);
        Ok(file.svg.into_bytes())
    }

    pub fn pdf(&self, db: &Db, doc: Arc<Document>, meta: &mut Value) -> Result<Vec<u8>, ToolError> {
        let images = design_images(db, &doc);
        let preview = preview(doc, &self.options(ImageFormat::Jpeg, &images), PreviewOptions::for_pdf())?;
        add_diagnostics(meta, &preview);
        let shot = preview.image;
        meta["width"] = json!(shot.width);
        meta["height"] = json!(shot.height);
        Ok(sheet_render::vector::pdf_from_jpeg(&shot, self.ratio))
    }

    pub fn pdf_pages(&self, db: &Db, doc: Arc<Document>, roots: &Value, inline: bool, meta: &mut Value) -> Result<Vec<u8>, ToolError> {
        self.pdf_pages_with_limits(db, doc, roots, inline, 64_000_000, if inline { 8 } else { 64 } * 1024 * 1024, meta)
    }

    pub(crate) fn pdf_pages_with_limits(&self, db: &Db, doc: Arc<Document>, roots: &Value, inline: bool, max_pixels: u64, limit: usize, meta: &mut Value) -> Result<Vec<u8>, ToolError> {
        let roots = roots.as_array().filter(|ids| (1..=32).contains(&ids.len()))
            .ok_or("Pass 1 to 32 entries in rootIds. Use null for Page 1.")?;
        let mut views = Vec::with_capacity(roots.len());
        for (i, root) in roots.iter().enumerate() {
            let root = match root {
                Value::Null => None,
                Value::String(id) if !id.trim().is_empty() && doc.nodes.contains_key(id) => Some(id.clone()),
                _ => return Err(ToolError(format!("Invalid rootIds entry for PDF page {}. Pass an existing layer ID or null for Page 1.", i + 1))),
            };
            views.push(Self { root, ..self.clone() });
        }

        let images = design_images(db, &doc);
        let mut remaining = max_pixels;
        let too_large = if inline {
            "PDF exceeds 8 MiB inline. Pass an absolute path or export fewer pages."
        } else {
            "PDF exceeds 64 MiB. Use fewer pages or a lower pixelRatio."
        };
        let mut bytes = 0;
        let mut pages = Vec::with_capacity(views.len());
        let mut shots = Vec::with_capacity(views.len());
        let mut skipped = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut complete = true;
        for (i, view) in views.iter().enumerate() {
            let shot = preview(doc.clone(), &view.options(ImageFormat::Jpeg, &images), PreviewOptions::for_pdf_page(remaining))
                .map_err(|e| ToolError(format!("PDF page {}: {e}", i + 1)))?;
            let (w, h) = (shot.image.width, shot.image.height);
            remaining -= u64::from(w) * u64::from(h);
            bytes += shot.image.bytes.len();
            if bytes > limit { return Err(ToolError(too_large.into())); }
            let mut page = json!({"page": i + 1, "rootId": view.root, "width": w, "height": h});
            add_diagnostics(&mut page, &shot);
            complete &= page["complete"] == true;
            // Repeated roots keep their own diagnostics, but each issue appears once in the summary.
            for issue in shot.skipped_images {
                if seen.insert((issue.node_id.clone(), issue.reason)) { skipped.push(issue); }
            }
            if let Some(note) = page.get("limitation") { meta["limitation"] = note.clone(); }
            pages.push(page);
            shots.push(shot.image);
        }
        let pdf = sheet_render::vector::pdf_from_jpegs(&shots, self.ratio);
        if pdf.len() > limit { return Err(ToolError(too_large.into())); }
        meta["pageCount"] = json!(pages.len());
        meta["pages"] = Value::Array(pages);
        meta["complete"] = json!(complete);
        meta["skippedImages"] = skipped_images(&skipped);
        Ok(pdf)
    }

    pub fn export(&self, db: &Db, doc: Arc<Document>, format: ImageFormat, meta: &mut Value) -> Result<Captured, ToolError> {
        let images = design_images(db, &doc);
        let shot = preview(doc, &self.options(format, &images), PreviewOptions::for_export())?;
        add_diagnostics(meta, &shot);
        Ok(shot.image)
    }
}

#[derive(Clone, PartialEq)]
struct Request {
    view: View,
    preview: PreviewOptions,
    revision: i64,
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
        let mut limit = args.get("maxPixels").map(|v| {
            v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("Pass maxPixels as a positive integer.")
        }).transpose()?;
        // A caller that names no output size gets the same budget as an inline preview.
        if ["maxPixels", "previewScale", "pixelRatio"].iter().all(|k| args.get(k).is_none()) {
            limit = Some(PREVIEW_PIXELS);
        }
        let region = args.get("region").map(|v| {
            v.as_object().and_then(|_| serde::Deserialize::deserialize(v).ok())
                .map(|r: Region| [r.x, r.y, r.width, r.height])
                .ok_or("Pass region as {x, y, width, height} in CSS pixels from the root's top left.")
        }).transpose()?;
        Ok(Self {
            view: View::from_args(args),
            preview: PreviewOptions::new(scale, limit, region)?,
            revision,
        })
    }
}

pub(super) fn metadata(shot: &Preview) -> Value {
    let [x, y, width, height] = shot.region;
    let mut metadata = json!({
        "mimeType": shot.image.format.mime(), "width": shot.image.width, "height": shot.image.height,
        "region": { "x": x, "y": y, "width": width, "height": height },
        "scale": shot.scale,
    });
    add_diagnostics(&mut metadata, shot);
    metadata
}

fn skipped_images(images: &[sheet_render::capture::SkippedImage]) -> Value {
    Value::Array(images.iter().map(|image| {
        json!({ "nodeId": image.node_id, "reason": image.reason })
    }).collect())
}

fn add_diagnostics(metadata: &mut Value, shot: &Preview) {
    metadata["complete"] = json!(shot.skipped_images.is_empty() && !shot.image.approximate);
    metadata["skippedImages"] = skipped_images(&shot.skipped_images);
    if shot.image.approximate {
        metadata["limitation"] = json!("Drawn without a usable GPU, so blur, rotation, skew or shaders may be missing from this image. The design is intact; don't edit it to fix them.");
    }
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
    /// A preview failure after a commit must never tell an agent to repeat the write.
    /// Keep the normal receipt first, including for clients that only read text.
    pub fn attach_frame(&self, db: &Db, args: &Value, result: &mut Value) {
        match self.written_frame(db, args, result) {
            Ok((root, shot)) => {
                result["preview"] = metadata(&shot);
                result["preview"]["rootId"] = json!(root);
                if args["preview"] == "final" && result["preview"]["complete"] == true {
                    result["finished"] = json!(true);
                }
                result[CONTENT_KEY] = json!([
                    { "type": "text", "text": result.to_string() },
                    { "type": "image", "mimeType": "image/png", "data": crate::base64_encode(&shot.image.bytes) },
                ]);
            }
            Err(error) => {
                result["preview"] = json!({
                    "complete": false,
                    "error": format!("Edit saved. Preview unavailable ({}). Check the current frame with getWebScreenshot.", error.0),
                });
            }
        }
    }

    fn written_frame(&self, db: &Db, args: &Value, result: &Value) -> Result<(String, Arc<Preview>), ToolError> {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(db, design)?;
        if result["revision"] != revision {
            return Err(ToolError(format!("the design is now at revision {revision}")));
        }
        let first = result["rootIds"][0].as_str().ok_or("no frame in this edit")?;
        let mut root = first;
        while let Some(parent) = doc.nodes.get(root).and_then(|node| node.parent_id()) {
            if doc.is_page_node(parent) { break; }
            root = parent;
        }
        // A keyed edit originally sent without a preview can span several frames.
        if root == first && result["rootIds"].as_array().is_some_and(|ids| ids.len() > 1) {
            return Err(ToolError("the original edit spans multiple frames".into()));
        }
        let request = json!({ "rootId":root, "maxPixels":PREVIEW_PIXELS });
        Ok((root.to_owned(), self.png(db, &doc, revision, &request)?))
    }

    pub fn png(
        &self,
        db: &Db,
        doc: &Arc<Document>,
        revision: i64,
        args: &Value,
    ) -> Result<Arc<Preview>, ToolError> {
        self.get_or_draw(db, doc, Request::from_args(args, revision)?, |request| {
            let images = design_images(db, doc);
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
                    .is_ok_and(|s| s.skipped_images.is_empty() && !s.image.approximate && s.image.bytes.capacity() <= MAX_BYTES_PER_ITEM)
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
