use std::collections::BTreeMap;

use rune::{TextEdit, text::{Span, SpanStyle}};
use sheet_css::ComputedStyle;
use sheet_db::Db;
use sheet_model::{Document, Node, Transaction, text_range::{InlineText, TextRange}};

use super::{CanvasText, Editor};

impl CanvasText {
    pub fn changed(&self) -> bool {
        self.edit.text != self.original
    }

    /// Whether the field holds everything its owner says, not one text among other content.
    pub fn holds_paragraph(&self) -> bool {
        self.runs.is_some()
    }

    pub fn has_selection(&self) -> bool {
        !self.edit.is_composing() && !self.edit.has_extra_carets() && !self.edit.selected().is_empty()
    }

    pub fn update_runs(&mut self) {
        if let Some(input) = &mut self.runs {
            input.update(&self.edit.text, self.edit.focus);
        }
    }

    pub(crate) fn selected_runs(&self) -> impl Iterator<Item = &str> {
        let (start, end) = self.edit.range();
        self.runs.iter().flat_map(|input| input.runs.iter())
            .filter(move |(_, r)| r.end > start && r.start < end && !r.is_empty())
            .map(|(id, _)| id.as_str())
            .chain(self.runs.is_none().then_some(self.text.as_str()))
    }

    pub fn spans(&self, ed: &Editor) -> Vec<Span> {
        let mut spans = Vec::new();
        if let Some(input) = &self.runs {
            for (id, range) in &input.runs {
                let Some(style) = ed.run_style(id) else { continue };
                if range.is_empty() { continue; }
                let mut span = Span::new(range.start, range.end);
                span.size = Some(style.font_size * ed.zoom);
                span.weight = Some(style.font_weight);
                span.color = style.color.is_visible().then(|| sheet_render::color(style.color));
                span.italic = style.italic;
                span.underline = style.underline.then(|| sheet_render::color(style.color));
                spans.push(span);
            }
        }
        if let Some(color) = self.preview_color {
            let (start, end) = self.edit.range();
            let mut span = Span::new(start, end);
            span.color = Some(sheet_render::color(color));
            spans.push(span);
        }
        spans
    }

    /// The font, letter spacing and OpenType features each run has unlike the paragraph's, as the
    /// canvas draws them.
    pub fn span_styles(&self, ed: &Editor) -> Vec<SpanStyle> {
        let Some(&owner) = ed.styled.by_id.get(&self.owner) else { return Vec::new() };
        let base = &ed.styled.nodes[owner].style;
        self.runs.iter().flat_map(|input| &input.runs).filter(|(_, range)| !range.is_empty()).filter_map(|(id, range)| {
            let style = ed.run_style(id)?;
            let family = (style.font_family != base.font_family).then(|| sheet_render::text_host::family(&style.font_family));
            let spacing = (style.letter_spacing != base.letter_spacing).then_some(style.letter_spacing * ed.zoom);
            let features = style.opentype_features_over(base);
            if family.is_none() && spacing.is_none() && features.is_none() { return None; }
            let mut span = SpanStyle::new(range.start, range.end);
            if let Some(family) = family { span = span.family(family); }
            if let Some(spacing) = spacing { span = span.letter_spacing(spacing); }
            if let Some(features) = features { span = span.features_css(&features); }
            Some(span)
        }).collect()
    }

    fn transaction(&mut self, doc: &Document, style: Option<(&str, &str)>) -> Result<Transaction, String> {
        self.update_runs();
        let ops = if !self.changed() {
            Vec::new()
        } else if let Some(input) = &self.runs {
            input.text_operations(doc)?
        } else {
            doc.plan_text_edit(&self.text, self.edit.text.clone())?
        };
        let mut tx = Transaction::new(if style.is_some() { "Format selected text" } else { "Edit text" }, ops);
        if let Some((key, value)) = style {
            let typed;
            let doc = if tx.operations.is_empty() {
                doc
            } else {
                typed = doc.apply(&tx).map_err(|e| e.to_string())?.document;
                &typed
            };
            let (start, end) = self.edit.range();
            let target = if self.runs.is_some() { &self.owner } else { &self.text };
            let styles = BTreeMap::from([(key.to_owned(), value.to_owned())]);
            let plan = doc.plan_text_range(target, TextRange::Bytes(start..end), &styles)?;
            tx.operations.extend(plan.operations);
        }
        Ok(tx)
    }
}

impl Editor {
    pub(super) fn inline_content(&self, id: &str) -> Option<InlineText> {
        let content = self.doc.inline_text(id).ok()?;
        let owner = *self.styled.by_id.get(id)?;
        let style = &self.styled.nodes[owner].style;
        if style.display.is_flex() || style.display.is_grid() { return None; }
        for (run, _) in &content.runs {
            if self.doc.locked_by(run).is_some() || self.doc.hidden_by(run).is_some() { return None; }
            let mut parent = self.doc.nodes.get(run)?.parent_id()?;
            while parent != id {
                let node = &self.styled.nodes[*self.styled.by_id.get(parent)?];
                if node.style.display != sheet_css::style::Display::Inline || matches!(node.style.position, sheet_css::style::Position::Absolute | sheet_css::style::Position::Fixed) {
                    return None;
                }
                parent = self.doc.nodes.get(parent)?.parent_id()?;
            }
        }
        Some(content)
    }

    pub fn begin_canvas_text(&mut self, id: &str) -> bool {
        if self.doc.locked_by(id).is_some() || self.doc.hidden_by(id).is_some() { return false; }
        let mut root = match self.doc.nodes.get(id) {
            Some(Node::Text(t)) => t.parent_id.as_deref().unwrap_or(id),
            _ => id,
        };
        while !self.layout.by_node.contains_key(root)
            && self.styled.by_id.get(root).is_some_and(|&i| self.styled.nodes[i].style.display == sheet_css::style::Display::Inline)
            && let Some(parent) = self.doc.nodes.get(root).and_then(Node::parent_id)
        {
            root = parent;
        }
        let rich = self.text_target(root).is_none() && self.doc.accepts_children(root);
        let mut selection = None;
        let (text, owner, original, runs) = if rich && let Some(content) = self.inline_content(root) {
            let Some((first, _)) = content.runs.iter().find(|(k, _)| matches!(self.doc.nodes.get(k), Some(Node::Text(_)))) else { return false };
            if root != id && let Ok(run) = self.doc.inline_text(id)
                && let Some((node, _)) = run.runs.first()
                && let Some((_, at)) = content.runs.iter().find(|(k, _)| k == node)
            {
                selection = Some(at.start..at.start + run.text.len());
            }
            (first.clone(), root.to_owned(), content.text.clone(), Some(content))
        } else {
            let Some((text, owner)) = self.text_target(id) else { return false };
            if self.doc.locked_by(&text).is_some() || self.doc.hidden_by(&text).is_some() { return false; }
            let Some(Node::Text(t)) = self.doc.nodes.get(&text) else { return false };
            (text, owner, t.text.clone(), None)
        };
        let mut edit = TextEdit::new(original.clone());
        if let Some(range) = selection { edit.set_selection(range.start, range.end); }
        self.canvas_text = Some(CanvasText {
            edit, original, text, owner, runs,
            revision: self.revision(), branch: self.branch.as_ref().map(|b| b.id.clone()), formatted: false, preview_color: None,
        });
        true
    }

    pub(crate) fn run_style(&self, id: &str) -> Option<&ComputedStyle> {
        let parent = self.doc.nodes.get(id)?.parent_id()?;
        Some(&self.styled.nodes[*self.styled.by_id.get(parent)?].style)
    }

    pub fn selected_run_style(&self) -> Option<&ComputedStyle> {
        let ct = self.canvas_text.as_ref().filter(|ct| ct.has_selection())?;
        self.run_style(ct.selected_runs().next()?)
    }

    pub fn format_selection(&mut self, db: &Db, property: &str, value: &str) {
        if !self.canvas_text.as_ref().is_some_and(CanvasText::has_selection) { return; }
        if let Some(ct) = self.canvas_text.take() {
            self.save_inline_text(db, ct, Some((property, value)));
        }
    }

    pub fn canvas_text_key(&mut self, db: &Db, command: crate::shortcuts::Command) -> bool {
        let Some(ct) = &self.canvas_text else { return false };
        if ct.edit.is_composing() { return false; }
        use crate::shortcuts::Command;
        if matches!(command, Command::Undo | Command::Redo) && ct.formatted && !ct.edit.has_history() {
            if command == Command::Redo { self.redo(db); } else { self.undo(db); }
            return true;
        }
        if ct.has_selection() && let Some(command) = command.text() {
            return self.text_command(db, command);
        }
        false
    }

    pub(super) fn save_inline_text(&mut self, db: &Db, mut ct: CanvasText, style: Option<(&str, &str)>) {
        if ct.revision != self.revision() || ct.branch.as_deref() != self.branch.as_ref().map(|b| b.id.as_str()) {
            self.status = Some("The design changed. Copy any unsaved text, press Escape and reopen the text before editing it.".into());
            self.canvas_text = Some(ct);
            return;
        }
        let tx = match ct.transaction(&self.doc, style) {
            Ok(tx) => tx,
            Err(reason) => {
                self.status = Some(reason);
                self.canvas_text = Some(ct);
                return;
            }
        };
        if tx.operations.is_empty() {
            if style.is_some() { self.canvas_text = Some(ct); }
            return;
        }
        let Some(inverse) = self.commit_with_assets(db, &tx, &[], false) else {
            if ct.revision != self.revision() {
                self.status = Some("Text changed elsewhere. Copy any unsaved text and press Escape to reopen the saved version.".into());
            }
            self.canvas_text = Some(ct);
            return;
        };
        self.record_undo(inverse);
        if style.is_some() && self.begin_canvas_text(&ct.owner)
            && let Some(next) = &mut self.canvas_text
            && ct.edit.text == next.original
        {
            ct.edit.clear_history();
            next.edit = ct.edit;
            next.formatted = true;
        }
    }

    pub(super) fn refresh_text_after_replay(&mut self) {
        let Some(ct) = self.canvas_text.as_ref() else { return };
        if ct.edit.text != ct.original || ct.edit.is_composing() || ct.revision + 1 != self.revision() { return; }
        let Some(ct) = self.canvas_text.take() else { return };
        if self.begin_canvas_text(&ct.owner) && let Some(next) = &mut self.canvas_text {
            next.edit.focused = ct.edit.focused;
            next.edit.set_selection(ct.edit.anchor, ct.edit.focus);
            next.formatted = ct.formatted;
        }
    }

    pub(crate) fn text_command_saved(&mut self, previous: i64, committed: bool) {
        let revision = self.revision();
        if committed && revision == previous + 1 && let Some(ct) = &mut self.canvas_text && ct.revision == previous {
            ct.revision = revision;
        }
    }
}

#[cfg(test)]
mod tests;
