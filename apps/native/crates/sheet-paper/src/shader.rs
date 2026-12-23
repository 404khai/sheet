//! Paper's shader layers as Sheet's: a box with the shader's name and its settings.

use serde_json::{Map, Value, json};

use crate::Writer;
use crate::style::{Styles, escape, faded, kebab};

/// The fill Paper puts behind each shader that has a `colorBack`.
const BACK: [(&str, &str); 24] = [("swirl", "#330000"), ("grain-gradient", "#000000"), ("static-radial-gradient", "#000000"), ("spiral", "#001429"), ("color-panels", "#000000"), ("neuro-noise", "#000000"), ("perlin-noise", "#632ad5"), ("waves", "#000000"), ("dot-grid", "#000000"), ("dot-orbit", "#000000"), ("god-rays", "#000000"), ("smoke-ring", "#000000"), ("metaballs", "#000000"), ("pulsing-border", "#000000"), ("dithering", "#000000"), ("liquid-metal", "#AAAAAC"), ("gem-smoke", "#f0efea"), ("water", "#909090"), ("paper-texture", "#d3d2ab"), ("image-dithering", "#000c38"), ("fluted-glass", "#00000000"), ("heatmap", "#000000"), ("halftone-dots", "#f2f1e8"), ("halftone-cmyk", "#fbfaf5")];
/// Shaders that draw Paper's sample picture until they are given one.
const PICTURE: [&str; 7] = ["water", "paper-texture", "image-dithering", "fluted-glass", "lens-distortion", "halftone-dots", "halftone-cmyk"];
const SAMPLE: &str = "https://app.paper.design/static/flowers.webp";
/// The logo Heatmap draws until it is given another.
const HEATED: &str = "https://shaders.paper.design/images/logos/diamond.svg";

/// Paper's component name as Sheet spells it.
pub fn slug(name: &str) -> String {
    match name {
        "MetaBalls" => "metaballs".into(),
        name => kebab(name).trim_start_matches('-').to_owned(),
    }
}

/// A setting that newer releases of the shaders count on another scale than Sheet's.
fn rescaled(shader: &str, key: &str, value: f64) -> Option<f64> {
    let rounded = |v: f64| (v * 1_000.0).round() / 1_000.0;
    match (shader, key) {
        ("static-mesh-gradient", "mixing") => Some(rounded(((value - 0.2) / 0.55).clamp(0.0, 1.0).powf(0.6))),
        ("simplex-noise", "softness") => Some(rounded((value * 2.0).clamp(0.0, 1.0))),
        _ => None,
    }
}

pub fn back(name: &str) -> Option<&'static str> {
    let name = slug(name);
    BACK.iter().find(|(n, _)| *n == name).map(|(_, color)| *color)
}

impl Writer<'_> {
    pub(crate) fn shader(&mut self, name: &str, label: &str, params: Map<String, Value>, styles: &Styles) {
        self.html.push_str(&format!("<div data-name=\"{}\" data-shader=\"{}\" data-shader-params=\"{}\"{}></div>",
            escape(label), escape(&slug(name)), escape(&Value::Object(params).to_string()), styles.attribute()));
    }

    /// A shader's settings, from the props of a layer or of component code. Paper leaves out
    /// the ones that have its defaults.
    pub(crate) fn shader_params(&mut self, name: &str, props: &Map<String, Value>) -> Map<String, Value> {
        let name = slug(name);
        let mut params = Map::new();
        if back(&name).is_some() {
            params.insert("colorBack".into(), json!("#00000000"));
        }
        if name == "static-mesh-gradient" {
            params.insert("rotation".into(), json!(270));
        }
        for (key, value) in props {
            match (key.as_str(), value) {
                (_, Value::Null) => {}
                ("image", Value::String(address)) => {
                    let address = self.picture_address(address).unwrap_or_else(|| address.clone());
                    if [SAMPLE, HEATED].contains(&address.as_str()) {
                        self.pictures.insert(address.clone());
                    }
                    params.insert(key.clone(), json!(address));
                }
                ("margin", value) => {
                    for side in ["marginLeft", "marginRight", "marginTop", "marginBottom"] {
                        params.entry(side).or_insert_with(|| value.clone());
                    }
                }
                (_, Value::String(text)) => {
                    params.insert(key.clone(), json!(self.literal(text)));
                }
                (_, Value::Array(list)) => {
                    let list: Vec<Value> = list.iter().map(|v| v.as_str().map_or_else(|| v.clone(), |text| json!(self.literal(text)))).collect();
                    params.insert(key.clone(), json!(list));
                }
                (_, value) => {
                    params.insert(key.clone(), value.clone());
                }
            }
        }
        if params.get("image").is_none_or(|i| *i == "") {
            if PICTURE.contains(&name.as_str()) {
                self.pictures.insert(SAMPLE.into());
                params.insert("image".into(), json!(SAMPLE));
            } else if name == "heatmap" {
                self.pictures.insert(HEATED.into());
                params.insert("image".into(), json!(HEATED));
            }
        }
        for (key, value) in &mut params {
            if let Some(number) = value.as_f64().and_then(|number| rescaled(&name, key, number)) {
                *value = json!(number);
            }
        }
        params
    }

    /// Colors, which a layer keeps apart from its other props. A hidden one is left out.
    pub(crate) fn shader_colors(&mut self, meta: &Value, params: &mut Map<String, Value>) {
        let mut color = |item: &Value| -> Option<String> {
            (item["isVisible"] != false).then(|| self.color(&item["color"]).map(|c| self.literal(&c)))?
        };
        for (key, value) in meta.as_object().into_iter().flatten() {
            let value = match value {
                Value::Array(list) => json!(list.iter().filter_map(&mut color).collect::<Vec<_>>()),
                value => json!(color(value).unwrap_or_else(|| "#00000000".into())),
            };
            params.insert(key.clone(), value);
        }
    }

    /// A color without variables, which shaders can't read.
    fn literal(&self, value: &str) -> String {
        let mut value = value.to_owned();
        for _ in 0..16 {
            let Some(start) = value.find("var(") else { break };
            let Some(end) = value[start..].find(')').map(|e| start + e) else { break };
            let name = value[start + 4..end].split(',').next().unwrap_or_default().trim().to_owned();
            let token = self.data["tokens"].get(&name).or_else(|| {
                let id = self.tokens.iter().find(|(_, css)| **css == format!("var({name})")).map(|(id, _)| *id).or_else(|| self.token_id(&name))?;
                self.data["tokens"].get(id)
            });
            let Some(found) = token.and_then(|t| self.token_value(t, 0)) else { break };
            value.replace_range(start..=end, &found);
        }
        // `color-mix(in oklab, <color> <alpha>, transparent)`, as faded colors are written.
        let mixed = value.strip_prefix("color-mix(in oklab, ").and_then(|v| v.strip_suffix(", transparent)")).and_then(|v| v.rsplit_once(' ')).and_then(|(base, alpha)| faded(base, alpha));
        mixed.unwrap_or(value)
    }
}
