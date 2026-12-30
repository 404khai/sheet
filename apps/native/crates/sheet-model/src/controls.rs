//! What a press, a hover or typing does to controls that have no interactions of their own.
//!
//! Sheet runs no component code, so a kit's combobox or tabs say what they are the way the web
//! does: `role`, `data-state`, and `aria-controls` naming what they open. This reads those and
//! answers with changes to a playing document. `interaction_runtime.js` does the same in a browser.

use crate::{Document, ElementNode, Index, Node, NodeId};

/// Standard form markup shared by the canvas, captures and native phone projects.
/// A custom kit switch is still a styled tree with its own thumb and states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Switch,
    Checkbox,
    Radio,
    Range,
}

impl Input {
    pub fn of(tag: &str, attrs: &crate::Props) -> Option<Self> {
        if tag != "input" { return None; }
        match attrs.get("type")?.as_str() {
            "checkbox" if attrs.contains_key("switch") || attrs.get("role").is_some_and(|s| s == "switch") => Some(Self::Switch),
            "checkbox" => Some(Self::Checkbox),
            "radio" => Some(Self::Radio),
            "range" => Some(Self::Range),
            _ => None,
        }
    }

    pub fn size(self) -> [f32; 2] {
        match self {
            Self::Switch => [51., 31.],
            Self::Radio | Self::Checkbox => [20., 20.],
            Self::Range => [150., 32.],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeInput {
    pub min: f64,
    pub max: f64,
    pub step: Option<f64>,
    pub value: f64,
}

impl RangeInput {
    pub fn from_attributes(attrs: &crate::Props) -> Self {
        let number = |name: &str| attrs.get(name)?.trim().parse::<f64>().ok().filter(|v| v.is_finite() && v.abs() <= 1e12);
        let min = number("min").unwrap_or(0.);
        let max = number("max").unwrap_or(100.).max(min);
        let step = if attrs.get("step").is_some_and(|s| s.eq_ignore_ascii_case("any")) { None }
            else { Some(number("step").filter(|v| *v >= 1e-12).unwrap_or(1.)) };
        let mut range = Self { min, max, step, value: min };
        range.value = range.snap(number("value").unwrap_or((min + max) / 2.));
        range
    }

    pub fn snap(self, value: f64) -> f64 {
        if !value.is_finite() { return self.value; }
        let value = value.clamp(self.min, self.max);
        let Some(step) = self.step else { return value };
        // The last legal tick can be below max. Allow roundoff at decimal ticks.
        let ticks = ((self.max - self.min) / step + 1e-9).floor();
        let n = (((value - self.min) / step + 1e-9).round()).min(ticks);
        (self.min + n * step).clamp(self.min, self.max)
    }

    pub fn fraction(self) -> f32 {
        if self.max == self.min { 0. } else { ((self.value - self.min) / (self.max - self.min)) as f32 }
    }

    pub fn at(self, fraction: f32) -> f64 {
        self.snap(self.min + f64::from(fraction.clamp(0., 1.)) * (self.max - self.min))
    }
}

/// One thing a playing control changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Attribute { id: NodeId, name: String, value: Option<String> },
    Text { id: NodeId, text: String },
    /// `target` just opened and belongs beside `trigger`.
    Place { trigger: NodeId, target: NodeId },
}

fn attr<'a>(e: &'a ElementNode, name: &str) -> &'a str {
    e.attributes.get(name).map_or("", String::as_str)
}

fn other(state: &str) -> Option<(&'static str, &'static str)> {
    [("open", "closed"), ("checked", "unchecked"), ("on", "off"), ("active", "inactive")]
        .into_iter().find(|(on, off)| *on == state || *off == state)
}

/// Custom controls can describe their state entirely with ARIA. Native
/// inputs already have a checked property and their own activation path.
fn aria_state(e: &ElementNode) -> Option<&'static str> {
    if e.tag == "input" { return None; }
    let name = match attr(e, "role") {
        "switch" | "checkbox" | "radio" | "menuitemcheckbox" | "menuitemradio" => "aria-checked",
        "tab" | "option" => "aria-selected",
        _ => "aria-pressed",
    };
    matches!(attr(e, name), "true" | "false" | "mixed").then_some(name)
}

fn stateful(e: &ElementNode) -> bool {
    other(attr(e, "data-state")).is_some() || aria_state(e).is_some()
}

fn on(e: &ElementNode) -> bool {
    if let Some((yes, _)) = other(attr(e, "data-state")) { return yes == attr(e, "data-state"); }
    aria_state(e).is_some_and(|name| attr(e, name) == "true")
}

/// Whether `e` is an ARIA-only state control (not backed by a recognized kit `data-state` pair or non-empty `aria-controls`).
pub fn is_inferred_aria_control(e: &ElementNode) -> bool {
    attr(e, "aria-controls").is_empty() && other(attr(e, "data-state")).is_none() && aria_state(e).is_some()
}

/// Whether a press on `e` does something without an authored interaction.
pub fn is_control(e: &ElementNode) -> bool {
    !attr(e, "aria-controls").is_empty()
        || (stateful(e)
            && (matches!(attr(e, "role"), "checkbox" | "switch" | "radio" | "option" | "tab" | "menuitemcheckbox" | "menuitemradio") || e.attributes.contains_key("aria-pressed")))
}

/// Whether `e` floats over the design and closes when the pointer goes elsewhere.
fn floats(e: &ElementNode) -> bool {
    e.attributes.contains_key("data-side") && e.styles.get("position").is_some_and(|p| p.starts_with("absolute"))
}

/// Whether what a control opens is closed, or on its way out.
fn shut(e: &ElementNode) -> bool {
    e.attributes.contains_key("hidden") || attr(e, "data-state") == "closed"
}

pub struct Controls<'a> {
    doc: &'a Document,
    index: std::sync::Arc<Index>,
    frame: &'a str,
    out: Vec<Change>,
}

impl<'a> Controls<'a> {
    pub fn new(doc: &'a Document, frame: &'a str) -> Self {
        Self { doc, index: doc.index(), frame, out: Vec::new() }
    }

    fn chain(&self, from: Option<&str>) -> Vec<&'a ElementNode> {
        let mut out = Vec::new();
        let mut at = from;
        while let Some(node) = at.and_then(|id| self.doc.nodes.get(id)) {
            out.extend(node.as_element());
            if node.id() == self.frame { return out; }
            at = node.parent_id();
        }
        Vec::new()
    }

    /// The elements in `root`, itself first, in document order.
    fn inside(&self, root: &str) -> Vec<&'a ElementNode> {
        std::iter::once(root.to_owned()).chain(self.doc.descendants(&self.index, root))
            .filter_map(|id| self.doc.element(&id)).collect()
    }

    /// What `trigger` opens: the nearest element so named, since a copied layer keeps its names.
    fn target(&self, trigger: &ElementNode) -> Option<&'a ElementNode> {
        let name = attr(trigger, "aria-controls");
        if name.is_empty() { return None; }
        self.chain(Some(&trigger.id)).into_iter().skip(1)
            .find_map(|around| self.inside(&around.id).into_iter().find(|e| attr(e, "id") == name))
    }

    /// The controls that open and close `target`.
    fn triggers(&self, target: &ElementNode) -> Vec<&'a ElementNode> {
        let name = attr(target, "id");
        if name.is_empty() { return Vec::new(); }
        self.inside(self.frame).into_iter()
            .filter(|e| e.attributes.contains_key("aria-expanded") && attr(e, "aria-controls") == name && self.target(e).is_some_and(|t| t.id == target.id))
            .collect()
    }

    fn set(&mut self, id: &str, name: &str, value: Option<String>) {
        self.out.push(Change::Attribute { id: id.into(), name: name.into(), value });
    }

    /// Turns `e` on or off, with the parts that show its state, such as a switch's thumb.
    fn turn(&mut self, e: &ElementNode, to: bool) {
        let Some(pair) = other(attr(e, "data-state")) else {
            if let Some(name) = aria_state(e) { self.set(&e.id, name, Some(to.to_string())); }
            if e.attributes.contains_key("aria-expanded") { self.set(&e.id, "aria-expanded", Some(to.to_string())); }
            return;
        };
        let mut stack = vec![e.id.clone()];
        while let Some(id) = stack.pop() {
            let Some(part) = self.doc.element(&id) else { continue };
            if part.id != e.id && is_control(part) { continue; }
            if other(attr(part, "data-state")) == Some(pair) {
                self.set(&id, "data-state", Some(if to { pair.0 } else { pair.1 }.into()));
                for name in ["aria-checked", "aria-pressed", "aria-selected", "aria-expanded"] {
                    if part.attributes.contains_key(name) { self.set(&id, name, Some(to.to_string())); }
                }
            }
            if pair.0 != "open" { stack.extend(self.index.children(&id).iter().cloned()); }
        }
    }

    fn open(&mut self, target: &ElementNode, to: bool) {
        self.set(&target.id, "hidden", (!to).then(String::new));
        // What it closes with is the look of its closed state.
        if other(attr(target, "data-state")).is_some_and(|(on, _)| on == "open") {
            self.set(&target.id, "data-state", Some(if to { "open" } else { "closed" }.into()));
        }
        let panel = !target.attributes.contains_key("data-side");
        for trigger in self.triggers(target) {
            self.turn(trigger, to);
            if to && !panel { self.out.push(Change::Place { trigger: trigger.id.clone(), target: target.id.clone() }); }
            // An accordion's item and heading show the state too.
            if panel {
                let around = self.chain(Some(&target.id));
                for part in self.chain(Some(&trigger.id)).into_iter().skip(1) {
                    if other(attr(part, "data-state")).is_some_and(|(on, _)| on == "open") { self.turn(part, to); }
                    if around.iter().any(|e| e.id == part.id) { break; }
                }
            }
        }
        // A search starts over the next time.
        if !to {
            let inside = self.inside(&target.id);
            if let Some(input) = inside.iter().find(|e| e.attributes.contains_key("cmdk-input") && !attr(e, "value").is_empty()) {
                self.set(&input.id, "value", None);
                for e in inside.iter().filter(|e| listed(e) && e.attributes.contains_key("hidden")) { self.set(&e.id, "hidden", None); }
            }
        }
    }

    fn text(&self, root: &str) -> Vec<(NodeId, String)> {
        let mut out = Vec::new();
        for id in self.index.children(root) {
            match self.doc.nodes.get(id) {
                Some(Node::Text(t)) if !t.text.trim().is_empty() => out.push((id.clone(), t.text.clone())),
                Some(Node::Element(e)) if e.tag != "svg" && !e.attributes.contains_key("hidden") => out.extend(self.text(id)),
                _ => {}
            }
        }
        out
    }

    /// Shows `option` as what `trigger` holds.
    fn pick(&mut self, trigger: &ElementNode, option: &str) {
        if attr(trigger, "role") != "combobox" { return; }
        let label = self.text(option).into_iter().map(|(_, t)| t).collect::<String>().trim().to_owned();
        if trigger.tag == "input" {
            self.set(&trigger.id, "value", Some(label));
        } else if let Some((id, _)) = self.text(&trigger.id).into_iter().next() {
            self.out.push(Change::Text { id, text: label });
        }
        for e in self.inside(&trigger.id) {
            if e.attributes.contains_key("data-placeholder") { self.set(&e.id, "data-placeholder", None); }
        }
    }

    /// The changes a press on `hit` makes, or one on nothing.
    pub fn press(mut self, hit: Option<&str>) -> Vec<Change> {
        let chain = self.chain(hit);
        if chain.iter().any(|e| ["disabled", "inert"].iter().any(|name| e.attributes.contains_key(*name))
            || attr(e, "data-disabled") == "true" || attr(e, "aria-disabled") == "true") {
            return Vec::new();
        }
        for (i, &e) in chain.iter().enumerate() {
            let around = &chain[i + 1..];
            let near = |test: &dyn Fn(&ElementNode) -> bool| around.iter().copied().find(|e| test(e));
            let stateful = stateful(e);
            let role = attr(e, "role");
            match role {
                "checkbox" | "switch" | "menuitemcheckbox" if stateful => self.turn(e, !on(e)),
                "radio" | "menuitemradio" if stateful => {
                    let group = near(&|e| matches!(attr(e, "role"), "radiogroup" | "group"))
                        .or_else(|| (role == "menuitemradio").then(|| near(&|e| attr(e, "role") == "menu")).flatten())
                        .map_or(e.id.clone(), |g| g.id.clone());
                    for item in self.inside(&group).into_iter().filter(|x| attr(x, "role") == role) { self.turn(item, item.id == e.id); }
                }
                "tab" if is_control(e) => {
                    let list = near(&|e| attr(e, "role") == "tablist").map_or(e.id.clone(), |l| l.id.clone());
                    for tab in self.inside(&list).into_iter().filter(|x| attr(x, "role") == "tab") {
                        self.turn(tab, tab.id == e.id);
                        if let Some(panel) = self.target(tab) { self.set(&panel.id, "hidden", (tab.id != e.id).then(String::new)); }
                    }
                }
                "option" => {
                    if stateful && let Some(list) = near(&|e| attr(e, "role") == "listbox") {
                        if attr(list, "aria-multiselectable") == "true" {
                            self.turn(e, !on(e));
                        } else {
                            for item in self.inside(&list.id).into_iter().filter(|x| attr(x, "role") == "option") { self.turn(item, item.id == e.id); }
                        }
                    }
                    if let Some(popup) = near(&|e| e.attributes.contains_key("data-side")) {
                        for trigger in self.triggers(popup) { self.pick(trigger, &e.id); }
                    }
                }
                "menuitem" => if let Some(sub) = self.target(e) { self.open(sub, true) },
                _ if stateful && e.attributes.contains_key("aria-pressed") => {
                    let to = !on(e);
                    if to && let Some(group) = near(&|e| e.attributes.contains_key("data-type")).filter(|g| attr(g, "data-type") == "single") {
                        for item in self.inside(&group.id).into_iter().filter(|x| x.id != e.id && x.attributes.contains_key("aria-pressed")) { self.turn(item, false); }
                    }
                    self.turn(e, to);
                }
                _ => {
                    let Some(target) = self.target(e) else { continue };
                    let to = shut(target);
                    if to && !target.attributes.contains_key("data-side")
                        && let Some(group) = near(&|e| e.attributes.contains_key("data-type")).filter(|g| attr(g, "data-type") == "single")
                    {
                        let rest: Vec<_> = self.inside(&group.id).into_iter().filter(|x| x.id != e.id && x.attributes.contains_key("aria-expanded") && on(x))
                            .filter_map(|x| self.target(x)).filter(|t| !t.attributes.contains_key("data-side")).collect();
                        for panel in rest { self.open(panel, false); }
                    }
                    self.open(target, to);
                }
            }
            // Picking something from a list or menu closes it, and a menu's submenus with it.
            if role == "option" || (role.starts_with("menuitem") && self.target(e).is_none()) {
                let popups: Vec<_> = around.iter().copied().take_while(|e| attr(e, "aria-modal") != "true")
                    .filter(|e| e.attributes.contains_key("data-side") && !self.triggers(e).is_empty()).collect();
                for popup in popups { self.open(popup, false); }
            }
            break;
        }
        self.dismiss(&chain);
        self.out
    }

    /// Closes what floats when neither it nor its control is in `chain`.
    fn dismiss(&mut self, chain: &[&ElementNode]) {
        for popup in self.inside(self.frame) {
            if floats(popup) && !shut(popup) && !chain.iter().any(|e| e.id == popup.id) {
                let triggers = self.triggers(popup);
                if !triggers.is_empty() && !triggers.iter().any(|t| chain.iter().any(|e| e.id == t.id)) { self.open(popup, false); }
            }
        }
    }

    /// Tooltips, hover cards and submenus, as (control, what it opens).
    pub fn hovers(&self) -> Vec<(NodeId, NodeId)> {
        self.inside(self.frame).into_iter().filter(|e| e.attributes.contains_key("aria-expanded")).filter_map(|e| {
            let target = self.target(e)?;
            (attr(target, "role") == "tooltip" || attr(e, "role") == "menuitem").then(|| (e.id.clone(), target.id.clone()))
        }).collect()
    }

    /// Opens what `hit` is over among `hovers`, and closes the rest.
    pub fn hover(mut self, hovers: &[(NodeId, NodeId)], hit: Option<&str>) -> Vec<Change> {
        let chain = self.chain(hit);
        for (trigger, target) in hovers {
            let Some(target) = self.doc.element(target) else { continue };
            let over = chain.iter().any(|e| e.id == *trigger || e.id == target.id);
            if floats(target) && over == shut(target) { self.open(target, over); }
        }
        self.out
    }

    /// Leaves the options that hold `text` in the list `input` searches.
    pub fn search(mut self, input: &str, text: &str) -> Vec<Change> {
        if !self.doc.element(input).is_some_and(|e| attr(e, "role") == "combobox") { return self.out; }
        let Some(list) = self.chain(Some(input)).into_iter().skip(1)
            .find_map(|around| self.inside(&around.id).into_iter().find(|e| attr(e, "role") == "listbox")) else { return self.out };
        let text = text.trim().to_lowercase();
        let inside = self.inside(&list.id);
        let mut shown = Vec::new();
        for e in inside.iter().filter(|e| attr(e, "role") == "option") {
            let matches = self.text(&e.id).into_iter().map(|(_, t)| t).collect::<String>().to_lowercase().contains(&text);
            if matches { shown.push(e.id.clone()); }
            self.set(&e.id, "hidden", (!matches).then(String::new));
        }
        for group in inside.iter().filter(|e| e.attributes.contains_key("cmdk-group")) {
            let empty = !self.inside(&group.id).iter().any(|e| shown.contains(&e.id));
            self.set(&group.id, "hidden", empty.then(String::new));
        }
        self.out
    }
}

/// What a search hides and shows again.
fn listed(e: &ElementNode) -> bool {
    attr(e, "role") == "option" || e.attributes.contains_key("cmdk-group")
}
