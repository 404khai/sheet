//! A design-owned raster asset. Byte input only: the agent cannot ask the
//! server to read a path or fetch a URL on its behalf.
use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageDecoder, ImageFormat, Limits};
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
    let mut decoder: Box<dyn ImageDecoder + '_> = match format {
        ImageFormat::Png => {
            let png = image::codecs::png::PngDecoder::with_limits(reader, limits.clone())
                .map_err(invalid)?;
            if png.is_apng().map_err(invalid)? {
                return Err(ToolError("Upload a still PNG instead of APNG.".into()));
            }
            Box::new(png)
        }
        ImageFormat::Jpeg => {
            Box::new(image::codecs::jpeg::JpegDecoder::new(reader).map_err(invalid)?)
        }
        ImageFormat::WebP => {
            let webp = image::codecs::webp::WebPDecoder::new(reader).map_err(invalid)?;
            if webp.has_animation() {
                return Err(ToolError(
                    "Upload a still WebP instead of an animation.".into(),
                ));
            }
            Box::new(webp)
        }
        _ => return Err(ToolError("Upload a PNG, JPEG or WebP image.".into())),
    };
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return Err(ToolError(
            "Use at most 8192 pixels per side and 16 million pixels in total.".into(),
        ));
    }
    decoder.set_limits(limits).map_err(invalid)?;
    // A valid header alone doesn't establish that the pixels are readable.
    image::DynamicImage::from_decoder(decoder).map_err(invalid)?;
    let (width, height) = sheet_render::images::natural_size(bytes)
        .map_err(|_| ToolError("Sheet could not read this image.".into()))?;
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
    let id = db.create_live_asset(design, name, media_type, &bytes)?;
    Ok(
        json!({"id":id,"name":name,"mediaType":media_type,"size":bytes.len(),
        "width":width,"height":height,"url":format!("/api/asset/{id}")}),
    )
}
