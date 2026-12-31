//! A comparison is bounded by the two saved revisions surrounding a turn.
//! Only keep the small rendered pair and summary once the worker finishes.
use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use rune::{Cursor, Drag, El, Pixels, SurfaceFit, Tx, col, el, row};
use sheet_db::Db;
use sheet_model::{Document, PageId};
use sheet_render::Images;
use similar::{ChangeTag, TextDiff};

use super::{App, Editor, Turn};
use crate::icons::icon;
use crate::theme::{Theme, ty};
use crate::widgets::{icon_button, label};

pub(super) struct Snapshot {
    revision: i64,
    doc: Arc<Document>,
    page: PageId,
    identity: String,
}

impl Snapshot {
    pub fn new(ed: &Editor, db: &Db) -> Option<Self> {
        let (revision, doc) = db.live_document(&ed.design.id).ok()?;
        Some(Self { revision, doc, page: ed.page.clone(), identity: ed.chat.identity.clone() })
    }
}

#[derive(Default)]
pub(super) struct Review {
    before: Option<Snapshot>,
    pending: Option<mpsc::Receiver<Option<Changes>>>,
    changes: Option<Changes>,
    expanded: bool,
    split: f32,
    undone: bool,
}

struct Changes {
    range: Option<(i64, i64)>,
    layers: Vec<(char, String)>,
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

fn files(edits: Vec<sheet_acp::FileEdit>) -> Vec<File> {
    let mut files = BTreeMap::new();
    for edit in edits {
        let pair = files.entry(edit.path).or_insert((edit.before, String::new()));
        pair.1 = edit.after;
    }
    files
        .into_iter()
        .filter(|(_, (a, b))| a != b)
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

fn previews(before: Snapshot, after: Arc<Document>, changed: &[String], images: Images) -> Option<[Pixels; 2]> {
    let docs = [before.doc, after];
    let page = changed
        .first()
        .and_then(|id| {
            docs.iter().rev().find(|doc| doc.nodes.contains_key(id)).map(|doc| sheet_render::page_of(doc, id))
        })
        .unwrap_or(before.page);
    let images = images.for_thumbnail();
    let prepared = docs.each_ref().map(|doc| sheet_render::lay_out(doc, &page, &images));
    // Fit the union in a single camera so moves and deletions remain visible.
    let mut bounds: Option<[f32; 4]> = None;
    for (_, layout) in &prepared {
        let rects = changed.iter().filter_map(|id| layout.by_node.get(id).map(|&i| layout.boxes[i].rect));
        for [x, y, w, h] in rects.chain(changed.is_empty().then(|| sheet_render::content_bounds(layout)).flatten()) {
            if w <= 0. || h <= 0. {
                continue;
            }
            let [l, t, r, b] = bounds.unwrap_or([x, y, x + w, y + h]);
            bounds = Some([l.min(x), t.min(y), r.max(x + w), b.max(y + h)]);
        }
    }
    let [l, t, r, b] = bounds?;
    let width = ((r - l) * 1.16).max((b - t) * 2.6).max(64.);
    let height = width / 2.45;
    let region = [(l + r - width) * 0.5, (t + b - height) * 0.5, width, height];
    let [left, right] = prepared;
    let [a, b] = docs;
    let paint = |doc, tree| sheet_render::capture::review_tile(doc, tree, &page, region, &images).ok();
    Some([paint(a, left)?, paint(b, right)?])
}

fn range(db: &Db, start: &Snapshot, end: i64) -> Option<(i64, i64)> {
    if !(1..=200).contains(&(end - start.revision)) {
        return None;
    }
    let edits = db.edits_between(&start.doc.id, start.revision, end).ok()??;
    // External clients of the same kind can have identical display names,
    // especially with stdio. Never group a write by its display name.
    edits.iter().all(|edit| edit.agent && edit.chat.as_ref() == Some(&start.identity)).then_some((start.revision, end))
}

impl Review {
    pub fn start(ed: &Editor, db: &Db) -> Self {
        Self { before: Snapshot::new(ed, db), split: 0.5, ..Self::default() }
    }

    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    pub fn poll(&mut self) -> bool {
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
        let edits: Vec<_> = self
            .steps
            .iter_mut()
            .filter(|s| s.status.as_deref() == Some("completed"))
            .flat_map(|s| std::mem::take(&mut s.files))
            .collect();
        let canvas = self.review.before.take().and_then(|before| {
            let (to, after) = db.live_document(&before.doc.id).ok()?;
            if to <= before.revision {
                return None;
            }
            let undo = range(db, &before, to);
            Some((before, after, undo))
        });
        if canvas.is_none() && edits.is_empty() {
            return;
        }
        let (send, receive) = mpsc::channel();
        self.review.pending = Some(receive);
        let images = images.clone();
        let _ = sheet_render::workers::spawn_background(move || {
            let mut result =
                Changes { range: None, layers: vec![], previews: None, files: files(edits), canvas: false };
            if let Some((before, after, undo)) = canvas
                && before.doc.differs(&after)
            {
                result.canvas = true;
                result.range = undo;
                let mut ids = Vec::new();
                for (id, node) in after.nodes.iter() {
                    let old = before.doc.nodes.get(id);
                    if old != Some(node) || before.doc.layer_state(id) != after.layer_state(id) {
                        ids.push(id.clone());
                        result.layers.push((if old.is_some() { '•' } else { '+' }, after.layer_name(id)));
                    }
                }
                for id in before.doc.nodes.keys().filter(|id| !after.nodes.contains_key(*id)) {
                    ids.push(id.clone());
                    result.layers.push(('−', before.doc.layer_name(id)));
                }
                result.previews = previews(before, after, &ids, images);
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

fn details(t: &Theme, changes: &Changes) -> El {
    let mut list = col().key("chat/change-list").w_full().gap(4.);
    let line = |mark, text: &str, style| {
        let color = match mark {
            '+' => t.success,
            '−' => t.destructive,
            _ => t.muted_fg,
        };
        row()
            .w_full()
            .gap(6.)
            .child(label(mark.to_string(), ty::MONO_SM, color))
            .child(label(text.to_owned(), style, t.ink).grow(1.).min_w(0.).wrap().selectable(true))
    };
    for (mark, layer) in changes.layers.iter().take(80) {
        list = list.child(line(*mark, layer, ty::SM));
    }
    if changes.layers.len() > 80 {
        list = list.child(label(tr!("{{0}} more", changes.layers.len() - 80), ty::SM, t.muted_fg));
    }
    for file in &changes.files {
        list = list.child(
            row()
                .w_full()
                .gap(5.)
                .items_center()
                .child(label(file.path.clone(), ty::SM, t.ink).min_w(0.).grow(1.).truncate().help(file.path.clone()))
                .child(label(format!("+{}", file.plus), ty::MONO_XS, t.success))
                .child(label(format!("−{}", file.minus), ty::MONO_XS, t.destructive)),
        );
        for (mark, text) in &file.lines {
            list = list.child(line(*mark, text, ty::MONO_XS));
        }
        let more = file.plus + file.minus - file.lines.len();
        if more > 0 {
            list = list.child(label(tr!("{{0}} more", more), ty::SM, t.muted_fg));
        }
    }
    list
}

pub(super) fn card(t: &Theme, ed: &Editor, i: usize, width: f32) -> Option<El> {
    let r = &ed.chat.turns.get(i)?.review;
    if r.waiting() {
        return Some(super::panel::loading(t, tr!("Preparing comparison…")));
    }
    let changes = r.changes.as_ref()?;
    let mut card = col()
        .key(format!("chat/review/{i}"))
        .w_full()
        .padding(10.)
        .gap(8.)
        .radius(14.)
        .continuous_corners()
        .fill(t.field)
        .transition(rune::Transition::offset(0., 6.).combined(rune::Transition::opacity()))
        .transition_motion(crate::theme::mo::ENTER, rune::Anim::INSTANT)
        .enter_in_instant();
    if let Some(pair) = &changes.previews {
        card = card.child(slider(t, i, pair, r.split, width - 50.));
    }
    let n = changes.layers.len();
    let mut summary = match n {
        0 if changes.canvas => tr!("Canvas changes").to_owned(),
        0 => String::new(),
        1 => changes.layers[0].1.clone(),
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
    let mut actions = row().w_full().items_center().gap(4.).child(summary).child(
        icon_button(t, &format!("chat/follow/{i}"), "message-square", tr!("Follow up"))
            .label(tr!("Follow up"))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(ed) = s.editor_mut() {
                    ed.chat.follow = Some(i);
                    tx.focus("chat/draft", false);
                }
            }),
    );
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
    Some(card.child(actions).children(r.expanded.then(|| details(t, changes))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_acp::FileEdit;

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
    fn mixed_writers_and_manual_edits_are_never_grouped_for_undo() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Example");
        let db = app.db.as_ref().expect("db");
        let ed = app.editor().expect("editor");
        let start = Snapshot { revision: ed.revision(), doc: ed.doc.clone(), page: None, identity: "chat_one".into() };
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
