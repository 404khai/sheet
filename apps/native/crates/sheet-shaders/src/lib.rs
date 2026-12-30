//! Paper shaders (`@paper-design/shaders` 0.0.81, Apache-2.0): the registry of the thirty
//! shaders a design can hold, their params and how params become uniforms, the box a shader
//! lives in, and a GPU renderer that draws one frame of a shader to pixels.
//!
//! `data/shaders.json` holds each shader's spec and its GLSL ES fragment source exactly as
//! Paper ships them, with the shared vertex source. It was generated from the TS registry,
//! which also checked that the generic param → uniform mapping below gives the same uniforms
//! as the TS functions on random params. `data/noise.png` is Paper's noise texture.

#![forbid(unsafe_code)]

pub mod custom;
pub mod element;
pub mod glsl;
#[cfg(not(target_arch = "wasm32"))]
pub mod gpu;
mod picture;
#[cfg_attr(target_arch = "wasm32", path = "player_web.rs")]
pub mod player;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;
use sheet_model::ops::NodePatch;
use sheet_model::{ElementNode, Namespace, Node, NodeId, Operation};

#[cfg(not(target_arch = "wasm32"))]
pub use gpu::{RenderError, Renderer};
pub use picture::sample;
pub use player::Frames;
pub use player::{Job, JobKey, Player};

/// Seconds into a shader's animation a still frame shows (captures, still shaders), as the
/// TS gallery's thumbnails do.
pub const STILL_SECONDS: f32 = 4.0;

pub const OPACITY_ATTRIBUTE: &str = "data-shader-opacity";
pub const HIDDEN_ATTRIBUTE: &str = "data-shader-hidden";
pub const NAME_ATTRIBUTE: &str = "data-shader";
pub const PARAMS_ATTRIBUTE: &str = "data-shader-params";
const MAX_COLORS: usize = 10;
const MAX_COLOR_LENGTH: usize = 64;
/// Room for a small picture written out as a data URL.
const MAX_IMAGE_LENGTH: usize = 2_000_000;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Param {
    pub key: String,
    pub kind: ParamKind,
    pub default: Value,
    #[serde(default)]
    pub min: Option<f64>,
    /// The range's top for a number; the most colours for a colour list.
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub options: Vec<String>,
    /// The uniform a number, colour, choice or toggle sets (`None` for the clock's `speed` and
    /// `frame`, colour lists and pictures).
    #[serde(default)]
    pub uniform: Option<String>,
    /// A choice's value per option.
    #[serde(default)]
    pub table: BTreeMap<String, f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamKind {
    Number,
    Color,
    Colors,
    Enum,
    Toggle,
    /// A picture's address, as an `<img>` takes it.
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Gradient,
    Pattern,
    Effect,
    Image,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shader {
    pub name: String,
    pub label: String,
    pub description: String,
    pub group: Group,
    pub params: Vec<Param>,
    /// Uniforms no param moves: sizing, and a few fixed settings.
    pub constants: BTreeMap<String, Value>,
    /// Whether it samples Paper's noise texture.
    pub noise: bool,
    /// Whether it samples its picture through mipmaps.
    #[serde(default)]
    pub mipmaps: bool,
    pub fragment: String,
}

#[derive(Deserialize)]
struct Registry {
    vertex: String,
    shaders: Vec<Shader>,
}

fn registry() -> &'static Registry {
    static R: OnceLock<Registry> = OnceLock::new();
    R.get_or_init(|| match serde_json::from_str(include_str!("../data/shaders.json")) {
        Ok(r) => r,
        // The data is compiled in; a parse failure is a broken build, caught by the tests.
        Err(_) => Registry { vertex: String::new(), shaders: Vec::new() },
    })
}

pub fn all() -> &'static [Shader] {
    &registry().shaders
}

pub fn vertex_source() -> &'static str {
    &registry().vertex
}

pub fn get(name: &str) -> Option<&'static Shader> {
    all().iter().find(|s| s.name == name)
}

/// A param's value after parsing: always in range, never raw input.
#[derive(Clone, Debug, PartialEq)]
pub enum ParamValue {
    Number(f64),
    Color(String),
    Colors(Vec<String>),
    Choice(String),
    Toggle(bool),
    Image(String),
}

impl ParamValue {
    fn to_json(&self) -> Value {
        match self {
            ParamValue::Toggle(on) => Value::Bool(*on),
            ParamValue::Number(n) => serde_json::json!(n),
            ParamValue::Color(c) | ParamValue::Choice(c) | ParamValue::Image(c) => Value::String(c.clone()),
            ParamValue::Colors(list) => Value::Array(list.iter().cloned().map(Value::String).collect()),
        }
    }
}

/// Parsed params in the shader's own order.
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub values: Vec<(String, ParamValue)>,
    pub custom: Option<std::sync::Arc<custom::Custom>>,
}

impl Params {
    pub fn get(&self, key: &str) -> Option<&ParamValue> {
        self.values.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Update one inspector value without serializing unrelated data URLs.
    pub fn set(&mut self, shader: &Shader, key: &str, value: &Value) {
        let custom = self.custom.iter().flat_map(|program| &program.params);
        if let Some(spec) = shader.params.iter().chain(custom).find(|p| p.key == key)
            && let Some((_, current)) = self.values.iter_mut().find(|(k, _)| k == key)
        {
            *current = parse_param(spec, Some(value));
        }
    }

    pub fn number(&self, key: &str) -> f64 {
        match self.get(key) {
            Some(ParamValue::Number(n)) => *n,
            _ => 0.0,
        }
    }

    /// The address of the picture the shader is given; `None` when it takes or has none.
    pub fn image(&self) -> Option<&str> {
        self.values.iter().find_map(|(_, v)| match v {
            ParamValue::Image(src) if !src.is_empty() => Some(src.as_str()),
            _ => None,
        })
    }

    /// Clock rate: the preset's `speed`, or `1.0` for custom programs on presets without one.
    pub fn speed(&self) -> f32 {
        match self.get("speed") {
            Some(ParamValue::Number(n)) => *n as f32,
            _ if self.custom.is_some() => 1.0,
            _ => 0.0,
        }
    }

    /// Where the animation stands `elapsed` seconds in.
    pub fn time(&self, elapsed: f32) -> f32 {
        elapsed * self.speed() + self.number("frame") as f32 / 1000.0
    }

    /// As the TS editor writes it into `data-shader-params`: keys in spec order.
    pub fn to_json_string(&self) -> String {
        let parts: Vec<String> = self.values.iter().map(|(k, v)| format!("{}:{}", Value::String(k.clone()), v.to_json())).collect();
        format!("{{{}}}", parts.join(","))
    }

    pub fn to_json(&self) -> Value {
        Value::Object(self.values.iter().map(|(k, v)| (k.clone(), v.to_json())).collect())
    }
}

fn color_ok(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty() && s.len() <= MAX_COLOR_LENGTH).map(str::to_owned)
}

fn parse_param(p: &Param, raw: Option<&Value>) -> ParamValue {
    match p.kind {
        ParamKind::Number => {
            let d = p.default.as_f64().unwrap_or(0.0);
            let v = raw.and_then(Value::as_f64).filter(|n| n.is_finite()).unwrap_or(d);
            ParamValue::Number(v.clamp(p.min.unwrap_or(f64::MIN), p.max.unwrap_or(f64::MAX)))
        }
        ParamKind::Color => ParamValue::Color(raw.and_then(color_ok).or_else(|| p.default.as_str().map(str::to_owned)).unwrap_or_else(|| "#000000".into())),
        ParamKind::Colors => {
            let default: Vec<String> = p.default.as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect()).unwrap_or_default();
            let cap = MAX_COLORS.min(p.max.map(|m| m as usize).unwrap_or(MAX_COLORS));
            let list: Vec<String> = raw.and_then(Value::as_array).map(|a| a.iter().filter_map(color_ok).take(cap).collect()).unwrap_or_default();
            ParamValue::Colors(if list.is_empty() { default } else { list })
        }
        ParamKind::Enum => {
            // A choice between on and off may be written as true or false.
            let v = raw
                .and_then(|v| v.as_str().or_else(|| v.as_bool().map(|on| if on { "on" } else { "off" })))
                .filter(|s| p.options.iter().any(|o| o == s));
            ParamValue::Choice(v.map(str::to_owned).or_else(|| p.default.as_str().map(str::to_owned)).unwrap_or_default())
        }
        ParamKind::Toggle => ParamValue::Toggle(raw.and_then(Value::as_bool).or_else(|| p.default.as_bool()).unwrap_or_default()),
        ParamKind::Image => ParamValue::Image(raw.and_then(Value::as_str).map(str::trim).filter(|s| s.len() <= MAX_IMAGE_LENGTH).unwrap_or_default().to_owned()),
    }
}

impl Shader {
    /// Fills defaults, clamps ranges and drops unknown keys.
    pub fn parse_params(&self, raw: &Value) -> Params {
        Params { values: self.params.iter().map(|p| (p.key.clone(), parse_param(p, raw.get(&p.key)))).collect(), custom: None }
    }

    pub fn takes_image(&self) -> bool {
        self.params.iter().any(|p| p.kind == ParamKind::Image)
    }

    /// The picture to draw while the design names none. Shaders that draw something of their
    /// own without one are left without.
    pub fn placeholder(&self) -> Option<&'static rune::Pixels> {
        (self.takes_image() && !matches!(self.name.as_str(), "liquid-metal" | "gem-smoke" | "paper-texture")).then(sample)
    }

    /// Whether it moves with `params`. Some shaders take a speed and draw one picture all the same.
    pub fn animates(&self, params: &Params) -> bool {
        params.speed() != 0.0 && (params.custom.is_some() || self.fragment.contains("u_time"))
    }

    pub fn validate_custom(&self, program: &custom::Custom) -> Result<(), String> {
        #[cfg(not(target_arch = "wasm32"))]
        crate::gpu::fragment(self, Some(program)).map(|_| ())?;
        #[cfg(target_arch = "wasm32")]
        let _ = program;
        Ok(())
    }

    pub fn defaults(&self) -> Params {
        self.parse_params(&Value::Null)
    }

    /// The uniforms `params` give, beside the ones the renderer sets (time, resolution).
    pub fn uniforms(&self, params: &Params) -> BTreeMap<String, Uniform> {
        let mut out: BTreeMap<String, Uniform> = self
            .constants
            .iter()
            .filter_map(|(k, v)| {
                let n = v.as_f64().or_else(|| v.as_bool().map(|b| if b { 1.0 } else { 0.0 }))?;
                Some((k.clone(), Uniform::Float(n as f32)))
            })
            .collect();
        for p in &self.params {
            let Some(value) = params.get(&p.key) else { continue };
            match (value, &p.uniform) {
                (ParamValue::Number(n), Some(u)) => {
                    out.insert(u.clone(), Uniform::Float(*n as f32));
                }
                (ParamValue::Color(c), Some(u)) => {
                    out.insert(u.clone(), Uniform::Vec4(shader_color(c)));
                }
                (ParamValue::Choice(c), Some(u)) => {
                    let v = p.table.get(c).copied().unwrap_or(0.0);
                    out.insert(u.clone(), Uniform::Float(v as f32));
                }
                (ParamValue::Toggle(on), Some(u)) => {
                    out.insert(u.clone(), Uniform::Float(f32::from(u8::from(*on))));
                }
                (ParamValue::Colors(list), _) => {
                    out.insert("u_colors".into(), Uniform::Vec4s(list.iter().map(|c| shader_color(c)).collect()));
                    out.insert("u_colorsCount".into(), Uniform::Float(list.len() as f32));
                }
                _ => {}
            }
        }
        out
    }

    /// The params as the TS registry lists them: `{ kind, min, max, default }`, `{ kind, options, default }`, …
    pub fn param_specs_json(&self) -> Value {
        Value::Object(
            self.params
                .iter()
                .map(|p| {
                    let mut o = serde_json::Map::new();
                    let kind = match p.kind {
                        ParamKind::Number => "number",
                        ParamKind::Color => "color",
                        ParamKind::Colors => "colors",
                        ParamKind::Enum => "enum",
                        ParamKind::Toggle => "toggle",
                        ParamKind::Image => "image",
                    };
                    o.insert("kind".into(), kind.into());
                    match p.kind {
                        ParamKind::Number => {
                            o.insert("min".into(), serde_json::json!(p.min));
                            o.insert("max".into(), serde_json::json!(p.max));
                        }
                        ParamKind::Enum => {
                            o.insert("options".into(), serde_json::json!(p.options));
                        }
                        ParamKind::Colors => {
                            o.insert("max".into(), serde_json::json!(p.max));
                        }
                        ParamKind::Color | ParamKind::Toggle | ParamKind::Image => {}
                    }
                    o.insert("default".into(), p.default.clone());
                    (p.key.clone(), Value::Object(o))
                })
                .collect(),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Uniform {
    Float(f32),
    Vec2([f32; 2]),
    Vec4([f32; 4]),
    Vec4s(Vec<[f32; 4]>),
}

/// A CSS colour as the straight sRGB components Paper hands its shaders (black when unreadable).
pub fn shader_color(css: &str) -> [f32; 4] {
    match sheet_css::color::parse_color(css) {
        Some(sheet_css::color::ColorValue::Rgba(c)) => [c.r, c.g, c.b, c.a].map(|x| x.clamp(0.0, 1.0)),
        _ => [0.0, 0.0, 0.0, 1.0],
    }
}

/// Opacity of only the shader paint, independent of children and borders.
pub fn opacity(attributes: &sheet_model::Props) -> f32 {
    attributes.get(OPACITY_ATTRIBUTE).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1.).clamp(0., 1.)
}

/// Whether `node` is a shader box.
pub fn is_shader(node: Option<&Node>) -> bool {
    matches!(node, Some(Node::Element(e)) if e.attributes.get(NAME_ATTRIBUTE).is_some_and(|n| get(n).is_some()))
}

/// The shader a node draws and its params (defaults where its attribute is unreadable).
pub fn info(node: Option<&Node>) -> Option<(&'static Shader, Params)> {
    let Some(Node::Element(e)) = node else { return None };
    read(&e.attributes)
}

/// [`info`] from a node's attributes alone.
pub fn read(attributes: &sheet_model::Props) -> Option<(&'static Shader, Params)> {
    let shader = get(attributes.get(NAME_ATTRIBUTE)?)?;
    let raw: Value = attributes.get(PARAMS_ATTRIBUTE).and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
    let custom = attributes.get(custom::ATTRIBUTE).and_then(|s| custom::Custom::parse(s).ok());
    Some((shader, shader.with_custom(&raw, custom)))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub parent: Option<NodeId>,
    pub order: f64,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub params: Value,
    /// Free-positioned at this point of its parent; in the parent's flow when `None`.
    pub at: Option<(f64, f64)>,
}

fn px(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 { format!("{}px", r as i64) } else { format!("{r}px") }
}

/// The `div` a shader draws into; its params live in one validated attribute.
pub fn node(shader: &Shader, opts: &Options) -> Node {
    let mut attributes = sheet_model::Props::new();
    attributes.insert(NAME_ATTRIBUTE.into(), shader.name.clone());
    attributes.insert(PARAMS_ATTRIBUTE.into(), shader.parse_params(&opts.params).to_json_string());
    attributes.insert("aria-label".into(), shader.label.clone());
    let mut styles = sheet_model::Props::new();
    if let Some((x, y)) = opts.at {
        styles.insert("position".into(), "absolute".to_owned());
        styles.insert("left".into(), px(x));
        styles.insert("top".into(), px(y));
    }
    styles.insert("width".into(), px(opts.width.unwrap_or(400.0)));
    styles.insert("height".into(), px(opts.height.unwrap_or(300.0)));
    Node::Element(ElementNode { id: sheet_model::new_id("element"), parent_id: opts.parent.clone(), order: opts.order, namespace: Namespace::Html, tag: "div".into(), attributes, styles })
}

/// One `node.patch` merging `params` over the current ones and setting the size; `None` when
/// the node is not a shader or nothing was asked for.
pub fn patch_operation(node: Option<&Node>, params: Option<&Value>, width: Option<f64>, height: Option<f64>) -> Option<Operation> {
    let (shader, current) = info(node)?;
    let mut styles = sheet_model::PropsPatch::new();
    if let Some(w) = width {
        styles.insert("width".into(), Some(px(w)));
    }
    if let Some(h) = height {
        styles.insert("height".into(), Some(px(h)));
    }
    let mut attributes = BTreeMap::new();
    if let Some(change) = params {
        let mut merged = current.to_json();
        if let (Value::Object(m), Value::Object(c)) = (&mut merged, change) {
            for (k, v) in c {
                m.insert(k.clone(), v.clone());
            }
        }
        attributes.insert(PARAMS_ATTRIBUTE.into(), Some(shader.with_custom(&merged, current.custom).to_json_string()));
    }
    if styles.is_empty() && attributes.is_empty() {
        return None;
    }
    Some(Operation::NodePatch { id: node?.id().to_owned(), patch: NodePatch::Element { tag: None, attributes, styles } })
}

#[cfg(test)]
mod tests;
