//! A design-owned raster asset. Byte input only: the agent cannot ask the
//! server to read a path or fetch a URL on its behalf.
use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, Limits};
use serde_json::{Value, json};

use crate::tools::{Out, ToolError, str_arg};

const MAX_BYTES: usize = 5 * 1024 * 1024;
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 16_000_000;

fn invalid(_: image::ImageError) -> ToolError {
    ToolError("Use a complete PNG, JPEG or WebP image within the upload limits.".into())
}

fn validate(bytes: &[u8]) -> Result<(&'static str, u32, u32), ToolError> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    let reader = Cursor::new(bytes);
    let format = image::guess_format(bytes).map_err(invalid)?;
    let animated = match format {
        ImageFormat::Png => image::codecs::png::PngDecoder::with_limits(reader, limits)
            .and_then(|png| png.is_apng())
            .map_err(invalid)?,
        ImageFormat::Jpeg => false,
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(reader)
            .map_err(invalid)?
            .has_animation(),
        _ => return Err(ToolError("Upload a PNG, JPEG or WebP image.".into())),
    };
    if animated {
        return Err(ToolError(
            "Upload a still image instead of an animation.".into(),
        ));
    }
    let (width, height) = sheet_render::images::validate_raster(bytes, MAX_SIDE, MAX_PIXELS)
        .map_err(|_| ToolError("Use a complete image with at most 8192 pixels per side and 16 million pixels in total.".into()))?;
    Ok((format.to_mime_type(), width, height))
}

pub(super) fn upload(db: &sheet_db::Db, args: &Value) -> Out {
    let design = str_arg(args, "designId")?;
    let raw = str_arg(args, "name")?;
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 255 || raw.chars().any(char::is_control) {
        return Err(ToolError(
            "Use a display name of 1 to 255 characters without control characters.".into(),
        ));
    }
    let key = args.get("idempotencyKey").map(|_| str_arg(args, "idempotencyKey")).transpose()?;
    if key.is_some_and(|k| k.trim().is_empty() || k.chars().count() > 256 || k.chars().any(char::is_control)) {
        return Err(ToolError("Use a nonblank idempotencyKey of at most 256 characters without controls.".into()));
    }
    let data = str_arg(args, "data")?;
    if data.len() > MAX_BYTES.div_ceil(3) * 4 {
        return Err(ToolError("Upload an image of at most 5 MiB.".into()));
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| ToolError("Pass raw standard base64 without a data URL prefix.".into()))?;
    if bytes.len() > MAX_BYTES {
        return Err(ToolError("Upload an image of at most 5 MiB.".into()));
    }
    let (media_type, width, height) = validate(&bytes)?;
    let (id, duplicate) = match key {
        Some(key) => db.create_live_asset_once(design, key, name, media_type, &bytes)?,
        None => (db.create_live_asset(design, name, media_type, &bytes)?, false),
    };
    let mut receipt = json!({"id":id,"name":name,"mediaType":media_type,"size":bytes.len(),
        "width":width,"height":height,"url":format!("/api/asset/{id}")});
    if duplicate { receipt["duplicate"] = json!(true); }
    Ok(receipt)
}
