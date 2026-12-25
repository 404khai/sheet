//! One file a design exports to. A browser cannot draw every format itself, so its page sends
//! the same request to the owner's desktop.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sheet_db::Db;
use sheet_model::Document;
use sheet_render::{CaptureOptions, ImageFormat, Images};

use crate::web_export;

const WIDTH: f32 = 1440.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Png,
    Jpg,
    Webp,
    Svg,
    Pdf,
    Html,
    #[serde(rename = "effect-ui")]
    EffectUi,
    Json,
}

impl Format {
    pub const ALL: [Format; 8] = [
        Format::Png, Format::Jpg, Format::Webp, Format::Svg, Format::Pdf,
        Format::Html, Format::EffectUi, Format::Json,
    ];

    pub fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpg => "jpg",
            Format::Webp => "webp",
            Format::Svg => "svg",
            Format::Pdf => "pdf",
            Format::Html => "html",
            Format::EffectUi => "ts",
            Format::Json => "json",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpg => "JPG",
            Format::Webp => "WEBP",
            Format::Svg => "SVG",
            Format::Pdf => "PDF",
            Format::Html => "HTML",
            Format::EffectUi => "Effect UI",
            Format::Json => "JSON",
        }
    }

    /// A picture of the design (with a scale), rather than code.
    pub fn is_image(self) -> bool {
        !matches!(self, Format::Html | Format::EffectUi | Format::Json)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub format: Format,
    /// The layer or page to export; `None` is page 1.
    pub root: Option<String>,
    pub scale: f32,
    #[serde(default)]
    pub embed_fonts: bool,
}

impl Request {
    pub fn run(&self, db: &Db, doc: &Arc<Document>, images: &Images) -> Result<Vec<u8>, String> {
        let root = self.root.as_deref();
        let capture = |format| CaptureOptions { root, width: WIDTH, pixel_ratio: self.scale, format, images };
        let drawn = |format| sheet_render::capture(doc.clone(), &capture(format)).map(|c| c.bytes).map_err(|e| e.to_string());
        match self.format {
            Format::Png => drawn(ImageFormat::Png),
            Format::Jpg => drawn(ImageFormat::Jpeg),
            Format::Webp => drawn(ImageFormat::Webp),
            Format::Svg => sheet_render::vector::svg(doc.clone(), &capture(ImageFormat::Png)).map(|v| v.svg.into_bytes()).map_err(|e| e.to_string()),
            Format::Pdf => sheet_render::vector::pdf(doc.clone(), &capture(ImageFormat::Jpeg)).map_err(|e| e.to_string()),
            Format::Html => {
                let options = web_export::Options { embed_fonts: self.embed_fonts, full_css: false };
                web_export::export(db, doc, root, sheet_model::code::Styling::Inline, web_export::Target::Html, options).map(|e| e.code.into_bytes())
            }
            Format::EffectUi => {
                let options = web_export::Options { embed_fonts: false, full_css: false };
                web_export::export(db, doc, root, sheet_model::code::Styling::Inline, web_export::Target::EffectUi, options).map(|e| e.code.into_bytes())
            }
            Format::Json => serde_json::to_vec_pretty(&**doc).map_err(|e| e.to_string()),
        }
    }
}
