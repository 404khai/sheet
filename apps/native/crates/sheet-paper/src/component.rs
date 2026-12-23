//! Paper component instances: the component's own code is run, and what it draws is written as
//! plain layers with the edits made on that one instance.

use serde_json::{Map, Value, json};

use crate::script::Interpreter;
use crate::style::{Styles, escape, kebab, number, reset, safe, svg_name};
use crate::{Holder, MAX_DEPTH, Parent, Writer, tag_allowed};

/// Layers one paste may draw from components.
const MAX_DRAWN: usize = 50_000;

/// Properties a layer hands down to the text inside it.
fn inherited(key: &str) -> bool {
    key.starts_with("font-") || matches!(key, "color" | "letter-spacing" | "line-height" | "overflow-wrap" | "paint-order" | "text-align"
        | "text-decoration-skip-ink" | "text-indent" | "text-shadow" | "text-transform" | "text-underline-offset" | "text-wrap" | "text-wrap-mode"
        | "text-wrap-style" | "white-space" | "white-space-collapse" | "word-break" | "word-spacing" | "-webkit-text-fill-color"
        | "-webkit-text-stroke" | "-webkit-text-stroke-color" | "-webkit-text-stroke-width")
}

const INLINE: [&str; 33] = ["a", "abbr", "acronym", "b", "bdo", "big", "button", "cite", "code", "del", "dfn", "em", "i", "input", "ins", "kbd", "label", "map",
    "mark", "object", "output", "q", "s", "samp", "select", "small", "span", "strike", "strong", "sub", "sup", "time", "u"];

fn inline_tag(tag: &str) -> bool {
    INLINE.contains(&tag) || matches!(tag, "tt" | "var" | "textarea")
}

/// Which instance is being drawn.
#[derive(Clone, Copy)]
struct Scope<'s> {
    /// The instance's path below the pasted one (empty for that one itself).
    path: &'s str,
    /// The edits made on the pasted instance, by path.
    edits: &'s Value,
    /// Tells repeated instances apart for their random numbers.
    seed: &'s str,
}

impl<'s> Scope<'s> {
    fn path(&self, id: &str) -> String {
        if self.path.is_empty() { id.to_owned() } else { format!("{}.{id}", self.path) }
    }

    fn edit(&self, path: &str) -> &'s Value {
        &self.edits[path]
    }
}

/// How the instance itself is styled where it was placed, for its outermost layer.
#[derive(Clone, Default)]
struct Outer<'o> {
    name: Option<String>,
    styles: Option<&'o Styles>,
    edits: Vec<&'o Value>,
}

/// Where a drawn layer goes.
#[derive(Clone, Copy)]
struct Place<'p> {
    text: &'p Styles,
    holder: Holder,
    depth: usize,
}

impl<'a> Writer<'a> {
    /// A pasted instance. `styles` are the ones it has on the canvas.
    pub(crate) fn instance(&mut self, id: &'a str, node: &'a Value, styles: &Styles, holder: Holder, depth: usize) -> Result<(), String> {
        let reference = &node["ref"];
        let component = reference["id"].as_str().unwrap_or_default();
        let name = self.data["components"][component]["name"].as_str().unwrap_or("component").to_owned();
        let mut props = reference["props"].as_object().cloned().unwrap_or_default();
        for child in self.children(id) {
            let slot = self.data["slots"][child].as_str().unwrap_or("children");
            let layers = props.entry(slot).or_insert(Value::Null);
            if !layers["$layers"].is_array() {
                *layers = json!({"$layers": []});
            }
            if let Some(layers) = layers["$layers"].as_array_mut() {
                layers.push(json!({"type": "layer", "id": child}));
            }
        }
        let label = node["label"].as_str().filter(|_| node["labelIsModified"] == true).unwrap_or(&name).to_owned();
        let start = self.html.len();
        let seen = self.seen.clone();
        let scope = Scope { path: "", edits: &reference["overrides"], seed: id };
        let outer = Outer { name: Some(label), styles: Some(styles), edits: vec![&reference["overrides"]["$root"]] };
        let place = Place { text: &Styles::default(), holder, depth };
        match self.render(component, &props, &scope, &outer, place) {
            Ok(()) => {
                self.warnings.insert("Paper components came over as plain layers.".into());
            }
            Err(_) => {
                self.html.truncate(start);
                self.seen = seen;
                self.warnings.insert(format!("The “{name}” component couldn't be drawn, so only the layers placed inside it came over."));
                self.html.push_str(&format!("<div data-name=\"{}\"{}>", escape(&name), styles.attribute()));
                for child in self.children(id) {
                    self.node(child, Parent::Layer(Holder::default()), depth + 1)?;
                }
                self.html.push_str("</div>");
            }
        }
        Ok(())
    }

    /// Runs a component and writes what it draws.
    fn render(&mut self, id: &str, props: &Map<String, Value>, scope: &Scope<'_>, outer: &Outer<'_>, place: Place<'_>) -> Result<(), String> {
        if place.depth > MAX_DEPTH {
            return Err("nested too deeply".into());
        }
        let component = &self.data["components"][id];
        let compiled = &component["compiled"];
        let code = compiled["code"].as_str().ok_or("no code")?;
        let (mut given, mut lists) = (Map::new(), Map::new());
        let style = json!({"name": "style", "type": "value"});
        let declared = compiled["propDeclarations"].as_array().into_iter().flatten();
        let own_style = declared.clone().any(|d| d["name"] == "style");
        for declaration in declared.chain((!own_style).then_some(&style)) {
            let Some(name) = declaration["name"].as_str() else { continue };
            if declaration["type"] == "slot" {
                lists.insert(name.to_owned(), json!(declaration["multiple"] == true));
            }
            if let Some(value) = props.get(name).and_then(|value| self.prop(declaration, value)) {
                given.insert(name.to_owned(), value);
            }
        }
        let tokens: Vec<String> = compiled["tokens"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|token| {
            let bound = &component["bindings"]["tokens"][token];
            match (bound.as_str(), bound["value"].as_str()) {
                (Some(id), _) => format!("var({id})"),
                (_, Some(value)) => value.to_owned(),
                _ => format!("var({token})"),
            }
        }).collect();
        let imports: Vec<&Value> = compiled["imports"].as_array().into_iter().flatten().map(|i| &i["componentId"]).collect();
        let request = json!({
            "code": code, "component": id, "imports": imports, "tokens": tokens, "props": given, "slots": lists,
            "instance": if scope.path.is_empty() { scope.seed.to_owned() } else { format!("{}.{}", scope.seed, scope.path) },
            "seed": self.data["fileId"].as_str().unwrap_or_default(), "now": 1_735_689_600_000_i64,
        });
        if self.interpreter.is_none() {
            self.interpreter = Some(Interpreter::new()?);
        }
        let drawn = self.interpreter.as_mut().ok_or("no interpreter")?.draw(&request)?;
        self.drawn_children(drawn.as_array().ok_or("drew nothing")?, "$root", "", scope, Some(outer), place)
    }

    /// A prop as the component's code reads it. `None` leaves it to the component's default.
    fn prop(&mut self, declaration: &Value, value: &Value) -> Option<Value> {
        if declaration["type"] != "value" {
            return Some(value.clone());
        }
        let control = &declaration["control"];
        let mut one = |value: &Value| -> Option<Value> {
            if value.get("$color").is_some() {
                return self.source_color(&value["$color"]).map(Value::String);
            }
            if value.get("$image").is_some() {
                return self.picture_address(value["$image"].as_str()?).map(Value::String);
            }
            match control["type"].as_str() {
                Some("string" | "color" | "image") => value.is_string(),
                Some("number") => value.is_number(),
                Some("boolean") => value.is_boolean(),
                Some("enum") => value.is_string() || value.is_number() || value.is_boolean(),
                _ => true,
            }.then(|| value.clone())
        };
        match value {
            Value::Array(list) if control["multiple"] == true => list.iter().map(one).collect::<Option<Vec<_>>>().map(Value::Array),
            value => one(value),
        }
    }

    /// A color as Paper writes it in component code, naming tokens by their id.
    fn source_color(&self, color: &Value) -> Option<String> {
        match color.as_str() {
            Some(token) => Some(format!("var({token})")),
            None if color["type"] == "alpha" => {
                let alpha = match color["alpha"].as_str() {
                    Some(token) => format!("var({token})"),
                    None => format!("{}%", color["alpha"].as_f64()? * 100.0),
                };
                Some(format!("color-mix(in oklab, {} {alpha}, transparent)", self.source_color(&color["base"])?))
            }
            None => self.color(color),
        }
    }

    /// `outer` is set for the outermost layers of an instance. `within` is the id of the layer
    /// that holds these, and `slot` marks text that came through a slot.
    fn drawn_children(&mut self, children: &[Value], within: &str, slot: &str, scope: &Scope<'_>, outer: Option<&Outer<'_>>, place: Place<'_>) -> Result<(), String> {
        let (mut texts, mut slots) = (0, 0);
        for child in children {
            self.drawn += 1;
            if self.drawn > MAX_DRAWN || place.depth > MAX_DEPTH {
                return Err("draws too much".into());
            }
            match child["type"].as_str() {
                Some("text") => {
                    let id = if within == "$root" { format!("{slot}text-{texts}") } else { format!("{within}.{slot}text-{texts}") };
                    texts += 1;
                    let mut edits = vec![scope.edit(&scope.path(&id))];
                    edits.extend(outer.iter().flat_map(|o| o.edits.iter().copied()));
                    let mut styles = place.text.clone();
                    styles.set("display", "inline-block");
                    self.letters("span", "", styles, std::slice::from_ref(child), &edits, place.holder);
                }
                Some("slot") => {
                    let slot = format!("{slot}S{slots}-");
                    slots += 1;
                    self.drawn_children(child["children"].as_array().map_or(&[], Vec::as_slice), within, &slot, scope, outer, place)?;
                }
                Some("layer") => {
                    let id = child["id"].as_str().and_then(|id| self.data["nodes"].as_object()?.get_key_value(id)).map(|(id, _)| id.as_str());
                    if let Some(id) = id {
                        self.node(id, Parent::Layer(place.holder), place.depth + 1)?;
                    }
                }
                Some("instance") => self.nested(child, scope, outer, place)?,
                Some("host") => self.element(child, scope, outer, place)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// An instance drawn by another component.
    fn nested(&mut self, drawn: &Value, scope: &Scope<'_>, outer: Option<&Outer<'_>>, place: Place<'_>) -> Result<(), String> {
        let path = scope.path(drawn["id"].as_str().unwrap_or_default());
        let component = drawn["component"].as_str().unwrap_or_default();
        let own = [scope.edit(&path), scope.edit(&format!("{path}.$root"))];
        let mut props = drawn["props"].as_object().cloned().unwrap_or_default();
        if let Some(name) = component.strip_prefix("Shader").filter(|_| self.data["components"][component].is_null()) {
            let mut styles = Styles::default();
            styles.set("box-sizing", "border-box");
            self.css(&props.remove("style").unwrap_or_default(), &mut styles);
            if let Some(color) = place.text.get("color") && styles.get("color").is_none() {
                styles.set("color", color);
            }
            let mut edits = own.to_vec();
            edits.extend(outer.iter().flat_map(|o| o.edits.iter().copied()));
            if let Some(placed) = outer.and_then(|o| o.styles) {
                styles.merge(placed);
            }
            if styles.iter().all(|(key, _)| !matches!(key, "background" | "background-color" | "background-image")) && let Some(color) = crate::shader::back(name) {
                styles.set("background-color", color);
            }
            for edit in &edits {
                self.restyle(edit, false, &mut styles);
                for (key, value) in edit["props"].as_object().into_iter().flatten() {
                    props.insert(key.clone(), value.clone());
                }
            }
            place.holder.settle(&mut styles);
            let label = self.label(drawn, outer, &edits).unwrap_or_else(|| spaced(name));
            let mut params = self.shader_params(name, &props);
            for edit in &edits {
                self.shader_colors(&edit["propMeta"], &mut params);
            }
            self.shader(name, &label, params, &styles);
            return Ok(());
        }
        // What the component is given: its layers, unless a named prop holds some.
        let children = drawn["children"].as_array().map_or(&[][..], Vec::as_slice);
        match children {
            [] if drawn["emptied"] == true => {
                props.insert("children".into(), Value::Null);
            }
            [] => {}
            [text] if text["type"] == "text" => {
                props.insert("children".into(), text["value"].clone());
            }
            layers => {
                props.insert("children".into(), json!({"$layers": layers}));
            }
        }
        for value in props.values_mut() {
            if holds_layers(value) {
                *value = json!({"$layers": if value.is_array() { value.take() } else { json!([value.take()]) }});
            }
        }
        for edit in own {
            for (key, value) in edit["ref"]["props"].as_object().into_iter().flatten() {
                match value {
                    Value::Null => props.remove(key),
                    value => props.insert(key.clone(), value.clone()),
                };
            }
        }
        let mut edits = own.to_vec();
        edits.extend(outer.iter().flat_map(|o| o.edits.iter().copied()));
        let name = self.label(drawn, outer, &edits).or_else(|| self.data["components"][component]["name"].as_str().map(str::to_owned));
        let outer = Outer { name, styles: outer.and_then(|o| o.styles), edits };
        let scope = Scope { path: &path, ..*scope };
        self.render(component, &props, &scope, &outer, Place { depth: place.depth + 1, ..place })
    }

    fn label(&self, drawn: &Value, outer: Option<&Outer<'_>>, edits: &[&Value]) -> Option<String> {
        edits.iter().rev().find_map(|e| e["label"].as_str()).map(str::to_owned)
            .or_else(|| outer.and_then(|o| o.name.clone()))
            .or_else(|| drawn["label"].as_str().map(str::to_owned))
    }

    fn element(&mut self, drawn: &Value, scope: &Scope<'_>, outer: Option<&Outer<'_>>, place: Place<'_>) -> Result<(), String> {
        let tag = drawn["tag"].as_str().filter(|t| tag_allowed(t)).ok_or("uses a tag Sheet doesn't draw")?.to_ascii_lowercase();
        let id = drawn["id"].as_str().unwrap_or_default();
        let children = drawn["children"].as_array().map_or(&[][..], Vec::as_slice);
        let props = drawn["props"].as_object();
        let mut edits = vec![scope.edit(&scope.path(id))];
        edits.extend(outer.iter().flat_map(|o| o.edits.iter().copied()));

        let mut styles = Styles::default();
        styles.set("box-sizing", "border-box");
        reset(&tag, &mut styles);
        let (html_size, mut own) = (["width", "height"], Styles::default());
        self.css(&drawn["props"]["style"], &mut own);
        emphasis(&tag, &mut own);
        if own.get("display").is_none() {
            if inline_tag(&tag) || tag == "svg" {
                own.set("display", "inline-block");
            } else if tag == "img" {
                own.set("display", "block");
            }
        }
        if tag == "button" && own.get("text-align").is_none() {
            own.set("text-align", "center");
        }
        if props.is_some_and(|p| p.get("hidden").is_some_and(|h| *h == true || h.is_string())) {
            own.set("display", "none");
        }
        if let Some(placed) = outer.and_then(|o| o.styles) {
            own.merge(placed);
        }

        if tag == "svg" {
            self.drawings += 1;
        }
        let mut attrs = self.label(drawn, outer, &edits).map(|name| format!(" data-name=\"{}\"", escape(&name))).unwrap_or_default();
        for (key, value) in props.into_iter().flatten() {
            if matches!(key.as_str(), "style" | "id" | "className" | "class" | "data-name" | "hidden" | "children" | "dangerouslySetInnerHTML") {
                continue;
            }
            let value = match value {
                Value::String(text) => self.bound(text),
                Value::Number(n) => n.to_string(),
                Value::Bool(true) => String::new(),
                _ => continue,
            };
            if tag == "svg" && html_size.contains(&key.as_str()) && own.get(key).is_none() && let Ok(size) = value.trim_end_matches("px").parse::<f64>() {
                own.set(key, format!("{size}px"));
            }
            if let Some(key) = svg_name(key) {
                let value = if tag == "svg" { self.svg_reference(&key, &value) } else { value };
                attrs.push_str(&format!(" {key}=\"{}\"", escape(&value)));
            }
        }

        if tag == "svg" {
            if own.get("color").is_none() && let Some(color) = place.text.get("color") {
                own.set("color", color);
            }
            styles.merge(&own);
            for edit in &edits {
                self.restyle(edit, false, &mut styles);
            }
            self.svg_references(&mut styles);
            place.holder.settle(&mut styles);
            self.html.push_str(&format!("<svg{attrs}{}>", styles.attribute()));
            self.shapes(children, scope)?;
            self.html.push_str("</svg>");
            return Ok(());
        }

        let mut text = place.text.clone();
        hand_down(&own, &mut text);
        // One line of text, or text with formatted parts, is a text layer of its own.
        let split = !scope.edit(&scope.path(&format!("{id}.text-0"))).is_null();
        if !split && is_text(&tag, &own, children) {
            if own.get("text-decoration-line").is_some() {
                styles.remove("text-decoration");
            }
            let mut all = text;
            all.merge(&own);
            styles.merge(&all);
            self.letters(&tag, &attrs, styles, children, &edits, place.holder);
            return Ok(());
        }

        // The layers inside inherit what the edits leave.
        let mut edited = own.clone();
        for edit in &edits {
            self.restyle(edit, false, &mut edited);
        }
        let mut text = place.text.clone();
        hand_down(&edited, &mut text);
        for (key, value) in own.iter() {
            // Text inside has its styles written on it; `currentcolor` needs one here as well.
            if !inherited(key) || matches!(key, "overflow-wrap" | "text-align") || key == "color" && own.iter().any(|(_, v)| v.to_ascii_lowercase().contains("currentcolor")) {
                styles.set(key, value);
            }
        }
        for edit in &edits {
            self.restyle(edit, false, &mut styles);
        }
        if tag == "img" && let Some((url, fit)) = edits.iter().rev().find_map(|edit| self.picture(edit)) {
            attrs = attrs.split(" src=\"").next().unwrap_or_default().to_owned() + &format!(" src=\"{}\"", escape(&url));
            styles.set("object-fit", fit);
            styles.clear("background");
        }
        if styles.get("position").is_none() && children.iter().any(|c| c["props"]["style"]["position"] == "absolute") {
            styles.set("position", "relative");
        }
        place.holder.settle(&mut styles);
        let holder = Holder::of(&styles);
        self.html.push_str(&format!("<{tag}{attrs}{}>", styles.attribute()));
        if matches!(tag.as_str(), "img" | "input" | "br" | "hr") {
            return Ok(());
        }
        self.drawn_children(children, id, "", scope, None, Place { text: &text, holder, depth: place.depth + 1 })?;
        self.html.push_str(&format!("</{tag}>"));
        Ok(())
    }

    /// A text layer, with the text an edit gives it when there is one.
    fn letters(&mut self, tag: &str, attrs: &str, mut styles: Styles, content: &[Value], edits: &[&Value], holder: Holder) {
        for edit in edits {
            self.restyle(edit, true, &mut styles);
        }
        styles.text_defaults();
        self.upright(&mut styles);
        holder.settle(&mut styles);
        let edited = edits.iter().rev().find(|e| e["b"].is_object());
        if edited.is_some() {
            styles.set("white-space", "pre-wrap");
        }
        self.html.push_str(&format!("<{tag}{attrs}{}>", styles.attribute()));
        match edited {
            Some(edit) => {
                let kept = styles.get("white-space").is_some_and(|w| w.starts_with("pre"));
                self.text(edit, kept);
            }
            None => self.runs(content),
        }
        self.html.push_str(&format!("</{tag}>"));
    }

    /// Text with its formatted parts.
    fn runs(&mut self, content: &[Value]) {
        for part in content {
            if let Some(text) = part["value"].as_str() {
                self.html.push_str(&escape(text));
            } else if part["tag"] == "br" {
                self.html.push_str("<br>");
            } else {
                let mut styles = Styles::default();
                self.css(&part["props"]["style"], &mut styles);
                emphasis(part["tag"].as_str().unwrap_or_default(), &mut styles);
                if styles.get("display") == Some("inline-block") {
                    styles.remove("display");
                }
                self.keep_upright(&mut styles);
                self.html.push_str(&format!("<span{}>", styles.attribute()));
                self.runs(part["children"].as_array().map_or(&[], Vec::as_slice));
                self.html.push_str("</span>");
            }
        }
    }

    /// The parts of a graphic, as SVG spells them.
    fn shapes(&mut self, parts: &[Value], scope: &Scope<'_>) -> Result<(), String> {
        for part in parts {
            if let Some(text) = part["value"].as_str() {
                self.html.push_str(&escape(text));
                continue;
            }
            let children = part["children"].as_array().map_or(&[][..], Vec::as_slice);
            let Some(tag) = part["tag"].as_str().filter(|t| tag_allowed(t)) else {
                self.shapes(children, scope)?;
                continue;
            };
            let edit = scope.edit(&scope.path(part["id"].as_str().unwrap_or_default()));
            let mut styles = Styles::default();
            self.css(&part["props"]["style"], &mut styles);
            self.restyle(edit, false, &mut styles);
            self.svg_references(&mut styles);
            let mut attrs = String::new();
            let painted = self.svg_paint(&edit["styleMeta"]);
            let own = part["props"].as_object().into_iter().flatten();
            for (key, value) in own.filter(|(key, _)| *key != "style").chain(edit["props"].as_object().into_iter().flatten()) {
                let value = match value {
                    Value::String(text) => self.bound(text),
                    Value::Number(n) => n.to_string(),
                    _ => continue,
                };
                if let Some(key) = svg_name(key).filter(|key| !painted.contains(&format!(" {key}=\""))) {
                    attrs.push_str(&format!(" {key}=\"{}\"", escape(&self.svg_reference(&key, &value))));
                }
            }
            self.html.push_str(&format!("<{tag}{attrs}{painted}{}>", styles.attribute()));
            self.shapes(children, scope)?;
            self.html.push_str(&format!("</{tag}>"));
        }
        Ok(())
    }

    /// An edit's styles on top of the ones a layer already has. `null` takes one away.
    fn restyle(&mut self, edit: &Value, text_layer: bool, styles: &mut Styles) {
        for (key, value) in edit["styles"].as_object().into_iter().flatten() {
            let key = kebab(key);
            styles.clear(&key);
            // One side taken away from a value set for all of them.
            if value.is_null() && ["padding", "margin", "border-radius"].iter().any(|all| key.starts_with(all) && key != *all && styles.get(all).is_some()) {
                styles.set(&key, "0px");
            }
        }
        self.own_styles(edit, styles);
        let meta = &edit["styleMeta"];
        for (key, _) in meta.as_object().into_iter().flatten() {
            let old: &[&str] = match key.as_str() {
                "fill" if text_layer => &["color", "background", "-webkit-text-fill-color"],
                "fill" => &["background"],
                "borders" => &["border-width", "border-style", "border-color", "border-top", "border-right", "border-bottom", "border-left", "border"],
                "outline" => &["outline"],
                "innerShadow" | "outerShadow" => &["box-shadow", "text-shadow"],
                "filter" => &["filter"],
                "backdropFilter" => &["backdrop-filter"],
                "textDecoration" => &["text-decoration", "text-underline-offset"],
                "textStroke" => &["-webkit-text-stroke", "paint-order"],
                _ => &[],
            };
            let round: Vec<_> = styles.iter().filter(|(k, _)| k.ends_with("radius")).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
            old.iter().for_each(|key| styles.clear(key));
            round.into_iter().for_each(|(k, v)| styles.set(&k, v));
        }
        self.meta(meta, text_layer, styles);
        if edit["isVisible"] == false {
            styles.set("display", "none");
        } else if edit["isVisible"] == true && styles.get("display") == Some("none") {
            styles.remove("display");
        }
    }

    /// React styles as CSS.
    fn css(&mut self, style: &Value, out: &mut Styles) {
        for (key, value) in style.as_object().into_iter().flatten() {
            let key = if key.starts_with("--") { key.clone() } else { kebab(key) };
            if !key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
                continue;
            }
            let value = match value {
                Value::Number(n) => number(&key, n.as_f64().unwrap_or_default()),
                Value::String(text) if safe(text) && !text.is_empty() => self.bound(text),
                _ => continue,
            };
            if inherited(&key) && (matches!(value.as_str(), "inherit" | "unset") || key == "color" && value.eq_ignore_ascii_case("currentcolor")) {
                continue;
            }
            let value = if key == "font-family" && !value.contains(['"', '\'', ',', '(']) { format!("'{value}', system-ui") } else { value };
            out.set(&key, value);
        }
    }

    /// Component code names tokens as variables, by name or id; this points them at the pasted
    /// names.
    pub(crate) fn bound(&self, value: &str) -> String {
        let mut out = String::new();
        let mut rest = value;
        while let Some((before, after)) = rest.split_once("var(") {
            let end = after.find([',', ')']).unwrap_or(after.len());
            let name = after[..end].trim();
            out.push_str(before);
            match self.tokens.get(name).or_else(|| self.tokens.get(self.token_id(name)?)) {
                Some(token) => {
                    out.push_str(token.trim_end_matches(')'));
                }
                None => out.push_str(&format!("var({name}")),
            }
            rest = &after[end..];
        }
        out + rest
    }

    /// The id of the token with this CSS name.
    pub(crate) fn token_id(&self, name: &str) -> Option<&'a str> {
        let name = name.strip_prefix("--")?;
        self.data["tokens"].as_object()?.iter()
            .find(|(_, token)| token["name"].as_str().is_some_and(|n| n.trim_start_matches("--").eq_ignore_ascii_case(name)))
            .map(|(id, _)| id.as_str())
    }
}

fn holds_layers(value: &Value) -> bool {
    match value {
        Value::Array(list) => list.iter().any(holds_layers),
        value => value.is_object() && matches!(value["type"].as_str(), Some("host" | "instance" | "slot" | "layer")),
    }
}

/// `MeshGradient` as `Mesh Gradient`.
pub(crate) fn spaced(name: &str) -> String {
    kebab(name).split('-').filter_map(|w| {
        let mut letters = w.chars();
        Some(letters.next()?.to_uppercase().to_string() + letters.as_str())
    }).collect::<Vec<_>>().join(" ")
}

/// What a tag looks like by itself.
fn emphasis(tag: &str, styles: &mut Styles) {
    let (key, value) = match tag {
        "strong" | "b" => ("font-weight", "bold"),
        "em" | "i" => ("font-style", "italic"),
        "u" => ("text-decoration", "underline"),
        "s" | "strike" => ("text-decoration", "line-through"),
        _ => return,
    };
    if styles.get(key).is_none() && styles.iter().all(|(k, _)| k != "text-decoration-line") {
        styles.set(key, value);
    }
}

/// Text styles for what's inside a layer with `own` styles. Lengths in `em` stay the size they
/// had where they were set.
fn hand_down(own: &Styles, text: &mut Styles) {
    if own.get("font-size").is_some_and(|size| text.get("font-size") != Some(size)) {
        let size = text.get("font-size").map_or(Some(16.0), |s| s.strip_suffix("px")?.parse::<f64>().ok());
        if let Some(size) = size {
            for key in ["line-height", "letter-spacing", "word-spacing", "text-indent"] {
                let value = text.get(key).and_then(|v| match (v.strip_suffix("em"), v.strip_suffix('%')) {
                    (Some(em), _) => em.parse::<f64>().ok(),
                    (_, Some(percent)) if key == "line-height" => percent.parse::<f64>().ok().map(|p| p / 100.0),
                    _ => None,
                });
                if let Some(times) = value {
                    text.set(key, format!("{}px", (times * size * 1000.0).round() / 1000.0));
                }
            }
        }
    }
    for (key, value) in own.iter().filter(|(key, _)| inherited(key)) {
        text.set(key, value);
    }
}

/// Whether an element is one piece of text: a line, or text with formatted parts.
fn is_text(tag: &str, styles: &Styles, children: &[Value]) -> bool {
    if let [only] = children && only["type"] == "text" {
        return true;
    }
    let flows = styles.get("display").is_none_or(|d| matches!(d, "block" | "inline" | "inline-block" | "list-item" | "flow-root"));
    let parts = children.iter().filter(|c| c["value"].as_str().is_none_or(|t| !t.trim().is_empty())).count();
    flows && parts > 1 && !matches!(tag, "img" | "input" | "textarea" | "select" | "table" | "tr" | "tbody" | "thead" | "td" | "th")
        && children.iter().all(is_run) && children.iter().any(has_letters)
}

fn is_run(part: &Value) -> bool {
    if part["type"] == "text" || part["tag"] == "br" {
        return true;
    }
    let tag = part["tag"].as_str().unwrap_or_default();
    let style = &part["props"]["style"];
    let inline = style["display"].as_str().map_or(inline_tag(tag), |d| matches!(d, "inline" | "inline-block" | "inline-flex" | "inline-grid"));
    part["type"] == "host" && inline && !matches!(tag, "button" | "input" | "object" | "select" | "textarea")
        && part["children"].as_array().is_some_and(|c| c.iter().all(is_run))
}

fn has_letters(part: &Value) -> bool {
    part["value"].as_str().is_some_and(|t| !t.is_empty()) || part["tag"] == "br" || part["children"].as_array().is_some_and(|c| c.iter().any(has_letters))
}
