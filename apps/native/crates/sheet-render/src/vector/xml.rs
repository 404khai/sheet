//! SVG written as a tree, so that what comes out always parses: an element holds each attribute
//! once, names are the program's own or checked by it, every value is escaped, and tags close
//! themselves.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// What internal definitions are named after. No layer's id starts with it.
pub(crate) const RESERVED: &str = "__sh_";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Element {
    tag: &'static str,
    attributes: Vec<(Cow<'static, str>, String)>,
    children: Vec<Child>,
}

#[derive(Clone, Debug, PartialEq)]
enum Child {
    Element(Element),
    Text(String),
}

/// What an attribute can be set to.
pub(crate) trait Value {
    fn written(self) -> String;
}

impl Value for String {
    fn written(self) -> String {
        self
    }
}

impl Value for &str {
    fn written(self) -> String {
        self.to_owned()
    }
}

impl Value for &String {
    fn written(self) -> String {
        self.clone()
    }
}

impl Value for f32 {
    fn written(self) -> String {
        num(self)
    }
}

/// The shortest number that reads back as `v`. SVG has no infinity, and zero has no sign.
pub(crate) fn num(v: f32) -> String {
    if v == 0.0 || !v.is_finite() { "0".to_owned() } else { v.to_string() }
}

/// Several numbers with a space between them.
pub(crate) fn nums(list: &[f32]) -> String {
    list.iter().map(|v| num(*v)).collect::<Vec<_>>().join(" ")
}

impl Element {
    pub fn new(tag: &'static str) -> Self {
        Self { tag, attributes: Vec::new(), children: Vec::new() }
    }

    /// Sets an attribute, in place of the value it had.
    pub fn set(&mut self, name: &'static str, value: impl Value) {
        let value = value.written();
        match self.attributes.iter_mut().find(|(at, _)| *at == name) {
            Some((_, old)) => *old = value,
            None => self.attributes.push((Cow::Borrowed(name), value)),
        }
    }

    /// Sets an attribute a person named. Nothing happens for a name that isn't a word of letters,
    /// digits and dashes.
    pub fn set_own(&mut self, name: &str, value: &str) {
        let word = name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if word && self.get(name).is_none() {
            self.attributes.push((Cow::Owned(name.to_owned()), value.to_owned()));
        }
    }

    pub fn with(mut self, name: &'static str, value: impl Value) -> Self {
        self.set(name, value);
        self
    }

    pub fn without(mut self, names: &[&str]) -> Self {
        self.attributes.retain(|(at, _)| !names.contains(&at.as_ref()));
        self
    }

    /// Moves attributes to a group of their own, which is empty.
    pub fn lifted(&mut self, names: &[&str]) -> Element {
        let (up, own) = std::mem::take(&mut self.attributes).into_iter().partition(|(at, _)| names.contains(&at.as_ref()));
        self.attributes = own;
        Element { attributes: up, ..Element::new("g") }
    }

    /// Puts everything in this element into `group`, and that in this element.
    pub fn enclose(&mut self, mut group: Element) {
        group.children = std::mem::take(&mut self.children);
        self.push(group);
    }

    pub fn is(&self, tag: &str) -> bool {
        self.tag == tag
    }

    /// Whether it says nothing about how it is drawn.
    pub fn is_plain(&self) -> bool {
        self.attributes.is_empty()
    }

    /// The same as a path, given that it is `d`.
    pub fn as_path(mut self, d: String) -> Self {
        const SHAPE: &[&str] = &["x", "y", "width", "height", "rx", "ry", "cx", "cy", "r", "x1", "y1", "x2", "y2", "points", "d"];
        self.tag = "path";
        self.attributes.retain(|(at, _)| !SHAPE.contains(&at.as_ref()));
        self.with("d", d)
    }

    pub fn rename(&mut self, from: &str, to: &'static str) {
        if let Some((name, _)) = self.attributes.iter_mut().find(|(at, _)| *at == from) {
            *name = Cow::Borrowed(to);
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(at, _)| *at == name).map(|(_, value)| value.as_str())
    }

    pub fn push(&mut self, child: Element) {
        self.children.push(Child::Element(child));
    }

    pub fn child(mut self, child: Element) -> Self {
        self.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Element>) -> Self {
        self.children.extend(children.into_iter().map(Child::Element));
        self
    }

    pub fn push_text(&mut self, text: &str) {
        if let Some(Child::Text(before)) = self.children.last_mut() {
            before.push_str(text);
        } else if !text.is_empty() {
            self.children.push(Child::Text(text.to_owned()));
        }
    }

    pub fn text(mut self, text: &str) -> Self {
        self.push_text(text);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    /// Whether something in it has a character that comes out as another one.
    pub fn replaces_characters(&self) -> bool {
        let lost = |s: &str| !s.chars().all(is_char);
        self.attributes.iter().any(|(_, value)| lost(value)) || self.children.iter().any(|child| match child {
            Child::Element(child) => child.replaces_characters(),
            Child::Text(text) => lost(text),
        })
    }

    /// Puts the attributes of a group on the only thing in it, which then stands for both. A group
    /// without attributes gives up its place to whatever it holds.
    pub fn flattened(mut self) -> Vec<Element> {
        if self.tag != "g" {
            return vec![self];
        }
        if self.attributes.is_empty() && self.children.iter().all(|child| matches!(child, Child::Element(_))) {
            return self.children.into_iter().filter_map(|child| match child {
                Child::Element(child) => Some(child),
                Child::Text(_) => None,
            }).collect();
        }
        if let [Child::Element(only)] = self.children.as_mut_slice() && merges(&self.attributes, only) {
            let mut attributes = std::mem::take(&mut self.attributes);
            attributes.append(&mut only.attributes);
            only.attributes = attributes;
            return match self.children.pop() {
                Some(Child::Element(only)) => vec![only],
                _ => Vec::new(),
            };
        }
        vec![self]
    }

    fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(self.tag);
        for (name, value) in &self.attributes {
            out.push(' ');
            out.push_str(name);
            out.push_str("=\"");
            escape(value, true, out);
            out.push('"');
        }
        if self.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for child in &self.children {
            match child {
                Child::Element(child) => child.write(out),
                Child::Text(text) => escape(text, false, out),
            }
        }
        out.push_str("</");
        out.push_str(self.tag);
        out.push('>');
    }
}

/// Whether an element can take a group's attributes and still draw the same. SVG filters an
/// element, clips and masks the result, then fades it, all in the space its transform makes.
fn merges(group: &[(Cow<'static, str>, String)], only: &Element) -> bool {
    let sets = |names: &[&str]| group.iter().any(|(name, _)| names.contains(&name.as_ref()));
    let has = |names: &[&str]| names.iter().any(|name| only.get(name).is_some());
    let cuts = ["filter", "clip-path", "mask"];
    let blends = only.get("style").is_some_and(|style| style.contains("mix-blend-mode"));
    // A nested `svg` takes no transform in SVG 1.1, and renderers differ on where its clip is.
    !(only.tag == "svg" && (sets(&["transform"]) || sets(&cuts)))
        && !group.iter().any(|(name, _)| only.get(name).is_some())
        && !has(&["transform", "id"])
        && !(sets(&cuts) && (has(&cuts) || has(&["opacity"]) || blends))
        && !(sets(&["opacity"]) && blends)
}

/// Writes a whole document.
pub(crate) struct XmlWriter;

impl XmlWriter {
    pub fn document(root: &Element) -> String {
        let mut out = String::new();
        root.write(&mut out);
        out
    }
}

/// XML 1.0 can't hold most control characters, not even escaped, so each becomes U+FFFD.
fn escape(s: &str, attribute: bool, out: &mut String) {
    for c in s.chars().map(|c| if is_char(c) { c } else { char::REPLACEMENT_CHARACTER }) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            // Unescaped, a parser would make plain spaces of these.
            '\t' if attribute => out.push_str("&#9;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(c),
        }
    }
}

fn is_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn starts_name(c: char) -> bool {
    matches!(c, 'A'..='Z' | '_' | 'a'..='z'
        | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}'
        | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

fn continues_name(c: char) -> bool {
    starts_name(c) || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

/// The closest name without a colon to `s`, as ids are in XML 1.0: each run of characters a name can't have becomes one underscore.
fn to_ncname(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.trim().chars() {
        if continues_name(c) {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    if !out.chars().next().is_some_and(starts_name) {
        out.insert(0, '_');
    }
    out
}

/// Hands out the ids of one document, each once.
#[derive(Default)]
pub(crate) struct Ids {
    taken: HashSet<String>,
    /// How many layers asked for each name, so that thousands of the same one stay quick.
    copies: HashMap<String, usize>,
    made: usize,
}

impl Ids {
    /// The id of a layer called `name`.
    pub fn layer(&mut self, name: &str) -> String {
        let mut base = to_ncname(name);
        if base.starts_with(RESERVED) {
            base.insert(0, '_');
        }
        let copy = self.copies.entry(base.clone()).or_insert(0);
        loop {
            *copy += 1;
            let id = if *copy == 1 { base.clone() } else { format!("{base}_{copy}") };
            if self.taken.insert(id.clone()) {
                return id;
            }
        }
    }

    /// The id of a definition the export makes itself.
    pub fn made(&mut self, kind: &str) -> String {
        self.made += 1;
        format!("{RESERVED}{kind}{}", self.made)
    }

    /// The id of what an inline SVG calls `id`, apart from every other SVG's. `n` tells the SVGs
    /// apart.
    pub fn inner(n: usize, id: &str) -> String {
        let mut out = format!("{RESERVED}s{n}_");
        for c in id.chars() {
            match c {
                // Two ids that differ only in a character a name can't have stay different.
                c if continues_name(c) && c != '.' => out.push(c),
                c => out.push_str(&format!(".{:x}.", u32::from(c))),
            }
        }
        out
    }
}
