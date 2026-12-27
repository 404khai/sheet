use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::{Document, ElementNode, Namespace, Node, NodeId, Operation, TextNode, new_id, ops::NodePatch};

type Styles = BTreeMap<String, String>;

#[derive(Clone, Debug)]
pub struct InlineText {
    pub text: String,
    pub runs: Vec<(NodeId, Range<usize>)>,
    breaks: BTreeSet<usize>,
}

pub enum TextRange {
    Bytes(Range<usize>),
    Graphemes(Range<usize>),
}

#[derive(Default)]
pub struct TextRangePlan {
    pub operations: Vec<Operation>,
    pub run_ids: Vec<NodeId>,
}

fn inline(tag: &str) -> bool {
    matches!(tag, "a" | "abbr" | "b" | "bdi" | "bdo" | "cite" | "code" | "del" | "em" | "i" | "ins"
        | "kbd" | "mark" | "q" | "s" | "samp" | "small" | "span" | "strong" | "sub" | "sup" | "time" | "u" | "var")
}

fn text_container(e: &ElementNode) -> bool {
    e.namespace == Namespace::Html
        && !matches!(e.tag.as_str(), "script" | "style" | "textarea" | "select" | "option" | "title" | "input")
        && !matches!(e.styles.get("display").map(String::as_str), Some("grid" | "inline-grid" | "flex" | "inline-flex"))
}

impl Document {
    pub fn inline_text(&self, id: &str) -> Result<InlineText, String> {
        let index = self.index();
        let mut out = InlineText { text: String::new(), runs: Vec::new(), breaks: BTreeSet::new() };
        let mut pending = vec![id];
        let mut visited = 0;
        while let Some(next) = pending.pop() {
            visited += 1;
            if visited > self.nodes.len() {
                return Err("Choose an existing text layer with a valid tree.".into());
            }
            let start = out.text.len();
            match self.nodes.get(next) {
                Some(Node::Text(t)) => out.text.push_str(&t.text),
                Some(Node::Element(e)) if e.namespace == Namespace::Html && e.tag == "br" => {
                    out.breaks.insert(out.runs.len());
                    out.text.push('\n');
                }
                Some(Node::Element(e)) if text_container(e) && (next == id || inline(&e.tag)) => {
                    pending.extend(index.children(next).iter().rev().map(String::as_str));
                    continue;
                }
                _ => return Err("Choose a text layer or a run, not a group of separate layers.".into()),
            }
            out.runs.push((next.to_owned(), start..out.text.len()));
        }
        if !out.runs.iter().any(|(id, _)| matches!(self.nodes.get(id), Some(Node::Text(_)))) {
            return Err("This layer has no editable text. Choose a text layer.".into());
        }
        Ok(out)
    }

    pub fn plan_text_range(&self, id: &str, range: TextRange, style: &Styles) -> Result<TextRangePlan, String> {
        if style.is_empty() || !style.iter().all(|(k, v)| valid_style(k, v)) {
            return Err("Choose a valid text colour, weight, size, italic or underline style.".into());
        }
        if let Some(name) = style.get("color").and_then(|v| variable(v)) && !self.variables().contains_key(name) {
            return Err(format!("This design has no --{name}. Choose an existing colour variable."));
        }
        let content = self.inline_text(id)?;
        if content.runs.iter().any(|(run, _)| self.hidden_by(run).is_some()) {
            return Err("This range includes hidden text. Show it in Layers or target a visible run by ID.".into());
        }
        let range = content.resolve(range)?;
        self.check_surrounding_text(id, &content, &range)?;
        let mut cuts = BTreeMap::new();
        let mut parents = BTreeSet::new();
        for (text, span) in &content.runs {
            let (start, end) = (range.start.max(span.start), range.end.min(span.end));
            let Some(Node::Text(t)) = self.nodes.get(text) else { continue };
            if end <= start { continue; }
            if self.locked_by(text).is_some() { return Err("Unlock the text in Layers before formatting it.".into()); }
            let parent = t.parent_id.as_deref().and_then(|p| self.element(p))
                .filter(|e| text_container(e)).ok_or("Choose text inside an HTML paragraph, not a separate layout item.")?;
            if self.is_bound(text) || self.template_owner(text).is_some() || !self.accepts_children(&parent.id) {
                return Err("This text belongs to a component. Format an editable slot or detach the instance first.".into());
            }
            let outer = if self.generated_run(parent) { parent.parent_id.as_ref() } else { None };
            parents.insert(outer.unwrap_or(&parent.id));
            cuts.insert(text, start - span.start..end - span.start);
        }
        if cuts.is_empty() {
            return Err("Select some text, not just a line break.".into());
        }
        let mut plan = TextRangePlan::default();
        let index = self.index();
        for parent in parents {
            let mut pieces = Vec::new();
            let mut left = None;
            for child in index.children(parent) {
                let node = &self.nodes[child];
                let fixed = |source: &Source<'_>| self.hidden_by(&source.text.id).is_some() || self.locked_by(&source.text.id).is_some();
                if let Some(source) = self.run_source(node).filter(|source| !fixed(source)) {
                    let cut = cuts.get(&source.text.id);
                    source.split(cut, style, &mut pieces);
                } else {
                    plan.write(parent, &mut pieces, left, Some(node.order()))?;
                    left = Some(node.order());
                }
            }
            plan.write(parent, &mut pieces, left, None)?;
        }
        Ok(plan)
    }

    fn check_surrounding_text(&self, id: &str, content: &InlineText, range: &Range<usize>) -> Result<(), String> {
        let mut owner = id;
        for _ in 0..self.nodes.len() {
            let Some(node) = self.nodes.get(owner) else { break };
            if node.as_element().is_some_and(|e| !inline(&e.tag)) { break; }
            let Some(parent) = node.parent_id() else { break };
            owner = parent;
        }
        if owner != id && let Some((first, _)) = content.runs.first()
            && let Some(paragraph) = self.inline_segment(owner, first)
            && let Some((_, at)) = paragraph.runs.iter().find(|(node, _)| node == first)
        {
            paragraph.resolve(TextRange::Bytes(at.start + range.start..at.start + range.end))?;
        }
        Ok(())
    }

    /// The run of inline content inside `owner` that holds `first`; other layout
    /// content, such as a nested block, ends the segment.
    fn inline_segment(&self, owner: &str, first: &str) -> Option<InlineText> {
        if !self.element(owner).is_some_and(text_container) { return None; }
        let index = self.index();
        let empty = || InlineText { text: String::new(), runs: Vec::new(), breaks: BTreeSet::new() };
        let mut out = empty();
        let mut found = false;
        let mut pending: Vec<&str> = index.children(owner).iter().rev().map(String::as_str).collect();
        let mut visited = 0;
        while let Some(next) = pending.pop() {
            visited += 1;
            if visited > self.nodes.len() { return None; }
            let start = out.text.len();
            match self.nodes.get(next) {
                Some(Node::Text(t)) => out.text.push_str(&t.text),
                Some(Node::Element(e)) if e.namespace == Namespace::Html && e.tag == "br" => {
                    out.breaks.insert(out.runs.len());
                    out.text.push('\n');
                }
                Some(Node::Element(e)) if text_container(e) && inline(&e.tag) => {
                    pending.extend(index.children(next).iter().rev().map(String::as_str));
                    continue;
                }
                _ if found => break,
                _ => {
                    out = empty();
                    continue;
                }
            }
            found |= next == first;
            out.runs.push((next.to_owned(), start..out.text.len()));
        }
        found.then_some(out)
    }

    fn generated_run(&self, e: &ElementNode) -> bool {
        e.id.strip_prefix("text_run_").is_some_and(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()))
            && e.tag == "span" && e.namespace == Namespace::Html
            && e.attributes.is_empty() && e.styles.iter().all(|(k, v)| valid_style(k, v))
            && matches!(self.index().children(&e.id), [child] if matches!(self.nodes.get(child), Some(Node::Text(_))))
    }

    fn run_source<'a>(&'a self, node: &'a Node) -> Option<Source<'a>> {
        match node {
            Node::Text(t) => Some(Source { text: t, wrapper: None }),
            Node::Element(e) if self.generated_run(e) => {
                let Node::Text(t) = &self.nodes[&self.index().children(&e.id)[0]] else { return None };
                Some(Source { text: t, wrapper: Some(e) })
            }
            _ => None,
        }
    }
}

fn variable(value: &str) -> Option<&str> {
    value.strip_prefix("var(--")?.strip_suffix(')').filter(|name| crate::variables::valid_name(name))
}

fn valid_style(key: &str, value: &str) -> bool {
    match key {
        "color" => variable(value).is_some() || value.strip_prefix('#').is_some_and(|hex| {
            matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit())
        }),
        "font-weight" => value.parse::<u16>().is_ok_and(|w| (1..=1000).contains(&w)),
        "font-style" => matches!(value, "italic" | "normal"),
        "text-decoration" => matches!(value, "underline" | "none"),
        "font-size" => value.strip_suffix("px").is_some_and(|v| v.parse::<f32>().is_ok_and(|n| n > 0.0 && n.is_finite())),
        _ => false,
    }
}

impl InlineText {
    fn resolve(&self, range: TextRange) -> Result<Range<usize>, String> {
        let error = "Choose a non-empty range within the text, on whole grapheme boundaries.";
        let boundaries = || self.text.grapheme_indices(true).map(|(i, _)| i).chain([self.text.len()]);
        match range {
            TextRange::Bytes(r) if !r.is_empty() => {
                let mut indices = boundaries();
                if indices.any(|i| i == r.start) && indices.any(|i| i == r.end) { return Ok(r); }
            }
            TextRange::Graphemes(r) if !r.is_empty() => {
                let mut indices = boundaries();
                let start = indices.nth(r.start).ok_or(error)?;
                let end = indices.nth(r.len() - 1).ok_or(error)?;
                return Ok(start..end);
            }
            _ => {}
        }
        Err(error.into())
    }

    pub fn update(&mut self, next: &str, caret: usize) {
        if next == self.text { return; }
        let mut start: usize = self.text.chars().zip(next.chars())
            .take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
        let mut suffix: usize = self.text.chars().rev().zip(next.chars().rev())
            .take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
        let shared = self.text.len().min(next.len());
        if start + suffix > shared {
            let before = caret.saturating_sub(next.len() - shared).clamp(shared - suffix, start);
            start = self.text.char_indices().map(|(i, _)| i).chain([self.text.len()])
                .take_while(|&i| i <= before).last().unwrap_or(0);
            suffix = shared - start;
        }
        let end = self.text.len() - suffix;
        let inserted = next.len() - start - suffix;
        let empty = self.runs.iter().position(|(_, r)| r.is_empty() && r.start == start);
        let mut at = 0;
        let mut put = false;
        for (i, (_, run)) in self.runs.iter_mut().enumerate() {
            let removed = run.end.min(end).saturating_sub(run.start.max(start));
            let mut len = run.len() - removed;
            let insert_here = start == end && empty.map_or(run.end >= start, |at| at == i);
            if !put && !self.breaks.contains(&i) && (removed > 0 || insert_here) {
                len += inserted;
                put = true;
            }
            *run = at..at + len;
            at += len;
        }
        self.text = next.to_owned();
    }

    pub fn text_operations(&self, doc: &Document) -> Result<Vec<Operation>, String> {
        if self.runs.last().is_none_or(|(_, run)| run.end != self.text.len()) {
            return Err("Select an editable text run next to the hard break.".into());
        }
        let mut ops = Vec::new();
        for (id, range) in &self.runs {
            let text = self.text.get(range.clone()).ok_or("Reopen the text and select a whole character.")?;
            match doc.nodes.get(id) {
                Some(Node::Text(t)) if text == t.text => {}
                Some(Node::Text(_)) if !doc.is_bound(id) && doc.template_owner(id).is_none() => {
                    ops.push(Operation::NodePatch { id: id.clone(), patch: NodePatch::Text { text: text.to_owned() } });
                }
                Some(Node::Element(e)) if e.tag == "br" && text == "\n" => {}
                _ => return Err("Edit one run at a time without changing a hard break or component binding.".into()),
            }
        }
        Ok(ops)
    }
}

#[derive(Clone, Copy)]
struct Source<'a> {
    text: &'a TextNode,
    wrapper: Option<&'a ElementNode>,
}

struct Piece<'a> {
    source: Option<Source<'a>>,
    text: String,
    styles: crate::Props,
    selected: bool,
}

impl<'a> Source<'a> {
    fn order(self) -> f64 {
        self.wrapper.map_or(self.text.order, |e| e.order)
    }

    fn split(self, cut: Option<&Range<usize>>, style: &Styles, out: &mut Vec<Piece<'a>>) {
        let original = self.wrapper.map(|e| e.styles.clone()).unwrap_or_default();
        let text = self.text.text.as_str();
        let mut add = |part: &str, styles: crate::Props, selected: bool, retain: bool| {
            let source = retain.then_some(self);
            if let Some(prev) = out.last_mut()
                && !styles.is_empty() && prev.styles == styles
                && (source.is_none() || prev.source.is_none())
            {
                prev.source = prev.source.or(source);
                prev.text.push_str(part);
                prev.selected |= selected;
            } else {
                out.push(Piece { source, text: part.to_owned(), styles, selected });
            }
        };
        let Some(cut) = cut else { return add(text, original, false, true) };
        let mut styled = original.clone();
        styled.extend(style.iter().map(|(k, v)| (crate::Key::from(k.as_str()), v.clone())));
        if styled == original { return add(text, original, true, true); }
        if cut.start > 0 { add(&text[..cut.start], original.clone(), false, true); }
        add(&text[cut.clone()], styled, true, cut.start == 0 && cut.end == text.len());
        if cut.end < text.len() { add(&text[cut.end..], original, false, cut.start == 0); }
    }
}

impl TextRangePlan {
    fn write(&mut self, parent: &str, pieces: &mut Vec<Piece<'_>>, mut left: Option<f64>, right: Option<f64>) -> Result<(), String> {
        let mut iter = pieces.drain(..);
        while let Some(piece) = iter.next() {
            let order = if let Some(source) = piece.source {
                source.order()
            } else {
                let after = iter.as_slice().iter().find_map(|p| p.source.map(Source::order)).or(right);
                let order = match (left, after) {
                    (Some(a), Some(b)) => a + (b - a) / 2.0,
                    (None, Some(b)) => b - 1024.0,
                    (Some(a), None) => a + 1024.0,
                    (None, None) => 0.0,
                };
                if !order.is_finite() || left.is_some_and(|l| l >= order) || after.is_some_and(|r| order >= r) {
                    return Err("There is no room between the ordered runs. Reorder these layers first.".into());
                }
                order
            };
            left = Some(order);
            let mut holder = parent.to_owned();
            if let Some(e) = piece.source.and_then(|s| s.wrapper) {
                holder.clone_from(&e.id);
                if e.styles != piece.styles {
                    let styles = piece.styles.into_iter().filter(|(k, v)| e.styles.get(k) != Some(v)).map(|(k, v)| (k.to_string(), Some(v))).collect();
                    self.operations.push(Operation::NodePatch {
                        id: e.id.clone(), patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles },
                    });
                }
            } else if !piece.styles.is_empty() {
                holder = new_id("text_run");
                self.operations.push(Operation::NodeInsert { node: Node::Element(ElementNode {
                    id: holder.clone(), parent_id: Some(parent.into()), order, namespace: Namespace::Html,
                    tag: "span".into(), attributes: Default::default(), styles: piece.styles,
                }) });
            }
            if piece.selected { self.run_ids.push(holder.clone()); }
            let text_order = if holder == parent { order } else { 0.0 };
            if let Some(source) = piece.source {
                let t = source.text;
                if t.text != piece.text {
                    self.operations.push(Operation::NodePatch { id: t.id.clone(), patch: NodePatch::Text { text: piece.text } });
                }
                if t.parent_id.as_ref() != Some(&holder) {
                    self.operations.push(Operation::NodeMove { id: t.id.clone(), parent_id: Some(holder), order: text_order });
                }
            } else {
                self.operations.push(Operation::NodeInsert { node: Node::Text(TextNode {
                    id: new_id("text"), parent_id: Some(holder), order: text_order, text: piece.text,
                }) });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
