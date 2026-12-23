//! Layers copied in Paper (paper.design), as HTML for Sheet's importer. Paper puts its layer
//! tree on the clipboard as JSON inside an HTML comment. Reading it never mutates a design.

#![forbid(unsafe_code)]

mod component;
mod script;
mod shader;
mod style;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use style::{Styles, escape};

const OPEN: &str = "<paper-paste-start data-embed=\"";
const CLOSE: &str = "\"></paper-paste-start>";
const MAX_CLIPBOARD: usize = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 200;
const UNREADABLE: &str = "Sheet couldn't read the Paper clipboard. Copy the layers again. If it keeps failing, Paper may have changed its format.";

pub struct PaperImport {
    /// A `:root` rule with the variables the design lacks, then the layers.
    pub html: String,
    /// What the layers use that Sheet leaves out or approximates.
    pub warnings: Vec<String>,
    /// Addresses in `html` of pictures the clipboard only names.
    pub pictures: Vec<String>,
}

pub fn is_clipboard(html: &str) -> bool {
    payload(html).is_some()
}

fn payload(html: &str) -> Option<&str> {
    Some(html.split_once(OPEN)?.1.rsplit_once(CLOSE)?.0)
}

/// Converts copied layers. `variables` are the design's own (name without dashes → value): a
/// Paper token with the same name and value reuses the variable, and one with another value
/// gets a new name. Several layers keep their arrangement from `origin` when it is given.
pub fn from_clipboard(html: &str, variables: &BTreeMap<String, String>, origin: Option<(f64, f64)>) -> Result<PaperImport, String> {
    from_clipboard_as(html, variables, origin, "")
}

/// [`from_clipboard`] with `namespace` in front of every id a drawing defines, so drawings from
/// separate pastes don't share them.
pub fn from_clipboard_as(html: &str, variables: &BTreeMap<String, String>, origin: Option<(f64, f64)>, namespace: &str) -> Result<PaperImport, String> {
    let payload = payload(html).ok_or(UNREADABLE)?;
    if payload.len() > MAX_CLIPBOARD {
        return Err("The Paper selection is too large to paste. Copy fewer layers at a time.".into());
    }
    let data: Value = serde_json::from_str(payload).map_err(|_| UNREADABLE)?;
    let roots: Vec<&str> = data["topLevelNodeIds"].as_array().ok_or(UNREADABLE)?.iter().filter_map(Value::as_str).collect();
    if !data["nodes"].is_object() || roots.is_empty() {
        return Err(UNREADABLE.into());
    }
    let mut out = Writer { data: &data, tokens: BTreeMap::new(), warnings: BTreeSet::new(), pictures: BTreeSet::new(), seen: BTreeSet::new(), html: String::new(), no_italic: false, interpreter: None, namespace, drawings: 0, drawn: 0 };
    let root_rule = out.name_tokens(variables);
    let position = |id: &str| Some((data["positions"][id][0].as_f64()?, data["positions"][id][1].as_f64()?));
    let corner = roots.iter().filter_map(|id| position(id)).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)));
    for id in &roots {
        let place = match (origin, corner, position(id)) {
            (Some(o), Some(c), Some(p)) if roots.len() > 1 => Some((o.0 + p.0 - c.0, o.1 + p.1 - c.1)),
            _ => None,
        };
        out.node(id, Parent::Canvas(place), 0)?;
    }
    if out.html.is_empty() {
        return Err(UNREADABLE.into());
    }
    let style = if root_rule.is_empty() { String::new() } else { format!("<style>:root{{{root_rule}}}</style>") };
    Ok(PaperImport { html: style + &out.html, warnings: out.warnings.into_iter().collect(), pictures: out.pictures.into_iter().collect() })
}

/// What holds a layer, which decides how it is placed and whether it may shrink.
#[derive(Clone, Copy)]
enum Parent {
    Canvas(Option<(f64, f64)>),
    Layer(Holder),
}

/// How a layer arranges the ones inside it.
#[derive(Clone, Copy, Default)]
struct Holder {
    /// Everything inside is placed by hand.
    freeform: bool,
    column: bool,
}

impl Holder {
    fn of(styles: &Styles) -> Self {
        Self { freeform: false, column: styles.get("flex-direction").or_else(|| styles.get("flex-flow")).is_some_and(|d| d.contains("column")) }
    }

    fn settle(self, styles: &mut Styles) {
        if self.freeform && styles.get("position").is_none() {
            styles.set("position", "absolute");
        }
        // `z-index` works on flex and grid items without a position; Sheet wants one.
        if styles.get("z-index").is_some() && styles.get("position").is_none() {
            styles.set("position", "relative");
        }
        // Paper keeps a fixed size in a flex parent, where CSS would shrink it.
        let fixed = styles.get(if self.column { "height" } else { "width" }).is_some_and(|v| v.ends_with("px"));
        if fixed && styles.get("flex-shrink").is_none() && styles.get("flex").is_none() && styles.get("position") != Some("absolute") {
            styles.set("flex-shrink", "0");
        }
    }
}

struct Writer<'a> {
    data: &'a Value,
    /// Token id → its CSS: a `var()` for a color, or the value itself.
    tokens: BTreeMap<&'a str, String>,
    warnings: BTreeSet<String>,
    pictures: BTreeSet<String>,
    seen: BTreeSet<&'a str>,
    html: String,
    /// Whether the font of the text being written has no italic.
    no_italic: bool,
    /// Started by the first component.
    interpreter: Option<script::Interpreter>,
    /// What the ids drawings define start with.
    namespace: &'a str,
    /// Drawings (`svg` layers) written so far.
    drawings: usize,
    /// Layers drawn from components so far.
    drawn: usize,
}

impl<'a> Writer<'a> {
    /// Names every token as a variable and returns the declarations the design lacks.
    fn name_tokens(&mut self, variables: &BTreeMap<String, String>) -> String {
        let mut taken: BTreeMap<String, String> = variables.clone();
        let mut fresh = Vec::new();
        let tokens = self.data["tokens"].as_object();
        for (id, token) in tokens.into_iter().flatten() {
            let name = token["name"].as_str().unwrap_or_default().trim_start_matches("--");
            let Some(value) = self.token_value(token, 0) else {
                self.warnings.insert(format!("The Paper token “{name}” was left out."));
                continue;
            };
            let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' }).collect();
            let name = if name.is_empty() { "token".to_owned() } else { name };
            let same = |have: &String| style::same_color(have, &value);
            let name = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name}-{n}")))
                .find(|n| taken.get(n).is_none_or(same)).unwrap_or_default();
            if !taken.contains_key(&name) {
                taken.insert(name.clone(), value.clone());
                fresh.push((name.clone(), value, &token["value"]));
            }
            if token["modes"].as_object().is_some_and(|m| !m.is_empty()) {
                self.warnings.insert("Tokens came over with the values of their first mode.".into());
            }
            self.tokens.insert(id, format!("var(--{name})"));
        }
        fresh.into_iter().map(|(name, value, source)| {
            // A token that points at another one keeps doing so.
            // One that would point at itself, through tokens that share its name, stays a value.
            if self.leads_to(source, &format!("var(--{name})")) {
                return format!("--{name}:{value};");
            }
            let value = source.as_str().and_then(|id| self.tokens.get(id)).cloned()
                .or_else(|| (source["type"] == "alpha").then(|| self.color(source)).flatten()).unwrap_or(value);
            format!("--{name}:{value};")
        }).collect()
    }

    /// Whether the tokens `value` points at include one written as `css`.
    fn leads_to(&self, value: &Value, css: &str) -> bool {
        let mut value = value;
        for _ in 0..16 {
            if value["type"] == "alpha" {
                value = &value["base"];
            }
            let Some(id) = value.as_str() else { break };
            if self.tokens.get(id).is_some_and(|t| t == css) {
                return true;
            }
            value = &self.data["tokens"][id]["value"];
        }
        false
    }

    /// What a token comes to as CSS, following the tokens it points at.
    fn token_value(&self, token: &Value, depth: usize) -> Option<String> {
        let value = &token["value"];
        if depth > 16 {
            return None;
        }
        if let Some(target) = value.as_str().and_then(|id| self.data["tokens"].get(id)) {
            return self.token_value(target, depth + 1);
        }
        match (value, token["type"].as_str().unwrap_or_default()) {
            (Value::Number(n), "fontWeight") => Some(n.to_string()),
            (Value::Number(n), "lineHeight" | "opacity") => Some(format!("{}%", (n.as_f64()? * 100_000.0).round() / 1_000.0)),
            (Value::Number(n), _) => Some(format!("{n}px")),
            (Value::String(s), kind) => style::safe(s).then(|| match kind {
                "fontFamily" if !s.contains(['"', '\'', ',']) => format!("'{s}', system-ui"),
                _ => s.clone(),
            }),
            (value, _) if value["type"] == "alpha" => {
                let base = &value["base"];
                let base = match base.as_str() {
                    Some(id) => self.token_value(self.data["tokens"].get(id)?, depth + 1)?,
                    None => self.color(base)?,
                };
                style::faded(&base, &self.alpha(&value["alpha"], depth)?)
            }
            (value, _) => self.color(value),
        }
    }

    /// An opacity as a percentage: a number, or a token at most a few steps from one.
    fn alpha(&self, alpha: &Value, depth: usize) -> Option<String> {
        match alpha.as_str() {
            Some(id) => self.tokens.get(id).cloned().or_else(|| self.token_value(self.data["tokens"].get(id)?, depth.max(12) + 1)),
            None => Some(format!("{}%", (alpha.as_f64()? * 100_000.0).round() / 1_000.0)),
        }
    }

    fn children(&self, id: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        self.data["parentToChildrenIndex"][id].as_array().into_iter().flatten().filter_map(Value::as_str)
    }

    fn node(&mut self, id: &'a str, parent: Parent, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("The Paper layers are nested too deeply to paste.".into());
        }
        let node = &self.data["nodes"][id];
        if !node.is_object() || !self.seen.insert(id) {
            return Ok(());
        }
        let kind = node["component"].as_str().unwrap_or_default();
        let mut styles = self.styles(node, kind);
        if freeform(node) {
            styles.remove("display");
        }
        self.columns(id, &mut styles);
        if node["isVisible"] == false {
            styles.set("display", "none");
        }
        match parent {
            // The canvas position belongs to the Paper file, not to the layer.
            Parent::Canvas(place) => {
                for key in ["position", "left", "top", "right", "bottom"] {
                    styles.remove(key);
                }
                if let Some((x, y)) = place {
                    styles.set("position", "absolute");
                    styles.set("left", format!("{x}px"));
                    styles.set("top", format!("{y}px"));
                }
                // Paper breaks a word that doesn't fit, on its whole canvas.
                if kind != "SVG" && styles.get("overflow-wrap").is_none() {
                    styles.set("overflow-wrap", "anywhere");
                }
                // The text size of Paper's canvas, which lines of layers without text go by.
                if kind != "SVG" && kind != "Text" {
                    for (key, value) in [("font-size", "12px"), ("line-height", "16px")] {
                        if styles.get(key).is_none() {
                            styles.set(key, value);
                        }
                    }
                }
            }
            Parent::Layer(holder) => holder.settle(&mut styles),
        }
        if styles.get("position").is_none() && self.children(id).any(|c| freeform(node) || self.data["nodes"][c]["styles"]["position"] == "absolute") {
            styles.set("position", "relative");
        }
        if node["ref"].is_object() {
            let holder = if let Parent::Layer(holder) = parent { holder } else { Holder::default() };
            return self.instance(id, node, &styles, holder, depth);
        }
        if let Some(name) = kind.strip_prefix("Shader").filter(|name| *name != "Mount") {
            let label = node["label"].as_str().map_or_else(|| component::spaced(name), str::to_owned);
            let props = node["props"].as_object().cloned().unwrap_or_default();
            let mut params = self.shader_params(name, &props);
            self.shader_colors(&node["propMeta"], &mut params);
            self.shader(name, &label, params, &styles);
            return Ok(());
        }
        let picture = if node["tag"] == "img" { self.picture(node) } else { None };
        // A picture layer filled with a color or gradient has nothing for an `<img>` to load.
        let tag = node["tag"].as_str().filter(|t| tag_allowed(t) && (*t != "img" || picture.is_some())).unwrap_or(match kind {
            "SVG" => "svg",
            "SVGVisualElement" => "g",
            _ => "div",
        });
        let mut attrs = String::new();
        if let Some(label) = node["label"].as_str() {
            attrs.push_str(&format!(" data-name=\"{}\"", escape(label)));
        }
        if kind == "SVG" {
            self.drawings += 1;
        }
        if kind == "SVGVisualElement" && node["tag"] == "" {
            self.html.push_str(&escape(node["textValue"].as_str().unwrap_or_default()));
            return Ok(());
        }
        if matches!(kind, "SVG" | "SVGVisualElement") {
            self.svg_attributes(node, kind, &mut attrs);
        } else if let Some((url, fit)) = picture {
            attrs.push_str(&format!(" src=\"{}\" alt=\"\"", escape(&url)));
            styles.remove("background-image");
            styles.remove("background-size");
            styles.remove("background-position");
            styles.remove("background-repeat");
            styles.set("object-fit", fit);
        } else if !matches!(kind, "Frame" | "Rectangle" | "Text") {
            self.warnings.insert(format!("Paper “{kind}” layers came over as plain boxes."));
        }
        self.html.push_str(&format!("<{tag}{attrs}{}>", styles.attribute()));
        if matches!(tag, "img" | "input" | "br" | "hr") {
            return Ok(());
        }
        if matches!(kind, "SVG" | "SVGVisualElement") {
            self.svg_definitions(&node["svgNonRenderedElements"], 0);
            self.html.push_str(&escape(node["textValue"].as_str().unwrap_or_default()));
        }
        if kind == "Text" {
            let spaced = styles.get("white-space").is_some_and(|w| w.starts_with("pre") && w != "pre-line");
            self.text(node, spaced);
        }
        let holder = Holder { freeform: freeform(node), ..Holder::of(&styles) };
        for child in self.children(id) {
            self.node(child, Parent::Layer(holder), depth + 1)?;
        }
        self.html.push_str(&format!("</{tag}>"));
        Ok(())
    }

    /// Sheet doesn't lay out text columns. A grid filled column by column puts equally tall
    /// layers in the same places.
    fn columns(&mut self, id: &str, styles: &mut Styles) {
        let count = styles.get("column-count").and_then(|c| c.parse::<usize>().ok()).filter(|c| (1..=100).contains(c));
        let layers = self.children(id).count();
        let (Some(count), true) = (count, layers > 0) else { return };
        styles.remove("column-count");
        styles.set("display", "grid");
        styles.set("grid-auto-flow", "column");
        styles.set("grid-template-columns", format!("repeat({count}, minmax(0, 1fr))"));
        styles.set("grid-template-rows", format!("repeat({}, auto)", layers.div_ceil(count)));
        if styles.get("column-gap").is_none() && styles.get("gap").is_none() {
            styles.set("column-gap", "1em");
        }
        self.warnings.insert("Text columns came over as a grid.".into());
    }

    /// Text blocks (one per line) of plain strings and `[string, formatting]` runs.
    /// `spaced` text keeps its runs of spaces, which HTML import would collapse.
    fn text(&mut self, node: &Value, spaced: bool) {
        let mut gap = true;
        let mut clean = |text: &str| -> String {
            if !spaced {
                return escape(text);
            }
            let kept: String = text.chars().map(|c| {
                let space = c == ' ';
                let c = if space && gap { '\u{a0}' } else { c };
                gap = space;
                c
            }).collect();
            escape(&kept)
        };
        let mut lines: Vec<(&str, &Value)> = node["b"].as_object().into_iter().flatten()
            .map(|(_, line)| (line[0].as_str().unwrap_or_default(), &line[1])).collect();
        lines.sort_by_key(|(order, _)| *order);
        for (i, (_, runs)) in lines.into_iter().enumerate() {
            if i > 0 {
                self.html.push_str("<br>");
            }
            for run in runs.as_array().into_iter().flatten() {
                if let Some(text) = run.as_str() {
                    self.html.push_str(&clean(text));
                } else if let Some(text) = run[0].as_str() {
                    let mut styles = Styles::default();
                    self.own_styles(&run[1], &mut styles);
                    self.meta(&run[1]["styleMeta"], true, &mut styles);
                    self.keep_upright(&mut styles);
                    self.html.push_str(&format!("<span{}>{}</span>", styles.attribute(), clean(text)));
                }
            }
        }
    }
}

/// Paper marks a layer whose children are all placed absolutely with `display: *`, and leaves
/// `position` off the children.
fn freeform(node: &Value) -> bool {
    node["styles"]["display"] == "*"
}

fn tag_allowed(tag: &str) -> bool {
    !tag.is_empty() && tag.bytes().all(|b| b.is_ascii_alphanumeric())
        && !matches!(tag.to_ascii_lowercase().as_str(), "script" | "style" | "iframe" | "object" | "embed" | "link" | "meta" | "base" | "template" | "title" | "noscript")
}

#[cfg(test)]
mod tests;
