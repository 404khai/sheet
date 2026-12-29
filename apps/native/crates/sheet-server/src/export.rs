//! One file a design exports to, on the desktop or from the browser's copy.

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
    Tsx,
    #[serde(rename = "effect-ui")]
    EffectUi,
    Three,
    Expo,
    /// Portable source for Preview and Copy TSX in the Expo panel.
    #[serde(rename = "expo-tsx")]
    ExpoTsx,
    Json,
}

impl Format {
    pub const ALL: [Format; 11] = [
        Format::Png, Format::Jpg, Format::Webp, Format::Svg, Format::Pdf,
        Format::Html, Format::Tsx, Format::Expo, Format::EffectUi, Format::Three, Format::Json,
    ];

    /// Keep the panel keys distinct even when two formats share an extension.
    pub fn key(self) -> &'static str {
        match self { Format::Three => "three", Format::Expo => "expo", _ => self.ext() }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpg => "jpg",
            Format::Webp => "webp",
            Format::Svg => "svg",
            Format::Pdf => "pdf",
            Format::Html => "html",
            Format::EffectUi | Format::Three => "ts",
            Format::Expo => "zip",
            Format::Tsx | Format::ExpoTsx => "tsx",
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
            Format::Tsx => "React",
            Format::EffectUi => "Effect UI",
            Format::Three => "Three.js",
            Format::Expo => "Expo",
            Format::ExpoTsx => "React Native",
            Format::Json => "JSON",
        }
    }

    /// A picture of the design (with a scale), rather than code.
    pub fn is_image(self) -> bool {
        matches!(self, Format::Png | Format::Jpg | Format::Webp | Format::Svg | Format::Pdf)
    }

    pub fn is_mobile(self) -> bool {
        matches!(self, Format::Expo | Format::ExpoTsx)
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
    /// Present for editors that understand SVG selection, outlines and render notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<SvgSettings>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvgSettings {
    pub additional_roots: Vec<String>,
    pub outline_text: bool,
}

/// A browser needs the notes from the desktop's draw, not from a second local draw.
#[derive(Serialize, Deserialize)]
pub struct SvgFile {
    pub svg: String,
    pub notes: Vec<String>,
}

pub enum Rendered {
    Bytes(Vec<u8>),
    Svg(SvgFile),
}

impl Request {
    pub fn run(&self, db: &Db, doc: &Arc<Document>, images: &Images) -> Result<Rendered, String> {
        let bytes = match self.format {
            Format::Html | Format::Tsx | Format::EffectUi => {
                let target = match self.format {
                    Format::Tsx => web_export::Target::React(sheet_model::code::Lang::Tsx),
                    Format::EffectUi => web_export::Target::EffectUi,
                    _ => web_export::Target::Html,
                };
                let options = web_export::Options { embed_fonts: self.format == Format::Html && self.embed_fonts, full_css: false };
                let cache = cfg!(target_arch = "wasm32").then_some(images);
                web_export::export_with_images(db, doc, self.root.as_deref(), sheet_model::code::Styling::Inline, target, options, cache)?.code.into_bytes()
            }
            Format::Three => doc.to_three(self.root.as_deref())?.into_bytes(),
            Format::Expo | Format::ExpoTsx => return self.mobile(doc, images, None),
            Format::Json => serde_json::to_vec_pretty(&**doc).map_err(|e| e.to_string())?,
            _ => return self.image(doc, images),
        };
        Ok(Rendered::Bytes(bytes))
    }

    /// A desktop job can reuse the committed layout captured at the press.
    pub fn mobile(
        &self, doc: &Arc<Document>, images: &Images, measured: Option<(&sheet_css::StyledTree, &sheet_layout::Layout)>,
    ) -> Result<Rendered, String> {
        if !self.format.is_mobile() { return Err("Choose Expo to export a mobile screen.".into()); }
        let prepared = crate::mobile::prepare(doc, self.root.as_deref(), images, measured)?;
        let bytes = if self.format == Format::Expo { prepared.project()?.bytes } else { prepared.source()?.code.into_bytes() };
        Ok(Rendered::Bytes(bytes))
    }

    /// Image requests can run on a worker without taking the editor's database along.
    pub fn image(&self, doc: &Arc<Document>, images: &Images) -> Result<Rendered, String> {
        let root = self.root.as_deref();
        let format = match self.format {
            Format::Png | Format::Svg => ImageFormat::Png,
            Format::Jpg | Format::Pdf => ImageFormat::Jpeg,
            Format::Webp => ImageFormat::Webp,
            _ => return Err("Choose an image format.".into()),
        };
        let capture = CaptureOptions { root, width: WIDTH, pixel_ratio: self.scale, format, images };
        let bytes = match self.format {
            Format::Svg => {
                let roots: Vec<_> = root.into_iter().chain(self.svg.iter().flat_map(|s| s.additional_roots.iter().map(String::as_str))).collect();
                let options = sheet_render::vector::SvgOptions {
                    roots: &roots,
                    include_stage_background: self.svg.is_none() || root.is_none_or(|id| doc.is_page_node(id)),
                    outline_text: self.svg.as_ref().is_some_and(|s| s.outline_text),
                };
                let out = sheet_render::vector::svg_with(doc.clone(), &capture, &options).map_err(|e| e.to_string())?;
                return Ok(Rendered::Svg(SvgFile { svg: out.svg, notes: out.notes }));
            }
            Format::Pdf => sheet_render::vector::pdf(doc.clone(), &capture),
            _ => sheet_render::capture(doc.clone(), &capture).map(|c| c.bytes),
        };
        bytes.map(Rendered::Bytes).map_err(|e| e.to_string())
    }
}
