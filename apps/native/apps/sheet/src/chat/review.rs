//! A comparison is bounded by the two saved revisions surrounding a turn.
//! Only keep the small rendered pair and summary once the worker finishes.
use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use rune::{Color, Cursor, Drag, El, Pixels, SurfaceFit, Tx, col, el, row};
use sheet_db::Db;
use sheet_model::{Document, PageId};
use sheet_render::Images;
use similar::{ChangeTag, TextDiff};

use super::{App, Editor, Turn};
use crate::icons::icon;
use crate::theme::{Theme, ty};
use crate::widgets::{Felt, icon_button, label};

pub(super) struct Snapshot {
    revision: i64,
    doc: Arc<Document>,
    page: PageId,
    identity: String,
    targets: Vec<String>,
}

impl Snapshot {
    pub fn new(ed: &Editor, db: &Db) -> Option<Self> {
        let (revision, doc) = db.live_document(&ed.design.id).ok()?;
        Some(Self {
            revision,
            doc,
            page: ed.page.clone(),
            identity: ed.chat.identity.clone(),
            targets: ed.chat.targets.clone(),
        })
    }
}

#[derive(Default)]
pub(super) struct Review {
    before: Option<Snapshot>,
    pending: Option<mpsc::Receiver<Option<Changes>>>,
    changes: Option<Changes>,
    expanded: bool,
    split: f32,
    zoom: Option<usize>,
    undone: bool,
    source: Option<Source>,
    rendering: Option<mpsc::Receiver<(usize, Option<[Pixels; 2]>)>>,
}

struct Changes {
    range: Option<(i64, i64)>,
    layers: Vec<Layer>,
    focus: usize,
    previews: Option<[Pixels; 2]>,
    files: Vec<File>,
    canvas: bool,
}

struct File {
    path: String,
    plus: usize,
    minus: usize,
    lines: Vec<(char, String)>,
}

fn merge_path_edits(edits: Vec<(String, String)>) -> Option<(String, String)> {
    let mut chains: Vec<(String, String, usize)> = edits
        .into_iter()
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(seq, (a, b))| (a, b, seq))
        .collect();
    loop {
        let link = chains.iter().enumerate().find_map(|(i, (_, after, _))| {
            chains.iter().enumerate().find(|&(j, (before, _, _))| j != i && before == after).map(|(j, _)| (i, j))
        });
        let Some((i, j)) = link else { break };
        let (first, second) = if i < j { (j, i) } else { (i, j) };
        let a_chain = chains.remove(first);
        let b_chain = chains.remove(second);
        let (prev, next) = if i < j { (b_chain, a_chain) } else { (a_chain, b_chain) };
        if prev.0 != next.1 {
            chains.push((prev.0, next.1, prev.2.max(next.2)));
        }
    }
    if chains.is_empty() {
        return None;
    }
    chains.sort_by_key(|&(_, _, seq)| seq);
    let before = chains.first()?.0.clone();
    let after = chains.last()?.1.clone();
    (before != after).then_some((before, after))
}

fn files(edits: Vec<sheet_acp::FileEdit>) -> Vec<File> {
    let mut by_path: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for edit in edits {
        by_path.entry(edit.path).or_default().push((edit.before, edit.after));
    }
    by_path
        .into_iter()
        .filter_map(|(path, list)| merge_path_edits(list).map(|pair| (path, pair)))
        .map(|(path, (a, b))| {
            let mut file = File { path, plus: 0, minus: 0, lines: vec![] };
            let diff = TextDiff::configure().timeout(Duration::from_millis(100)).diff_lines(&a, &b);
            for change in diff.iter_all_changes() {
                let mark = match change.tag() {
                    ChangeTag::Delete => {
                        file.minus += 1;
                        '−'
                    }
                    ChangeTag::Insert => {
                        file.plus += 1;
                        '+'
                    }
                    ChangeTag::Equal => continue,
                };
                if file.lines.len() < 80 {
                    file.lines.push((mark, change.value().trim_end().chars().take(400).collect()));
                }
            }
            file
        })
        .collect()
}

/// Paint bounds already include this box's CSS transform, effects and overflow.
/// Apply only the ancestors' transforms, in inside-out order. A text run can
/// borrow the inline formatting container's box.
fn painted(
    doc: &Document,
    styled: &sheet_css::StyledTree,
    layout: &sheet_layout::Layout,
    id: &str,
) -> Option<[f32; 4]> {
    let mut at = Some(id);
    let b = loop {
        let id = at?;
        if let Some(i) = layout.by_node.get(id) {
            break &layout.boxes[*i];
        }
        at = doc.nodes.get(id)?.parent_id();
    };
    let [l, t, r, bottom] = b.paint_bounds;
    let mut rect = [l, t, r - l, bottom - t];
    let mut parent = styled.nodes[b.styled].parent;
    while let Some(i) = parent {
        let n = &styled.nodes[i];
        if !n.style.transforms().is_empty()
            && let Some(bound) = n.node_id().and_then(|id| layout.by_node.get(id)).map(|&i| &layout.boxes[i])
            && !bound.anonymous
        {
            rect = sheet_render::paint::BoxTransform::new(bound.rect, &n.style).bounds(rect);
        }
        parent = n.parent;
    }
    Some(rect)
}

fn region(rects: impl Iterator<Item = [f32; 4]>) -> Option<[f32; 4]> {
    let mut bounds: Option<[f32; 4]> = None;
    for [x, y, w, h] in rects {
        if w <= 0. || h <= 0. {
            continue;
        }
        let [l, t, r, b] = bounds.unwrap_or([x, y, x + w, y + h]);
        bounds = Some([l.min(x), t.min(y), r.max(x + w), b.max(y + h)]);
    }
    let [l, t, r, b] = bounds?;
    let width = ((r - l) * 1.20).max((b - t) * 2.85).max(64.);
    let height = width / 2.45;
    Some([(l + r - width) * 0.5, (t + b - height) * 0.5, width, height])
}

#[derive(Clone)]
struct Source {
    docs: [Arc<Document>; 2],
    page: PageId,
}

impl Source {
    fn render(self, focus: Option<&str>, images: &Images) -> Option<[Pixels; 2]> {
        // Never fit unrelated frames together. On the same page, share one local
        // crop across both revisions; across pages, use matching crop dimensions
        // centered on each revision's own painted bounds.
        let images = images.synchronous();
        let [a, b] = self.docs;
        let pages = match focus {
            Some(id) => {
                let pa = a.nodes.contains_key(id).then(|| sheet_render::page_of(&a, id));
                let pb = b.nodes.contains_key(id).then(|| sheet_render::page_of(&b, id));
                let fallback = pb.clone().or_else(|| pa.clone()).unwrap_or_else(|| self.page.clone());
                [pa.unwrap_or_else(|| fallback.clone()), pb.unwrap_or(fallback)]
            }
            None => [self.page.clone(), self.page.clone()],
        };
        let left = sheet_render::lay_out(&a, &pages[0], &images);
        let right = sheet_render::lay_out(&b, &pages[1], &images);
        let rect_of = |doc: &Document, (styled, layout): &(sheet_css::StyledTree, sheet_layout::Layout)| match focus {
            Some(id) => painted(doc, styled, layout, id),
            None => sheet_render::content_bounds(layout),
        };
        let [ra, rb] = [rect_of(&a, &left), rect_of(&b, &right)];
        let [crop_a, crop_b] = if pages[0] == pages[1] {
            let crop = region([ra, rb].into_iter().flatten())?;
            [crop, crop]
        } else {
            let ca = ra.and_then(|r| region(std::iter::once(r)));
            let cb = rb.and_then(|r| region(std::iter::once(r)));
            match (ra, ca, rb, cb) {
                (Some([ax, ay, aw, ah]), Some(ca), Some([bx, by, bw, bh]), Some(cb)) => {
                    let width = ca[2].max(cb[2]);
                    let height = ca[3].max(cb[3]);
                    [
                        [ax + (aw - width) * 0.5, ay + (ah - height) * 0.5, width, height],
                        [bx + (bw - width) * 0.5, by + (bh - height) * 0.5, width, height],
                    ]
                }
                _ => {
                    let crop = ca.or(cb)?;
                    [crop, crop]
                }
            }
        };
        Some([
            sheet_render::capture::review_tile(a, left, &pages[0], crop_a, &images).ok()?,
            sheet_render::capture::review_tile(b, right, &pages[1], crop_b, &images).ok()?,
        ])
    }
}

struct Layer {
    id: String,
    frame: String,
    glyph: &'static str,
    mark: char,
    old: String,
    new: String,
}

fn layer(docs: &[Arc<Document>; 2], id: &str) -> Layer {
    let [a, b] = docs;
    let doc = if b.nodes.contains_key(id) { b } else { a };
    let mut at = id;
    while let Some(parent) = doc.nodes.get(at).and_then(|n| n.parent_id()) {
        if doc.is_page_node(parent) {
            break;
        }
        at = parent;
    }
    let name = |d: &Document| if d.nodes.contains_key(id) { super::picker::name(d, id) } else { String::new() };
    let old = name(a);
    let new = name(b);
    let mark = if !a.nodes.contains_key(id) {
        '+'
    } else if !b.nodes.contains_key(id) {
        '−'
    } else {
        '•'
    };
    Layer { id: id.to_owned(), frame: doc.layer_name(at), glyph: super::picker::glyph(doc, id), mark, old, new }
}

fn changed_layers(source: &Source, targets: &[String]) -> Vec<Layer> {
    let [a, b] = &source.docs;
    let mut ids = Vec::new();
    for (id, node) in b.nodes.iter() {
        if a.nodes.get(id) != Some(node) || a.layer_state(id) != b.layer_state(id) {
            ids.push(id);
        }
    }
    ids.extend(a.nodes.keys().filter(|id| !b.nodes.contains_key(*id)));
    let mut layers = ids.into_iter().map(|id| layer(&source.docs, id)).collect::<Vec<_>>();
    // A text patch is the useful close-up even if its parent was also renamed.
    layers.sort_by_cached_key(|l| {
        let doc = if b.nodes.contains_key(&l.id) { b } else { a };
        let in_target = targets.is_empty() || targets.iter().any(|target| super::picker::contains(doc, target, &l.id));
        let text = l.mark == '•' && l.old != l.new && matches!(doc.nodes.get(&l.id), Some(sheet_model::Node::Text(_)));
        (!in_target, !text, l.mark != '•', l.frame.clone(), l.id.clone())
    });
    layers
}

fn range(db: &Db, start: &Snapshot, end: i64) -> Option<(i64, i64)> {
    if !(1..=200).contains(&(end - start.revision)) {
        return None;
    }
    let owns = db.chat_owns_range(&start.doc.id, &start.identity, start.revision, end).ok()?;
    // External clients of the same kind can have identical display names,
    // especially with stdio. Never group a write by its display name.
    owns.then_some((start.revision, end))
}

impl Review {
    pub fn start(ed: &Editor, db: &Db) -> Self {
        Self { before: Snapshot::new(ed, db), split: 0.5, ..Self::default() }
    }

    pub fn release(&mut self) {
        self.source = None;
    }
    pub fn waiting(&self) -> bool {
        self.pending.is_some() || self.rendering.is_some()
    }

    pub fn poll(&mut self) -> bool {
        if let Some(rx) = &self.rendering {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return false,
                Ok((n, pair)) => {
                    if let Some(changes) = &mut self.changes {
                        changes.previews = pair;
                        changes.focus = n;
                        self.split = 0.5;
                    }
                }
                Err(_) => {}
            }
            self.rendering = None;
            return true;
        }
        let Some(rx) = &self.pending else { return false };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            result => self.changes = result.ok().flatten(),
        }
        self.pending = None;
        true
    }
}

impl Turn {
    pub fn review(&mut self, db: &Db, images: &Images) {
        let mut completed: Vec<(u64, usize)> = self
            .steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.status.as_deref() == Some("completed") && !s.files.is_empty())
            .map(|(idx, s)| (self.file_seq.get(&s.id).copied().unwrap_or(0), idx))
            .collect();
        completed.sort_by_key(|&(seq, idx)| (seq, idx));
        let edits: Vec<_> = completed
            .into_iter()
            .flat_map(|(_, idx)| std::mem::take(&mut self.steps[idx].files))
            .collect();
        let canvas = self.review.before.take().and_then(|before| {
            let (to, after) = db.live_document(&before.doc.id).ok()?;
            if to <= before.revision {
                return None;
            }
            let undo = range(db, &before, to);
            let source = Source { docs: [before.doc, after], page: before.page };
            self.review.source = Some(source.clone());
            Some((source, before.targets, undo))
        });
        if canvas.is_none() && edits.is_empty() {
            return;
        }
        let (send, receive) = mpsc::channel();
        self.review.pending = Some(receive);
        let images = images.clone();
        let _ = sheet_render::workers::spawn_background(move || {
            let mut result =
                Changes { range: None, focus: 0, layers: vec![], previews: None, files: files(edits), canvas: false };
            if let Some((source, targets, undo)) = canvas
                && source.docs[0].differs(&source.docs[1])
            {
                result.canvas = true;
                result.range = undo;
                result.layers = changed_layers(&source, &targets);
                result.previews = source.render(result.layers.first().map(|l| l.id.as_str()), &images);
            }
            let _ = send.send((result.canvas || !result.files.is_empty()).then_some(result));
        });
    }
}

fn update(app: &mut App, i: usize, f: impl FnOnce(&mut Review)) {
    if let Some(msg) = app.editor_mut().and_then(|e| e.chat.turns.get_mut(i)) {
        f(&mut msg.review);
    }
}

// A wipe through the middle of a name would show a word that never existed.
fn text_pair(t: &Theme, i: usize, pair: &[Pixels; 2], zoom: Option<usize>, width: f32) -> El {
    let mut group = row().w_full().gap(6.).animated_changes();
    for (n, title) in [tr!("Before"), tr!("After")].into_iter().enumerate() {
        if zoom.is_some_and(|selected| selected != n) {
            continue;
        }
        let w = if zoom.is_some() { width } else { (width - 6.) * 0.5 };
        let h = (w / 3.72).clamp(32., 94.);
        let image = el()
            .size(w, h)
            .clip_rounded(10.)
            .radius(10.)
            .fill(t.canvas)
            .pixels_fit(&pair[n], SurfaceFit::Fill)
            .child(el().absolute(0., 0.).size(w, h).radius(10.).border(0.8, t.edge).inert());
        let tile = col()
            .key(format!("chat/text/{i}/{n}"))
            .w(w)
            .gap(5.)
            .focusable(true)
            .label(title)
            .felt()
            .press_scale(0.98)
            .hover_group_pointer()
            .frame_motion(crate::theme::mo::ENTER)
            .child(
                row().w_full().items_center().px(3.).h(20.).child(label(title, ty::LABEL, t.muted_fg).grow(1.)).child(
                    icon(if zoom.is_some() { "arrows-collapse" } else { "arrows-expand" }, 11., t.muted_fg)
                        .group_color(t.ink),
                ),
            )
            .child(image)
            .on_press(move |s: &mut App| update(s, i, |r| r.zoom = if r.zoom == Some(n) { None } else { Some(n) }));
        group = group.child(tile);
    }
    group
}

fn slider(t: &Theme, i: usize, images: &[Pixels; 2], split: f32, w: f32) -> El {
    let h = (w / 2.45).round();
    let x = (w * split).round();
    let frame =
        |pic: &Pixels| el().absolute(0., 0.).size(w, h).pixels_fit(pic, SurfaceFit::Stretch).fill(t.canvas).inert();
    let side = |key: &str, name: &'static str, value: f32| {
        row()
            .key(format!("chat/{key}/{i}"))
            .px(4.)
            .h(22.)
            .radius(6.)
            .items_center()
            .hover(t.hover)
            .focusable(true)
            .label(name)
            .child(label(name, ty::LABEL, if split == value { t.ink } else { t.muted_fg }))
            .on_press(move |s: &mut App| update(s, i, |r| r.split = value))
    };
    let caption = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(side("before", tr!("Before"), 1.))
        .child(
            icon_button(t, &format!("chat/compare/{i}"), "split-view", tr!("Compare"))
                .size(24., 22.)
                .on_press(move |s: &mut App| update(s, i, |r| r.split = 0.5)),
        )
        .child(side("after", tr!("After"), 0.));
    let mut preview = el()
        .key(format!("chat/wipe/{i}"))
        .size(w, h)
        .clip_rounded(9.)
        .radius(9.)
        .cursor(Cursor::ResizeEw)
        .hit()
        .label(tr!("Drag to compare changes"))
        .child(frame(&images[1]))
        .child(el().absolute(0., 0.).size(x, h).clip_rounded(0.).inert().child(frame(&images[0])));
    if x > 0. && x < w {
        preview = preview.child(el().absolute(x - 1., 0.).size(2., h).fill(t.selection).inert()).child(
            el().absolute(x - 12., h - 32.)
                .size(24., 24.)
                .center()
                .radius(12.)
                .fill(t.selection)
                .child(icon("split-view", 15., rune::Color::WHITE))
                .inert(),
        );
    }
    col().w_full().gap(4.).child(caption).child(preview.on_drag(move |s: &mut App, d: &mut Drag, _: &mut Tx| {
        update(s, i, |r| {
            if d.phase == rune::Phase::Down {
                d.data = r.split;
            }
            r.split = if d.cancelled() { d.data } else { (d.x / d.w.max(1.)).clamp(0., 1.) };
        });
    }))
}

fn details(t: &Theme, changes: &Changes, turn: usize) -> El {
    let mut list = col().key("chat/change-list").w_full().gap(4.).pt(5.);
    let mut previous = "";
    for (n, layer) in changes.layers.iter().take(80).enumerate() {
        if layer.frame != previous {
            list = list.child(
                row()
                    .gap(5.)
                    .items_center()
                    .h(24.)
                    .w_full()
                    .child(icon("frame-tool", 12., t.muted_fg))
                    .child(label(layer.frame.clone(), ty::LABEL, t.muted_fg).truncate().min_w(0.).grow(1.)),
            );
            previous = &layer.frame;
        }
        let mut line = row()
            .key(format!("chat/change/{turn}/{n}"))
            .w_full()
            .min_h(32.)
            .items_center()
            .gap(7.)
            .px(8.)
            .py(5.)
            .radius(8.)
            .hover(t.hover)
            .focusable(true)
            .label(layer.new.clone())
            .fill(if n == changes.focus { t.selection.alpha(0.09) } else { Color::TRANSPARENT })
            .child(icon(layer.glyph, 13., if n == changes.focus { t.selection } else { t.muted_fg }));
        if layer.mark == '•' && layer.old != layer.new {
            line = line
                .child(
                    label(layer.old.clone(), ty::SM, t.muted_fg)
                        .min_w(0.)
                        .shrink()
                        .truncate()
                        .help_when_truncated(layer.old.clone()),
                )
                .child(icon("arrow-right", 12., t.muted_fg))
                .child(
                    label(layer.new.clone(), ty::MEDIUM, t.ink)
                        .min_w(0.)
                        .grow(1.)
                        .truncate()
                        .help_when_truncated(layer.new.clone()),
                );
        } else {
            let (name, status, ink) = match layer.mark {
                '+' => (&layer.new, tr!("Added"), t.success),
                '−' => (&layer.old, tr!("Removed"), t.destructive),
                _ => (&layer.new, tr!("Edited"), t.muted_fg),
            };
            line = line
                .child(
                    label(name.clone(), ty::SM, t.ink).min_w(0.).grow(1.).truncate().help_when_truncated(name.clone()),
                )
                .child(label(status, ty::XS, ink));
        }
        list = list.child(line.child(icon("chevron-right", 12., t.muted_fg)).on_press(move |s: &mut App| {
            if let Some(ed) = s.editor_mut() {
                ed.compare_layer(turn, n);
            }
        }));
    }
    if changes.layers.len() > 80 {
        list = list.child(label(tr!("{{0}} more", changes.layers.len() - 80), ty::SM, t.muted_fg));
    }
    for file in &changes.files {
        let mut diff = col().w_full().py(5.).radius(10.).clip_rounded(10.).fill(t.field).child(
            row()
                .w_full()
                .h(29.)
                .px(9.)
                .gap(6.)
                .items_center()
                .child(icon("code-xml", 14., t.muted_fg))
                .child(label(file.path.clone(), ty::SM, t.ink).min_w(0.).grow(1.).truncate().help(file.path.clone()))
                .child(label(format!("+{}", file.plus), ty::MONO_XS, t.success))
                .child(label(format!("−{}", file.minus), ty::MONO_XS, t.destructive)),
        );
        for (mark, text) in &file.lines {
            let color = if *mark == '+' { t.success } else { t.destructive };
            diff = diff.child(
                row()
                    .w_full()
                    .px(9.)
                    .py(3.)
                    .gap(8.)
                    .fill(color.alpha(0.08))
                    .child(label(mark.to_string(), ty::MONO_XS, color))
                    .child(label(text.clone(), ty::MONO_XS, t.ink).grow(1.).min_w(0.).wrap().selectable(true)),
            );
        }
        let more = file.plus + file.minus - file.lines.len();
        if more > 0 {
            diff = diff.child(label(tr!("{{0}} more", more), ty::SM, t.muted_fg).padding(6.));
        }
        list = list.child(diff);
    }
    list
}

impl Editor {
    fn compare_layer(&mut self, turn: usize, n: usize) {
        let Some(review) = self.chat.turns.get_mut(turn).map(|t| &mut t.review) else { return };
        let Some(changes) = review.changes.as_mut() else { return };
        let Some(layer) = changes.layers.get(n) else { return };
        let id = layer.id.clone();
        if let Some(source) = &review.source {
            if n == changes.focus || review.rendering.is_some() {
                return;
            }
            let source = source.clone();
            let images = self.images.clone();
            let (send, recv) = mpsc::channel();
            review.rendering = Some(recv);
            let _ = sheet_render::workers::spawn_background(move || {
                let _ = send.send((n, source.render(Some(&id), &images)));
            });
        } else if self.doc.nodes.contains_key(&id) {
            self.focus_target(None, Some(&id));
        }
    }
}

pub(super) fn card(t: &Theme, ed: &Editor, i: usize, width: f32) -> Option<El> {
    let r = &ed.chat.turns.get(i)?.review;
    if r.pending.is_some() {
        return Some(super::panel::loading(t, tr!("Preparing comparison…")));
    }
    let changes = r.changes.as_ref()?;
    let mut card = col()
        .key(format!("chat/review/{i}"))
        .w_full()
        .padding(10.)
        .gap(8.)
        .radius(16.)
        .continuous_corners()
        .border(0.75, t.edge)
        .fill(t.float)
        .transition(rune::Transition::offset(0., 6.).combined(rune::Transition::opacity()))
        .transition_motion(crate::theme::mo::ENTER, rune::Anim::INSTANT)
        .enter_in_instant();
    if let Some(pair) = &changes.previews {
        let text_change = changes.layers.get(changes.focus).is_some_and(|l| l.mark == '•' && l.old != l.new);
        let comparison = if text_change {
            text_pair(t, i, pair, r.zoom, width - 50.)
        } else {
            slider(t, i, pair, r.split, width - 50.)
        };
        card = card.child(comparison);
    }
    if r.rendering.is_some() {
        card = card.child(super::panel::loading(t, tr!("Preparing comparison…")));
    }
    let n = changes.layers.len();
    let mut summary = match n {
        0 if changes.canvas => tr!("Canvas changes").to_owned(),
        0 => String::new(),
        1 => {
            let layer = &changes.layers[0];
            if layer.new.is_empty() { layer.old.clone() } else { layer.new.clone() }
        }
        _ => tr!("{{0}} layers", n),
    };
    let files = changes.files.len();
    if files > 0 {
        if !summary.is_empty() {
            summary.push_str(" · ");
        }
        summary.push_str(&if files == 1 {
            tr!("1 file changed").to_owned()
        } else {
            tr!("{{0}} files changed", files)
        });
    }
    let summary = row()
        .key(format!("chat/details/{i}"))
        .min_w(0.)
        .grow(1.)
        .h(28.)
        .gap(4.)
        .items_center()
        .focusable(true)
        .label(summary.clone())
        .child(icon(if r.expanded { "chevron-down" } else { "chevron-right" }, 12., t.muted_fg))
        .child(label(summary, ty::SM, t.ink).min_w(0.).shrink().truncate())
        .on_press(move |s: &mut App| update(s, i, |r| r.expanded = !r.expanded));
    let mut actions = row().w_full().items_center().gap(4.).child(summary).child(super::panel::follow_up(t, i));
    if r.undone {
        actions = actions.child(label(tr!("Undone"), ty::SM, t.muted_fg));
    } else if let Some((from, to)) = changes.range
        && ed.revision() == to
        && !ed.chat.busy()
    {
        actions = actions.child(
            super::panel::action(t, &format!("chat/undo/{i}"), "undo", tr!("Undo"))
                .help(tr!("Undo these canvas edits. Files are unchanged."))
                .on_press(move |s: &mut App| {
                    s.with_editor(|ed, db| {
                        if ed.undo_chat(db, from, to)
                            && let Some(msg) = ed.chat.turns.get_mut(i)
                        {
                            msg.review.undone = true;
                        }
                    })
                }),
        );
    }
    Some(card.child(actions).children(r.expanded.then(|| details(t, changes, i))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_acp::FileEdit;

    #[test]
    fn crop_includes_both_positions_after_parent_and_child_transforms() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Transforms");
        app.with_editor(|ed,db|{
            let html=r#"<div style="width:220px;height:120px;transform:translateX(300px)"><div style="width:100px;height:100px;transform:translateX(1000px)"></div></div>"#;
            let plan=ed.doc.import_html(html,sheet_model::html::Target::Append{parent:None}).expect("plan");
            let root=plan.roots[0].clone();
            ed.transact(db,sheet_model::Transaction::new("Insert",plan.operations));
            let id=&ed.index.children(&root)[0];
            let after=painted(&ed.doc,&ed.styled,&ed.layout,id).expect("nested box");
            let [left,top,..]=ed.layout.boxes[ed.layout.by_node[id]].rect;
            assert!((after[0]-left-1300.).abs()<1.0,"{after:?}");
            let [x,_,w,_]=region([[left+300.,top,100.,100.],after].into_iter()).expect("joint crop");
            assert!(x<=left+300. && x+w>=left+1400.);
        });
    }

    #[test]
    fn intermediate_writes_to_one_file_count_once_and_reverted_files_disappear() {
        let change = |path: &str, a: &str, b: &str| FileEdit { path: path.into(), before: a.into(), after: b.into() };
        let report = files(vec![
            change("style.css", "a\nb\nc", "a\nd\nc"),
            change("style.css", "a\nd\nc", "a\ne\nf\nc"),
            change("notes", "old", "new"),
            change("notes", "new", "old"),
        ]);
        assert_eq!(report.len(), 1);
        assert_eq!((report[0].plus, report[0].minus), (2, 1));
    }

    #[test]
    fn out_of_order_completed_steps_aggregate_file_edits_by_completion_order() {
        let mut turn = Turn {
            id: "t".into(),
            review: Review::default(),
            question: String::new(),
            selection: String::new(),
            attachments: vec![],
            reply: String::new(),
            steps: vec![],
            file_seq: Default::default(),
            next_file_seq: 0,
            expanded: false,
            seconds: 0,
            stop: None,
        };
        let tool = |id: &str, status: Option<&str>, edit: Option<(&str, &str)>| sheet_acp::Tool {
            id: id.into(),
            title: None,
            status: status.map(str::to_owned),
            files: edit
                .map(|(a, b)| vec![FileEdit { path: "f.css".into(), before: a.into(), after: b.into() }])
                .unwrap_or_default(),
        };
        turn.tool(tool("a", Some("in_progress"), None));
        turn.tool(tool("b", Some("in_progress"), None));
        turn.tool(tool("b", Some("completed"), Some(("x", "y"))));
        turn.tool(tool("a", Some("completed"), Some(("y", "z"))));
        let mut completed: Vec<(u64, usize)> = turn
            .steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.status.as_deref() == Some("completed") && !s.files.is_empty())
            .map(|(idx, s)| (turn.file_seq.get(&s.id).copied().unwrap_or(0), idx))
            .collect();
        completed.sort_by_key(|&(seq, idx)| (seq, idx));
        let edits: Vec<_> = completed.into_iter().flat_map(|(_, idx)| std::mem::take(&mut turn.steps[idx].files)).collect();
        let report = files(edits);
        assert_eq!(report.len(), 1);
        assert_eq!((report[0].plus, report[0].minus), (1, 1));
    }

    #[test]
    fn fileless_completions_chains_and_cycles_order_by_content_continuity() {
        let collect = |steps: &[(&str, Option<&str>, Option<(&str, &str)>)]| {
            let mut turn = Turn {
                id: "t".into(),
                review: Review::default(),
                question: String::new(),
                selection: String::new(),
                attachments: vec![],
                reply: String::new(),
                steps: vec![],
                file_seq: Default::default(),
                next_file_seq: 0,
                expanded: false,
                seconds: 0,
                stop: None,
            };
            for &(id, status, edit) in steps {
                turn.tool(sheet_acp::Tool {
                    id: id.into(),
                    title: None,
                    status: status.map(str::to_owned),
                    files: edit
                        .map(|(a, b)| vec![FileEdit { path: "f.css".into(), before: a.into(), after: b.into() }])
                        .unwrap_or_default(),
                });
            }
            let mut completed: Vec<(u64, usize)> = turn
                .steps
                .iter()
                .enumerate()
                .filter(|(_, s)| s.status.as_deref() == Some("completed") && !s.files.is_empty())
                .map(|(idx, s)| (turn.file_seq.get(&s.id).copied().unwrap_or(0), idx))
                .collect();
            completed.sort_by_key(|&(seq, idx)| (seq, idx));
            let edits: Vec<_> = completed.into_iter().flat_map(|(_, idx)| std::mem::take(&mut turn.steps[idx].files)).collect();
            files(edits)
        };

        // 1. Fileless completion of A after B: A (x->y) in_progress, B (y->z) completed, A completes fileless => x->z.
        let r1 = collect(&[
            ("a", Some("in_progress"), Some(("x", "y"))),
            ("b", Some("completed"), Some(("y", "z"))),
            ("a", Some("completed"), None),
        ]);
        assert_eq!(r1.len(), 1);
        assert_eq!(r1[0].lines, vec![('−', "x".into()), ('+', "z".into())]);

        // 2. Pending proposal overwritten by B then applied by A: A (x->y) pending, B (x->w) completed, A completes fileless => x->y.
        let r2 = collect(&[
            ("a", Some("pending"), Some(("x", "y"))),
            ("b", Some("completed"), Some(("x", "w"))),
            ("a", Some("completed"), None),
        ]);
        assert_eq!(r2.len(), 1);
        assert_eq!(r2[0].lines, vec![('−', "x".into()), ('+', "y".into())]);

        // 3. 3-step chain out of order: c->d, a->b, b->c => a->d.
        let r3 = collect(&[
            ("c", Some("completed"), Some(("c", "d"))),
            ("a", Some("completed"), Some(("a", "b"))),
            ("b", Some("completed"), Some(("b", "c"))),
        ]);
        assert_eq!(r3.len(), 1);
        assert_eq!(r3[0].lines, vec![('−', "a".into()), ('+', "d".into())]);

        // 4. 3-step cycle cancels out: x->y, y->z, z->x => empty.
        let r4 = collect(&[
            ("a", Some("completed"), Some(("x", "y"))),
            ("b", Some("completed"), Some(("y", "z"))),
            ("c", Some("completed"), Some(("z", "x"))),
        ]);
        assert!(r4.is_empty());
    }

    #[test]
    fn mixed_writers_and_manual_edits_are_never_grouped_for_undo() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Example");
        let db = app.db.as_ref().expect("db");
        let ed = app.editor().expect("editor");
        let start = Snapshot {
            revision: ed.revision(),
            doc: ed.doc.clone(),
            page: None,
            identity: "chat_one".into(),
            targets: vec![],
        };
        let edit = |author: &str, rev: i64| {
            let tx = sheet_model::Transaction::new(
                "Name",
                vec![sheet_model::Operation::PageSetName { name: Some(author.into()) }],
            );
            db.apply(&ed.design.id, rev, &tx, author).expect("write");
        };
        for tag in ["chat_one", "chat_two"] {
            db.begin_chat(tag, &sheet_db::EditorFocus { design_id: ed.design.id.clone(), ..Default::default() })
                .expect("turn");
        }
        edit("Claude#chat_one", 0);
        assert_eq!(range(db, &start, 1), Some((0, 1)));
        edit("Claude#chat_two", 1);
        assert!(range(db, &start, 2).is_none());
        edit("editor", 2);
        assert!(range(db, &start, 3).is_none());
    }
}
