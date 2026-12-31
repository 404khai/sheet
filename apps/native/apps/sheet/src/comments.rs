//! Canvas review gestures and anchored threads.

mod filters;
pub(crate) mod pictures;

use pictures::Composer;

use rune::{Align, Color, Drag, El, Phase, ScrollSpec, Side, TextEdit, Tx, col, el, row, text_input};
use sheet_db::{
    Comment, Db,
    comments::{Anchor, Markup, NewComment, Position, Status, mention},
};
use sheet_model::{Document, Node, PageId};

use crate::App;
use crate::editor::{Editor, Gesture, RightTab, Tool};
use crate::icons::solid;
use crate::panels::ago;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Seg, ghost, label, primary, segmented};

#[derive(Clone, Copy, Default, PartialEq)]
enum Mark {
    #[default]
    Pin,
    Arrow,
    Box,
    Highlight,
    Freehand,
}

impl Mark {
    fn shape(self, track: &[Point]) -> Option<Markup> {
        let start = *track.first()?;
        let end = *track.last()?;
        if start == end && self != Self::Freehand {
            return None;
        }
        let rect = between(start, end);
        match self {
            Self::Arrow => Some(Markup::Arrow {
                from: start,
                to: end,
            }),
            Self::Box if rect[2] > 0.0 && rect[3] > 0.0 => Some(Markup::Box { rect }),
            Self::Highlight if rect[2] > 0.0 && rect[3] > 0.0 => Some(Markup::Highlight { rect }),
            Self::Freehand if track.len() > 1 => Some(Markup::Freehand {
                points: track.to_vec(),
            }),
            _ => None,
        }
    }
}

type Point = [f32; 2];

#[derive(Default)]
pub struct ReviewUi {
    pub active: Option<String>,
    pub pending: Option<Anchor>,
    filters: filters::Filters,
    hovered: Option<String>,
    pub reply: TextEdit,
    pictures: pictures::Pictures,
    track: Vec<Point>,
    mark: Mark,
    markup: Vec<Markup>,
    marked: Vec<String>,
}

impl ReviewUi {

    fn focus(&mut self, thread: Option<String>) {
        if self.active != thread {
            self.reply = TextEdit::new("");
            self.pictures.reply = Default::default();
            self.active = thread;
        }
    }

    pub fn reconcile(&mut self, comments: &[Comment]) {
        if self.active.as_ref().is_some_and(|id| !comments.iter().any(|c| &c.id == id)) {
            self.focus(None);
        }
        self.marked.retain(|id| comments.iter().any(|c| c.id == *id && batch_eligible(c)));
    }

    pub fn clear_draft(&mut self) {
        self.pending = None;
        self.pictures.pin = Default::default();
        self.track.clear();
        self.markup.clear();
        self.mark = Mark::Pin;
    }
}

pub fn layer_label(doc: &Document, id: &str) -> String {
    let text = match doc.nodes.get(id) {
        Some(Node::Text(t)) => Some(&t.text),
        Some(Node::Element(e)) if !e.attributes.contains_key(sheet_model::NAME_ATTRIBUTE) => {
            match doc.index().children(id) {
                [only] => match doc.nodes.get(only) {
                    Some(Node::Text(t)) => Some(&t.text),
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    };
    match text.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(s) => s.chars().take(100).collect(),
        None => doc.layer_name(id),
    }
}

fn between(a: Point, b: Point) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        (a[0] - b[0]).abs(),
        (a[1] - b[1]).abs(),
    ]
}

fn union([x, y, w, h]: [f32; 4], [rx, ry, rw, rh]: [f32; 4]) -> [f32; 4] {
    let left = x.min(rx);
    let top = y.min(ry);
    [
        left,
        top,
        (x + w).max(rx + rw) - left,
        (y + h).max(ry + rh) - top,
    ]
}

fn overlaps([x, y, w, h]: [f32; 4], [rx, ry, rw, rh]: [f32; 4]) -> bool {
    x < rx + rw && rx < x + w && y < ry + rh && ry < y + h
}

pub(crate) fn page_at(ed: &Editor, anchor: &Anchor) -> PageId {
    match anchor {
        Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. }
            if ed.doc.nodes.contains_key(node_id) =>
        {
            sheet_render::page_of(&ed.doc, node_id)
        }
        _ => anchor.position().and_then(|p| p.page_id),
    }
}

fn point_anchor(ed: &Editor, p: Point) -> Anchor {
    let fallback = Some(Position {
        page_id: ed.page.clone(),
        at: p,
    });
    if let Some(id) = ed.hit(p)
        && let Some([x, y, w, h]) = ed.displayed_rect(&id)
        && w > 0.0
        && h > 0.0
    {
        let at = [
            ((p[0] - x) / w).clamp(0.0, 1.0),
            ((p[1] - y) / h).clamp(0.0, 1.0),
        ];
        Anchor::Node {
            node_id: id,
            at: Some(at),
            fallback,
        }
    } else {
        Anchor::Canvas {
            page_id: ed.page.clone(),
            at: p,
        }
    }
}

fn text_box<'a>(
    ed: &'a Editor,
    id: &str,
) -> Option<(&'a str, &'a sheet_layout::TextRun, [f32; 4])> {
    let Node::Text(text) = ed.doc.nodes.get(id)? else {
        return None;
    };
    let owner = ed.styled.by_id.get(text.parent_id.as_ref()?)?;
    ed.layout.boxes.iter().find_map(|b| {
        let sheet_layout::Content::Text(run) = &b.content else {
            return None;
        };
        // The run's byte offsets describe authored text only when the strings agree.
        (b.styled == *owner && run.text == text.text).then_some((text.text.as_str(), run.as_ref(), b.rect))
    })
}

fn word_at(text: &str, byte: usize) -> Option<std::ops::Range<usize>> {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
    let before = text.get(..byte)?;
    let after = text.get(byte..)?;
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !word(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = after
        .char_indices()
        .find(|(_, c)| !word(*c))
        .map_or(text.len(), |(i, _)| byte + i);
    (start < end).then_some(start..end)
}

fn text_rects(ed: &Editor, node: &str, start: usize, end: usize) -> Vec<[f32; 4]> {
    let Some((_, run, [x, y, w, h])) = text_box(ed, node) else {
        return Vec::new();
    };
    sheet_render::text_host::review_text_boxes(run, [w, h], start, end)
        .into_iter()
        .map(|[left, top, width, height]| [x + left, y + top, width, height])
        .collect()
}

fn text_anchor(ed: &Editor, from: Point, to: Point) -> Option<Anchor> {
    let (node_id, _) = ed.text_target(&ed.hit(from)?)?;
    let (text, run, [x, y, w, h]) = text_box(ed, &node_id)?;
    let local = |point: Point| [point[0] - x, point[1] - y];
    let [a, b] = sheet_render::text_host::review_text_hits(run, [w, h], local(from), local(to))?;
    let range = if a == b {
        word_at(text, a)?
    } else {
        a.min(b)..a.max(b)
    };
    let [left, top, _, _] = *text_rects(ed, &node_id, range.start, range.end).first()?;
    Some(Anchor::Text {
        node_id,
        start: range.start,
        end: range.end,
        fallback: Some(Position {
            page_id: ed.page.clone(),
            at: [left, top],
        }),
    })
}

/// The current pin position for a stored anchor, or its last recorded position after deletion.
pub fn position(ed: &Editor, anchor: &Anchor) -> Option<Point> {
    if page_at(ed, anchor) != ed.page {
        return None;
    }
    match anchor {
        Anchor::Node { node_id, at, .. } => {
            if let Some([x, y, w, h]) = ed.displayed_rect(node_id) {
                let [u, v] = at.unwrap_or([1.0, 0.0]);
                return Some([x + u * w, y + v * h]);
            }
        }
        Anchor::Text {
            node_id,
            start,
            end,
            ..
        } => {
            if let Some([x, y, _, _]) = text_rects(ed, node_id, *start, *end).first() {
                return Some([*x, *y]);
            }
        }
        _ => {}
    }
    anchor.position().map(|p| p.at)
}

impl Editor {
    pub fn remember_comment_positions(&mut self, db: &Db) {
        if self.motion_frame.is_some() {
            return;
        }
        let page_id = self.page.clone();
        let observations: Vec<_> = self
            .comments
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let node = match &c.anchor {
                    Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. } => node_id,
                    _ => return None,
                };
                let at = self
                    .doc
                    .nodes
                    .contains_key(node)
                    .then(|| position(self, &c.anchor))
                    .flatten()?;
                Some((i, at))
            })
            .collect();
        for (i, at) in observations {
            let c = &mut self.comments[i];
            if let Ok(Some(anchor)) = db.remember_comment_position(
                &self.design.id,
                &c.id,
                &c.anchor,
                Position {
                    page_id: page_id.clone(),
                    at,
                },
            ) {
                c.anchor = anchor;
                self.nav.comments_changed();
            }
        }
    }

    pub fn begin_comment_mode(&mut self, db: &Db) {
        self.commit_canvas_text(db);
        self.stop_motion();
        self.stop_prototype();
        self.set_tool(db, Tool::Comment);
        self.set_right(db, RightTab::Comments);
        self.comment_ui.focus(None);
        self.show_resolved = false;
    }

    pub fn comment_on_selection(&mut self, db: &Db, tx: &mut Tx) {
        let Some(node_id) = self.selected.clone() else { return };
        self.begin_comment_mode(db);
        self.comment_ui.clear_draft();
        self.comment_ui.pending = self.selection_anchor(node_id);
        if self.comment_ui.pending.is_some() {
            tx.focus("comment-pin-draft", false);
        }
    }

    fn selection_anchor(&self, node_id: String) -> Option<Anchor> {
        let [x, y, w, _] = self.displayed_rect(&node_id)?;
        Some(Anchor::Node {
            node_id,
            at: None,
            fallback: Some(Position { page_id: self.page.clone(), at: [x + w, y] }),
        })
    }

    /// Posts the draft on the pending spot (or the selected layer). An @agent mention
    /// assigns it to that agent.
    pub fn save_comment(&mut self, db: &Db) {
        let anchor = self.comment_ui.pending.clone()
            .or_else(|| self.selected.clone().and_then(|id| self.selection_anchor(id)));
        let Some(anchor) = anchor else {
            self.status = Some("Pick a layer or a spot on the canvas first.".into());
            return;
        };
        let label = match &anchor {
            Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. } => {
                layer_label(&self.doc, node_id)
            }
            Anchor::Region { .. } => "Region".into(),
            Anchor::Canvas { .. } => "Canvas".into(),
        };
        let assignee = mention(&self.comment_draft.text);
        let images = match self.comment_ui.pictures.pin.ready() {
            Ok(images) => images,
            Err(reason) => {
                self.status = Some(reason.into());
                return;
            }
        };
        let result = anchor.validate(&self.doc).and_then(|()| {
            db.create_comment_with_images(
                &self.design.id,
                NewComment {
                    anchor,
                    label: &label,
                    body: &self.comment_draft.text,
                    author: "user",
                    markup: self.comment_ui.markup.clone(),
                    assign: assignee,
                },
                images,
            )
        });
        match result {
            Ok(comment) => {
                self.comment_draft = TextEdit::new("");
                self.comment_ui.clear_draft();
                if !self.comment_ui.filters.matches(self, &comment) {
                    self.comment_ui.filters = Default::default();
                }
                self.comment_ui.focus(Some(comment.id));
                self.show_resolved = false;
                self.status = Some("Comment added".into());
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        self.refresh_comments(db);
    }

    pub fn open_comment(&mut self, db: &Db, id: &str) {
        let Some(comment) = self.comments.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        if !self.comment_ui.filters.matches(self, &comment) {
            self.comment_ui.filters = Default::default();
        }
        let page = page_at(self, &comment.anchor);
        let removed = matches!(comment.anchor, Anchor::Node { .. } | Anchor::Text { .. })
            && !self.doc.nodes.contains_key(&comment.node_id);
        if self.page != page && page.as_ref().is_none_or(|id| self.doc.is_page_node(id))
            && (!removed || comment.anchor.position().is_some())
        {
            self.set_page(page);
        }
        if let Some(mut center) = position(self, &comment.anchor) {
            if let Anchor::Node { node_id, .. } = &comment.anchor
                && let Some([x, y, w, h]) = self.displayed_rect(node_id)
                && w * self.zoom + 48. <= self.viewport[2]
                && h * self.zoom + 160. <= self.viewport[3]
            {
                center = [x + w * 0.5, y + h * 0.5];
            }
            self.agent_motion.pause_follow();
            self.set_camera(
                [
                    self.viewport[2] * 0.5 - self.zoom * center[0],
                    self.viewport[3] * 0.5 - self.zoom * center[1],
                ],
                self.zoom,
            );
            self.fitted = true;
            self.comment_reveal = Some(center);
            if removed {
                self.status = Some("Layer removed. Showing the last known position.".into());
            }
        } else {
            self.status = Some("This comment’s target is no longer visible. You can still review the thread.".into());
        }
        self.comment_ui.focus(Some(id.to_owned()));
        self.comment_ui.clear_draft();
        self.show_resolved = comment.resolved_at.is_some();
        self.set_right(db, RightTab::Comments);
    }

    fn reply_comment(&mut self, db: &Db, id: &str) {
        let images = match self.comment_ui.pictures.reply.ready() {
            Ok(images) => images,
            Err(reason) => {
                self.status = Some(reason.into());
                return;
            }
        };
        match db.reply_with_images(&self.design.id, id, "user", &self.comment_ui.reply.text, images) {
            Ok(_) => {
                self.comment_ui.reply = TextEdit::new("");
                self.comment_ui.pictures.reply = Default::default();
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        self.refresh_comments(db);
    }

}

/// Handles comment gestures after the editor has given Space and middle-button panning priority.
pub fn drag(ed: &mut Editor, db: &Db, d: &Drag, tx: &mut Tx, at: Point) -> bool {
    if ed.tool != Tool::Comment || matches!(ed.gesture, Gesture::Panning { .. }) {
        return false;
    }
    match d.phase {
        Phase::Down => {
            if ed.right != RightTab::Comments || !ed.right_open {
                ed.set_right(db, RightTab::Comments);
            }
            ed.hovered = None;
            ed.comment_ui.track.clear();
            ed.comment_ui.track.push(at);
        }
        Phase::Move if !ed.comment_ui.track.is_empty() => {
            let track = &mut ed.comment_ui.track;
            if ed.comment_ui.mark == Mark::Freehand {
                if track.len() < 511 && track.last() != Some(&at) {
                    track.push(at);
                }
            } else {
                track.truncate(1);
                track.push(at);
            }
        }
        Phase::Up => {
            let mut track = std::mem::take(&mut ed.comment_ui.track);
            let Some(&start) = track.first() else {
                return true;
            };
            if d.cancelled() {
                return true;
            }
            if ed.comment_ui.mark != Mark::Pin {
                track.push(at);
                if let Some(mark) = ed.comment_ui.mark.shape(&track).filter(Markup::valid) {
                    if ed.comment_ui.markup.len() >= 64 {
                        ed.status = Some("A comment can hold up to 64 marks. Post it before drawing more.".into());
                        return true;
                    }
                    ed.comment_ui.pending.get_or_insert_with(|| Anchor::Canvas { page_id: ed.page.clone(), at: start });
                    ed.comment_ui.markup.push(mark);
                    ed.comment_ui.focus(None);
                }
                return true;
            }
            let rect = between(start, at);
            let is_region = rect[2] * ed.zoom > 4.0 && rect[3] * ed.zoom > 4.0;
            // A click pins a layer, a drag marks an area, and Shift-drag picks words.
            ed.comment_ui.pending = Some(if tx.mods().shift {
                text_anchor(ed, start, at).unwrap_or_else(|| point_anchor(ed, start))
            } else if is_region {
                let mut ids: Vec<_> = ed
                    .layout
                    .by_node
                    .iter()
                    .filter(|&(_, &i)| overlaps(ed.layout.boxes[i].rect, rect))
                    .map(|(id, _)| id.clone())
                    .collect();
                ids.sort();
                ids.truncate(100);
                Anchor::Region {
                    page_id: ed.page.clone(),
                    rect,
                    node_ids: ids,
                }
            } else {
                point_anchor(ed, at)
            });
            ed.comment_ui.focus(None);
            if ed.comment_ui.pending.is_some() {
                tx.focus("comment-pin-draft", false);
            }
        }
        _ => {}
    }
    true
}

fn tint(t: &Theme, status: &Status) -> Color {
    match status {
        Status::Assigned { .. } => t.component,
        Status::Working { expires, .. } if *expires > sheet_db::now_ms() => t.selection,
        _ => t.accent,
    }
}

fn state_text(status: &Status) -> String {
    match status {
        Status::Assigned { agent, .. } if agent == "any" => tr!("Assigned to any agent").into(),
        Status::Assigned { agent, .. } => tr!("Assigned to {{0}}", agent),
        Status::Working { agent, expires, .. } if *expires > sheet_db::now_ms() => {
            tr!("{{0}} is working", agent)
        }
        Status::Working { .. } => tr!("Claim expired").into(),
        Status::Resolved { .. } => tr!("Resolved").into(),
        Status::Dismissed { .. } => tr!("Dismissed").into(),
        Status::Open => tr!("Unresolved").into(),
    }
}

fn pin_input(t: &Theme, ed: &Editor) -> El {
    text_input(&ed.comment_draft, ty::SM)
        .label(tr!("Write a comment"))
        .placeholder(tr!("Write a comment"), t.muted_fg)
        .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.comment_draft)))
        .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.add_comment(db)))
}

pub fn overlay(t: &Theme, ed: &Editor, mut layer: El) -> El {
    let z = ed.zoom;
    let reviewing = ed.right == RightTab::Comments && ed.right_open;
    let visible = |c: &Comment| {
        c.resolved_at.is_some() == (reviewing && ed.show_resolved)
            && (!reviewing || ed.comment_ui.filters.matches(ed, c))
    };
    if reviewing
        && let Some(c) = ed
            .comments
            .iter()
            .find(|c| ed.comment_ui.active.as_deref() == Some(&c.id) && visible(c))
        && let Some([x, y]) = position(ed, &c.anchor)
    {
        let [x, y, w, h] = match &c.anchor {
            Anchor::Node { node_id, .. } => ed.displayed_rect(node_id),
            Anchor::Region { rect, .. } => Some(*rect),
            Anchor::Text {
                node_id,
                start,
                end,
                ..
            } => text_rects(ed, node_id, *start, *end)
                .into_iter()
                .reduce(union),
            Anchor::Canvas { .. } => None,
        }
        .unwrap_or([x - 70.0, y - 55.0, 140.0, 110.0]);
        let [x, y, w, h] = [
            (x - 12.0) * z,
            (y - 12.0) * z,
            (w + 24.0) * z,
            (h + 24.0) * z,
        ];
        let [_, _, vw, vh] = ed.viewport;
        // Allow panning with the live transform between layout passes.
        let left = (-ed.pan[0] - vw).min(x);
        let top = (-ed.pan[1] - vh).min(y);
        let right = (-ed.pan[0] + vw * 2.0).max(x + w);
        let bottom = (-ed.pan[1] + vh * 2.0).max(y + h);
        let shade = |x, y, w, h| {
            el().absolute(x, y)
                .size(w, h)
                .fill(Color::BLACK.alpha(0.11))
        };
        layer = layer
            .child(shade(left, top, right - left, y - top))
            .child(shade(left, y + h, right - left, bottom - y - h))
            .child(shade(left, y, x - left, h))
            .child(shade(x + w, y, right - x - w, h));
    }
    for (index, comment) in ed
        .comments
        .iter()
        .enumerate()
        .filter(|(_, c)| visible(c))
    {
        let Some([x, y]) = position(ed, &comment.anchor) else {
            continue;
        };
        let open = (!cfg!(target_os = "macos") || reviewing) && ed.comment_ui.active.as_deref() == Some(&comment.id);
        let id = comment.id.clone();
        let ink = tint(t, &comment.status);
        if open || ed.comment_ui.hovered.as_deref() == Some(&id) {
            if let Anchor::Region { rect, .. } = comment.anchor {
                layer = layer.child(sheet_render::annotations::paint(
                    &Markup::Box { rect },
                    [0.0, 0.0],
                    z,
                    ink,
                ));
            }
            if let Anchor::Text {
                node_id,
                start,
                end,
                ..
            } = &comment.anchor
            {
                for rect in text_rects(ed, node_id, *start, *end) {
                    layer = layer.child(sheet_render::annotations::paint(
                        &Markup::Highlight { rect },
                        [0.0, 0.0],
                        z,
                        ink,
                    ));
                }
            }
            for mark in &comment.markup {
                layer = layer.child(sheet_render::annotations::paint(mark, [0.0, 0.0], z, ink));
            }
        }
        let hover_id = id.clone();
        let number = || {
            label(
                (index + 1).to_string(),
                ty::XS,
                if matches!(comment.status, Status::Open) {
                    t.accent_fg
                } else {
                    Color::WHITE
                },
            )
        };
        let face = match &comment.status {
            Status::Working { agent, expires, .. } if *expires > sheet_db::now_ms() => {
                let kind = sheet_server::AgentKind::from_client(agent);
                let logo = match kind {
                    sheet_server::AgentKind::Claude => Some(sheet_setup::Agent::ClaudeCode),
                    sheet_server::AgentKind::Codex => Some(sheet_setup::Agent::Codex),
                    sheet_server::AgentKind::Grok => Some(sheet_setup::Agent::GrokBuild),
                    sheet_server::AgentKind::Opencode => Some(sheet_setup::Agent::OpenCode),
                    sheet_server::AgentKind::Pi => Some(sheet_setup::Agent::Pi),
                    sheet_server::AgentKind::Prime => Some(sheet_setup::Agent::PrimeAgent),
                    _ => None,
                };
                logo.map_or_else(number, |agent| {
                    crate::icons::agent_logo(agent, 13.0, Color::WHITE)
                })
            }
            _ => number(),
        };
        layer = layer.child(
            el().key(format!("pin/{id}"))
                .absolute(x * z - 10.0, y * z - 10.0)
                .size(22.0, 22.0)
                .radius(11.0)
                .fill(ink)
                .center()
                .border(if open { 2.0 } else { 0.0 }, t.surface)
                .help(tr!("Comment {{0}} · {{1}}", index + 1, state_text(&comment.status)))
                .child(face)
                .on_hover_change(move |s: &mut App, inside, _| {
                    if let Some(ed) = s.editor_mut() {
                        if inside {
                            ed.comment_ui.hovered = Some(hover_id.clone());
                        } else if ed.comment_ui.hovered.as_deref() == Some(&hover_id) {
                            ed.comment_ui.hovered = None;
                        }
                    }
                })
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    s.with_editor(|e, db| e.open_comment(db, &id));
                    tx.scroll_into_view_in("comments", &format!("comment/{id}"));
                }),
        );
    }
    // Closing the Mac sheet puts the draft away without losing text or attachments.
    if cfg!(target_os = "macos") && !reviewing { return layer; }
    let track = &ed.comment_ui.track;
    let drawing = if ed.comment_ui.mark == Mark::Pin {
        match track.as_slice() {
            [from, to] if from != to => Some(Markup::Box { rect: between(*from, *to) }),
            _ => None,
        }
    } else {
        ed.comment_ui.mark.shape(track)
    };
    for mark in ed.comment_ui.markup.iter().chain(drawing.iter()) {
        layer = layer.child(sheet_render::annotations::paint(mark, [0.0, 0.0], z, t.selection));
    }
    if let Some(anchor) = &ed.comment_ui.pending
        && let Some([x, y]) = position(ed, anchor)
    {
        if let Anchor::Text {
            node_id,
            start,
            end,
            ..
        } = anchor
        {
            for rect in text_rects(ed, node_id, *start, *end) {
                layer = layer.child(sheet_render::annotations::paint(
                    &Markup::Highlight { rect },
                    [0.0, 0.0],
                    z,
                    t.selection,
                ));
            }
        }
        if let Anchor::Region { rect, .. } = anchor {
            layer = layer.child(sheet_render::annotations::paint(
                &Markup::Box { rect: *rect },
                [0.0, 0.0],
                z,
                t.selection,
            ));
        }
        layer = layer.child(
            el().key("comment-draft-pin")
                .absolute(x * z - 5.0, y * z - 5.0)
                .size(10.0, 10.0)
                .radius(5.0)
                .fill(t.selection),
        );
        layer = layer.portal(
            "comment-composer",
            col()
                .key("comment-composer")
                .anchored("comment-draft-pin", Side::Bottom, Align::Start, 9.0)
                .anchored_in("canvas")
                .anchored_margin(6.0)
                .w((ed.viewport[2] - 12.).clamp(180., 280.))
                .padding(6.0)
                .radius(12.0)
                .continuous_corners()
                .fill(t.float)
                .border(1.0, t.border)
                .transition(rune::Transition::offset(0.0, 4.0).combined(rune::Transition::opacity()))
                .transition_motion(mo::ENTER, mo::EXIT)
                .child(pictures::composer(
                    t, ed, Composer::Pin, pin_input(t, ed),
                    primary(t, "comment/add", tr!("Post"))
                        .on_press(|s: &mut App| s.with_editor(|e, db| e.add_comment(db))),
                )),
        );
    }
    layer
}

fn batch_eligible(comment: &Comment) -> bool {
    comment.resolved_at.is_none() && matches!(comment.status, Status::Open)
}

fn assign_menu(s: &mut App, anchor: &str, ids: Vec<String>) {
    use crate::menu::{Item, Menu};
    use sheet_setup::Agent;
    s.open_menu(Menu::new(anchor, move |s, agent, _| {
        s.with_editor(|ed, db| {
            let selected: Vec<_> = ids.iter().map(String::as_str).collect();
            match db.assign_comments(&ed.design.id, &selected, agent) {
                Ok(()) => ed.comment_ui.marked.retain(|id| !ids.contains(id)),
                Err(error) => ed.status = Some(error.to_string()),
            }
            ed.refresh_comments(db);
        });
    })
    .item(Item::agent("claude", Agent::ClaudeCode))
    .item(Item::agent("codex", Agent::Codex))
    .item(Item::agent("grok", Agent::GrokBuild))
    .item(Item::agent("opencode", Agent::OpenCode))
    .item(Item::agent("pi", Agent::Pi))
    .item(Item::agent("prime", Agent::PrimeAgent)));
}

pub fn panel(t: &Theme, ed: &Editor) -> El {
    let filters = &ed.comment_ui.filters;
    let mut visible = Vec::new();
    let (mut open, mut resolved) = (0, 0);
    for (index, c) in ed.comments.iter().enumerate().rev().filter(|(_, c)| filters.matches(ed, c)) {
        if c.resolved_at.is_some() { resolved += 1 } else { open += 1 }
        if c.resolved_at.is_some() == ed.show_resolved {
            visible.push((index + 1, c));
        }
    }
    let mut header = col().w_full().gap(8.0).px(12.0).py(10.0);
    if !ed.comments.is_empty() || filters.active() {
        header = header.child(segmented(t, "comments/status", vec![
            Seg { id: "open".into(), icon: None, label: tr!("Open {{0}}", open), help: None },
            Seg { id: "resolved".into(), icon: None, label: tr!("Resolved {{0}}", resolved), help: None },
        ], if ed.show_resolved { "resolved" } else { "open" }, |s, id, _| {
            if let Some(ed) = s.editor_mut() {
                ed.show_resolved = id == "resolved";
            }
        })).child(filters::controls(t, ed));
    }
    if ed.tool == Tool::Comment {
        let mark = match ed.comment_ui.mark {
            Mark::Pin => tr!("Pin / Region"),
            Mark::Arrow => tr!("Arrow"),
            Mark::Box => tr!("Box"),
            Mark::Highlight => tr!("Highlight"),
            Mark::Freehand => tr!("Freehand"),
        };
        header = header.child(ghost(t, "comments/markup", tr!("Markup · {{0}}", mark)).on_press(|s: &mut App| {
            use crate::menu::{Item, Menu};
            let current = s.editor().map(|ed| ed.comment_ui.mark);
            s.open_menu(Menu::new("comments/markup", |s, key, _| {
                if let Some(ed) = s.editor_mut() {
                    ed.comment_ui.mark = match key {
                        "arrow" => Mark::Arrow,
                        "box" => Mark::Box,
                        "highlight" => Mark::Highlight,
                        "freehand" => Mark::Freehand,
                        _ => Mark::Pin,
                    };
                }
            })
            .item(Item::new("pin", tr!("Pin / Region")).icon(&solid::MAP_PIN).checked(current == Some(Mark::Pin)))
            .item(Item::new("arrow", tr!("Arrow")).icon(&solid::ARROW_UP_RIGHT).checked(current == Some(Mark::Arrow)))
            .item(Item::new("box", tr!("Box")).icon(&solid::SQUARE).checked(current == Some(Mark::Box)))
            .item(Item::new("highlight", tr!("Highlight")).icon(&solid::HIGHLIGHTER).checked(current == Some(Mark::Highlight)))
            .item(Item::new("freehand", tr!("Freehand")).icon(&solid::PENCIL_LINE).checked(current == Some(Mark::Freehand))));
        }));
    }
    let selected: Vec<_> = visible.iter().filter(|(_, c)| ed.comment_ui.marked.contains(&c.id) && batch_eligible(c))
        .map(|(_, c)| c.id.clone()).collect();
    if !selected.is_empty() {
        header = header.child(ghost(t, "comments/assign", tr!("Send {{0}} to agent", selected.len())).on_press(move |s: &mut App| {
            assign_menu(s, "comments/assign", selected.clone());
        }));
    }
    let mut body = col().w_full().gap(8.0).px(12.0).pb(10.0);
    if visible.is_empty() {
        let title = if filters.active() { tr!("No matching comments") }
            else if ed.comments.is_empty() { tr!("No comments yet") }
            else if ed.show_resolved { tr!("No resolved comments") } else { tr!("No open comments") };
        let hint = if ed.tool == Tool::Comment { tr!("Click or drag on the canvas to comment.") } else { tr!("Press C, then click to leave a comment.") };
        body = body.child(
            col().w_full().py(24.0).gap(4.0).items_center()
                .child(label(title, ty::SM, t.ink))
                .children((!filters.active() && (!ed.show_resolved || ed.comments.is_empty())).then(|| label(hint, ty::XS, t.muted_fg))),
        );
    }
    for (number, c) in visible {
        body = body.child(thread(t, ed, c, number));
    }
    col().w_full().grow(1.0).min_h(0.0).child(header)
        .child(col().key("comments").w_full().shrink().min_h(0.0)
            .scroll(ScrollSpec::default()).child(body))
}

fn anchor_label(ed: &Editor, c: &Comment) -> String {
    match c.anchor {
        Anchor::Region { .. } => tr!("Region").into(),
        Anchor::Canvas { .. } => tr!("Canvas").into(),
        Anchor::Node { .. } | Anchor::Text { .. } if ed.doc.nodes.contains_key(&c.node_id) => layer_label(&ed.doc, &c.node_id),
        _ => tr!("{{0}} · removed", c.node_label),
    }
}

/// One comment: its layer, what was said and the replies, then Resolve. The open one also
/// takes a reply.
fn thread(t: &Theme, ed: &Editor, c: &Comment, number: usize) -> El {
    let id = c.id.clone();
    let pick = id.clone();
    let jump = id.clone();
    let focused = ed.comment_ui.active.as_deref() == Some(&id);
    let layer = anchor_label(ed, c);
    let badge = el().size(18.0, 18.0).radius(9.0).center().fill(tint(t, &c.status))
        .child(label(number.to_string(), ty::XS, t.accent_fg));
    let page = filters::page_name(ed, &page_at(ed, &c.anchor));
    let target = format!("{page} · {layer}");
    let jump_label = tr!("Jump to {{0}}", target);
    let mut card = col()
        .key(format!("comment/{id}"))
        .w_full()
        .gap(8.0)
        .padding(10.0)
        .radius(10.0)
        .continuous_corners()
        .fill(if focused { t.hover } else { t.well })
        .hover(t.hover)
        .motion(crate::theme::mo::HOVER)
        .on_press(move |s: &mut App| s.with_editor(|e, db| e.open_comment(db, &pick)))
        .child(
            row().w_full().gap(8.0).items_center()
                .child(badge)
                .child(label(target.clone(), ty::XS, t.muted_fg).truncate().help_when_truncated(target).grow(1.0).min_w(0.0))
                .child(label(ago(c.created_at), ty::XS, t.muted_fg))
                .child(crate::widgets::icon_button(t, &format!("comment/jump/{id}"), "viewfinder", &jump_label)
                    .label(jump_label)
                    .on_press(move |s: &mut App| s.with_editor(|e, db| e.open_comment(db, &jump)))),
        );
    if !matches!(c.status, Status::Open) {
        card = card.child(label(state_text(&c.status), ty::XS, t.muted_fg).wrap().w_full());
    }
    for message in &c.messages {
        card = card.child(message_view(t, ed, &id, message));
    }
    if focused && c.resolved_at.is_none() {
        let reply_id = id.clone();
        let input = text_input(&ed.comment_ui.reply, ty::SM)
            .label(tr!("Reply"))
            .placeholder(tr!("Reply"), t.muted_fg)
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.comment_ui.reply)))
            .on_submit(move |s: &mut App, _| s.with_editor(|e, db| e.reply_comment(db, &reply_id)));
        let reply_id = id.clone();
        let send = crate::widgets::icon_button(t, "comment-reply/send", "send", tr!("Send reply"))
            .label(tr!("Send reply"))
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.reply_comment(db, &reply_id)));
        card = card.child(pictures::composer(t, ed, Composer::Reply, input, send));
    }
    if batch_eligible(c) {
        let assign = id.clone();
        let key = format!("comment/assign/{id}");
        card = card.child(ghost(t, &key, tr!("Assign to agent"))
            .on_press(move |s: &mut App| assign_menu(s, &key, vec![assign.clone()])));
        let marked = ed.comment_ui.marked.contains(&id);
        let mark = id.clone();
        card = card.child(ghost(t, &format!("comment/mark/{id}"), if marked { tr!("Unselect") } else { tr!("Select for batch") })
            .on_press(move |s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    if ed.comment_ui.marked.contains(&mark) {
                        ed.comment_ui.marked.retain(|id| id != &mark);
                    } else if ed.comment_ui.marked.len() < 100 {
                        ed.comment_ui.marked.push(mark.clone());
                    } else {
                        ed.status = Some("Send the selected 100 comments before selecting more.".into());
                    }
                }
            }));
    }
    let resolved = c.resolved_at.is_some();
    card.child(
        row().w_full().justify_end().child(
            ghost(t, &format!("comment/resolve/{id}"), if resolved { tr!("Reopen") } else { tr!("Resolve") })
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.resolve_comment(db, &id, !resolved))),
        ),
    )
}

fn message_view(t: &Theme, ed: &Editor, thread: &str, message: &sheet_db::comments::Message) -> El {
    col()
        .key(format!("comment/message/{}", message.id))
        .w_full()
        .gap(2.0)
        .child(label(author(&message.author), ty::XS, if message.author == "user" { t.muted_fg } else { t.accent }))
        .children((!message.body.is_empty()).then(|| label(message.body.clone(), ty::SM, t.ink).wrap().w_full()))
        .children((!message.attachments.is_empty()).then(|| pictures::attachments(t, ed, thread, &message.attachments)))
}

fn author(author: &str) -> &str {
    if author == "user" { tr!("You") } else { author }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_and_reply_grow_with_wrapped_text_then_scroll_to_the_caret() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| ed.begin_comment_mode(db));
        let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
        rt.frame(0.);
        // Near the bottom edge the card must grow up and stay clickable over the toolbar.
        let ([x, y, _, h], _) = rt.presented("canvas").expect("canvas");
        rt.pointer_down(x + 80., y + h - 24.);
        rt.pointer_up(x + 80., y + h - 24.);
        rt.frame(0.016);

        let paste = |rt: &mut rune::Runtime<App>, text: &str| {
            rt.paste(text);
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.016);
        };
        for (key, send) in [("comment-pin-draft", "comment/add"), ("comment-reply", "comment-reply/send")] {
            rt.click(key);
            assert_eq!(rt.presented_focus_key(), Some(key));
            let well = format!("{key}/well");
            paste(&mut rt, "Please check ");
            assert_eq!(rt.presented(&well).expect("single line").0[3], 28.);

            paste(&mut rt, "the spacing around the button before we ship.");
            let [_, top, _, height] = rt.presented(&well).expect("wrapped well").0;
            let [_, input_y, _, input_h] = rt.presented(key).expect("wrapped input").0;
            assert!(height > 28. && input_y >= top && input_y + input_h <= top + height, "{key}");

            paste(&mut rt, &"x".repeat(240));
            let [_, top, _, height] = rt.presented(&well).expect("capped well").0;
            let [_, caret, _, line] = rt.input_caret(key).expect("caret");
            assert!(rt.input_visual_line(key).expect("wrapped lines").1 > 5);
            assert!((height - 8. - 5. * ty::SM.line_px()).abs() < 1., "{key} height {height}");
            assert!(caret >= top && caret + line <= top + height, "{key} caret outside field");
            for button in [&format!("{key}/attach"), send] {
                let [_, y, _, h] = rt.presented(button).expect("button").0;
                assert!((y + h - (top + height)).abs() < 1., "{button}");
            }
            if key == "comment-pin-draft" {
                let [_, card_y, _, card_h] = rt.presented("comment-composer").expect("pin").0;
                assert!(card_y + card_h <= y + h);
            }
            rt.click(send);
        }
        assert_eq!(rt.state.editor().expect("editor").comments[0].messages.len(), 2);
    }

    #[test]
    fn comment_text_selection_tracks_multibyte_words_after_reflow_and_reparenting() {
        use sheet_model::{Operation, Transaction, ops::NodePatch};
        let db = Db::in_memory().expect("database");
        let design = db.create("Text annotation").expect("design");
        let record = db.get(&design.id).expect("main");
        let mut ed = Editor::open(
            record.summary,
            record.document,
            sheet_shaders::Player::spawn(),
            sheet_render::Images::default(),
        );
        ed.drop_text(&db, [20.0, 50.0], "Brush café feels bright");
        let owner = ed.selected.clone().expect("text owner");
        let (node, _) = ed.text_target(&owner).expect("text node");
        let middle = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        let word = middle(text_rects(&ed, &node, 6, 11)[0]);
        let anchor = text_anchor(&ed, word, word).expect("click the café word");
        assert!(
            matches!(&anchor, Anchor::Text { node_id, start: 6, end: 11, .. } if node_id == &node)
        );
        let first = middle(text_rects(&ed, &node, 0, 5)[0]);
        let last = middle(text_rects(&ed, &node, 18, 24)[0]);
        let selection = text_anchor(&ed, first, last).expect("drag over multiple words");
        assert!(matches!(&selection, Anchor::Text { start, end, .. } if *start < 6 && *end > 11));
        let before = position(&ed, &anchor).expect("initial text highlight");
        ed.transact(
            &db,
            Transaction::new(
                "Wrap text",
                vec![Operation::NodePatch {
                    id: owner.clone(),
                    patch: NodePatch::Element {
                        tag: None,
                        attributes: Default::default(),
                        styles: [("width".into(), Some("48px".into()))].into(),
                    },
                }],
            ),
        );
        let reflowed = position(&ed, &anchor).expect("reflowed selection");
        assert!(reflowed[1] > before[1]);
        ed.add_page(&db);
        let page = ed.page.clone().expect("new page");
        ed.transact(
            &db,
            Transaction::new(
                "Move to another page",
                vec![Operation::NodeMove {
                    id: owner,
                    parent_id: Some(page.clone()),
                    order: 0.0,
                }],
            ),
        );
        assert_eq!(page_at(&ed, &anchor), Some(page));
        assert!(position(&ed, &anchor).is_some());
        ed.set_page(None);
        assert!(position(&ed, &anchor).is_none());
    }
}
