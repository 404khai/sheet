//! The subset of Sketch's JSON document format that Sheet imports.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Deserialize, Default)]
pub(crate) struct SketchDocument {
    #[serde(default)]
    pub pages: Vec<FileReference>,
}

#[derive(Deserialize, Default)]
pub(crate) struct FileReference {
    #[serde(rename = "_ref", default)]
    pub reference: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetaFile {
    #[serde(default)]
    pub pages_and_artboards: BTreeMap<String, MetaPage>,
}

#[derive(Deserialize, Default)]
pub(crate) struct MetaPage {
    #[serde(default)]
    pub name: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct RawPage {
    #[serde(rename = "do_objectID", default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub layers: Vec<RawLayer>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawLayer {
    #[serde(rename = "_class", default)]
    pub class: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub frame: RawRect,
    #[serde(default = "visible")]
    pub is_visible: bool,
    #[serde(default)]
    pub rotation: f64,
    #[serde(default)]
    pub is_flipped_horizontal: bool,
    #[serde(default)]
    pub is_flipped_vertical: bool,
    #[serde(default)]
    pub style: RawStyle,
    #[serde(default)]
    pub layers: Vec<RawLayer>,
    #[serde(default)]
    pub background_color: Option<RawColor>,
    #[serde(default)]
    pub has_background_color: bool,
    #[serde(default)]
    pub fixed_radius: f64,
    #[serde(default)]
    pub points: Vec<RawCurvePoint>,
    #[serde(default)]
    pub attributed_string: Option<RawAttributedString>,
    #[serde(default)]
    pub text_behaviour: i32,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawRect {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawStyle {
    #[serde(default)]
    pub fills: Vec<RawFill>,
    #[serde(default)]
    pub borders: Vec<RawBorder>,
    #[serde(default)]
    pub shadows: Vec<RawEffect>,
    #[serde(default)]
    pub inner_shadows: Vec<RawEffect>,
    #[serde(default)]
    pub context_settings: Option<RawContextSettings>,
    #[serde(default)]
    pub text_style: Option<RawTextStyle>,
    #[serde(default)]
    pub blur: Option<RawBlur>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawFill {
    #[serde(default = "visible")]
    pub is_enabled: bool,
    #[serde(default)]
    pub fill_type: i32,
    #[serde(default)]
    pub color: Option<RawColor>,
    #[serde(default)]
    pub gradient: Option<RawGradient>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawGradient {
    #[serde(default)]
    pub gradient_type: i32,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub elipse_length: Option<f64>,
    #[serde(default)]
    pub stops: Vec<RawGradientStop>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawGradientStop {
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub color: Option<RawColor>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawBorder {
    #[serde(default = "visible")]
    pub is_enabled: bool,
    #[serde(default)]
    pub fill_type: i32,
    #[serde(default)]
    pub color: Option<RawColor>,
    #[serde(default)]
    pub gradient: Option<RawGradient>,
    #[serde(default)]
    pub thickness: f64,
    #[serde(default)]
    pub position: i32,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawEffect {
    #[serde(default)]
    pub is_enabled: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawContextSettings {
    #[serde(default = "one")]
    pub opacity: f64,
    #[serde(default)]
    pub blend_mode: i32,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawBlur {
    #[serde(default)]
    pub is_enabled: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawTextStyle {
    #[serde(default)]
    pub encoded_attributes: Option<RawTextAttributes>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawTextAttributes {
    #[serde(rename = "MSAttributedStringFontAttribute", default)]
    pub font: Option<RawFontDescriptor>,
    #[serde(rename = "MSAttributedStringColorAttribute", default)]
    pub color: Option<RawColor>,
    #[serde(default)]
    pub paragraph_style: Option<RawParagraphStyle>,
    #[serde(default)]
    pub kerning: Option<f64>,
}

#[derive(Deserialize, Default, Clone)]
pub(crate) struct RawFontDescriptor {
    #[serde(default)]
    pub attributes: RawFontAttributes,
}

#[derive(Deserialize, Default, Clone)]
pub(crate) struct RawFontAttributes {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawParagraphStyle {
    #[serde(default)]
    pub alignment: i32,
    #[serde(default)]
    pub maximum_line_height: Option<f64>,
    #[serde(default)]
    pub minimum_line_height: Option<f64>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawAttributedString {
    #[serde(default)]
    pub string: String,
    #[serde(default)]
    pub attributes: Vec<RawStringAttribute>,
}

#[derive(Deserialize, Default, Clone)]
pub(crate) struct RawStringAttribute {
    #[serde(default)]
    pub attributes: RawTextAttributes,
}

#[derive(Deserialize, Default, Clone)]
pub(crate) struct RawColor {
    #[serde(default)]
    pub red: f64,
    #[serde(default)]
    pub green: f64,
    #[serde(default)]
    pub blue: f64,
    #[serde(default = "one")]
    pub alpha: f64,
}

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawCurvePoint {
    #[serde(default)]
    pub corner_radius: f64,
    #[serde(default)]
    pub point: String,
}

fn visible() -> bool {
    true
}

fn one() -> f64 {
    1.0
}
