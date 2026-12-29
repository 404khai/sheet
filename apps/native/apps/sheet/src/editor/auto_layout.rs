use super::Editor;
use crate::App;
use crate::spacing::distributed;
use crate::theme::{Theme, ty};
use crate::widgets::{ghost, label, modal, primary, secondary};
use rune::{El, col, el, row};
use sheet_db::Db;
use sheet_layout::Layout;
use sheet_model::{NodeId, Transaction};
use std::collections::BTreeMap;

mod wrap;
#[cfg(test)]
mod tests;

pub(crate) struct Preview {
    version: u64,
    selection: Vec<NodeId>,
    transaction: Transaction,
    wrapper: Option<NodeId>,
    summary: String,
    detail: String,
    before: Option<Diagram>,
    after: Diagram,
}

struct Diagram {
    bounds: [f32; 4],
    children: Vec<[f32; 4]>,
}

impl Diagram {
    fn measure(layout: &Layout, id: &str) -> Result<Self, String> {
        let i = layout.by_node.get(id).ok_or("The frame has no visible layout. Show it and try again.")?;
        let frame = &layout.boxes[*i];
        Ok(Self {
            bounds: frame.rect,
            children: frame.children.iter().map(|&i| layout.boxes[i].rect).collect(),
        })
    }

    fn view(&self, t: &Theme, width: f32, caption: &str) -> El {
        let [x, y, w, h] = self.bounds;
        let scale = ((width - 16.0) / w.max(1.0)).min(86.0 / h.max(1.0));
        let mut frame = el().size(w * scale, h * scale).border(1.0, t.selection).clip_rounded(1.0);
        for [a, b, cw, ch] in &self.children {
            frame = frame.child(el().absolute((a - x) * scale, (b - y) * scale)
                .size((cw * scale).max(1.0), (ch * scale).max(1.0))
                .fill(t.selection.alpha(0.18)).border(1.0, t.selection.alpha(0.7)));
        }
        col().w(width).gap(5.0)
            .child(label(caption.to_owned(), ty::XS, t.muted_fg))
            .child(el().w_full().h(102.0).center().radius(8.0).fill(t.well).child(frame))
    }

    fn movement(&self, next: &Self) -> String {
        let mut count = 0;
        let mut shift = 0.0_f32;
        for (a, b) in self.children.iter().zip(&next.children) {
            if a != b {
                count += 1;
                shift = shift.max((a[0] - b[0]).hypot(a[1] - b[1]));
            }
        }
        let distance = super::fmt_px(shift);
        match count {
            0 => tr!("No items move at this size. Extra space will no longer be distributed.").to_owned(),
            1 if shift > 0.0 => tr!("One item moves {{0}}. The minimum gap becomes a fixed gap.", distance),
            n if shift > 0.0 => tr!("{{0}} items change, moving up to {{1}}. The minimum gap becomes a fixed gap.", n, distance),
            1 => tr!("One item resizes. The minimum gap becomes a fixed gap.").to_owned(),
            n => tr!("{{0}} items resize. The minimum gap becomes a fixed gap.", n),
        }
    }
}

impl Editor {
    pub fn preview_wrap(&mut self) {
        if !self.gesture.is_idle() || self.canvas_text.is_some() || self.prototype.is_some() || self.layout_preview.is_some() {
            return;
        }
        match self.wrap_plan() {
            Ok(preview) => self.layout_preview = Some(preview),
            Err(error) => self.status = Some(error),
        }
    }

    pub fn align_layout(&mut self, db: &Db, main: &str, cross: Option<&str>) {
        let mut styles = BTreeMap::from([("justify-content".to_owned(), Some(main.to_owned()))]);
        if let Some(cross) = cross {
            styles.insert("align-items".into(), Some(cross.to_owned()));
        }
        if !self.target_style().is_some_and(|s| distributed(s.justify_content)) || main.starts_with("space-") {
            self.set_styles(db, styles, "Align");
            return;
        }
        match self.fixed_gap_plan(styles) {
            Ok(preview) => self.layout_preview = Some(preview),
            Err(error) => self.status = Some(error),
        }
    }

    fn fixed_gap_plan(&self, styles: BTreeMap<String, Option<String>>) -> Result<Preview, String> {
        let target = self.style_target().ok_or("Select a flex container.")?;
        let current = self.effective("align-items").unwrap_or("stretch");
        let cross = styles.get("align-items").cloned().flatten().filter(|value| value != current)
            .map(|value| (current.replace('-', " "), value.replace('-', " ")));
        let ops = self.inspector_style_operations(&self.doc, &target, styles)?;
        if ops.is_empty() { return Err("The spacing is already fixed.".into()); }
        let transaction = Transaction::new("Use fixed spacing", ops);
        let next = self.doc.apply(&transaction).map_err(|e| e.to_string())?.document;
        let (_, layout) = sheet_render::lay_out(&next, &self.page, &self.images);
        let before = Diagram::measure(&self.layout, &target)?;
        let after = Diagram::measure(&layout, &target)?;
        let gap = self.effective(self.main_gap()).unwrap_or("0px");
        let mode = self.effective("justify-content").unwrap_or("distributed").replace('-', " ");
        Ok(Preview {
            version: self.version,
            selection: self.ordered_selection(),
            transaction,
            wrapper: None,
            summary: match &cross {
                Some((_, to)) => tr!("Change “{{0}}” to a fixed {{1}} gap and align items “{{2}}”", mode, gap, to),
                None => tr!("Change “{{0}}” to a fixed {{1}} gap", mode, gap),
            },
            detail: match &cross {
                Some((from, to)) => tr!("{{0}} Cross-axis alignment changes from “{{1}}” to “{{2}}”.", before.movement(&after), from, to),
                None => before.movement(&after),
            },
            before: Some(before),
            after,
        })
    }

    pub fn apply_layout_preview(&mut self, db: &Db) {
        let Some(preview) = self.layout_preview.take() else { return };
        if preview.version != self.version || preview.selection != self.ordered_selection() || !self.gesture.is_idle() {
            self.status = Some("The layout changed. Preview it again before applying.".into());
            return;
        }
        if let Some(inverse) = self.commit_with_assets(db, &preview.transaction, &[], false) {
            self.record_undo(inverse);
            if let Some(wrapper) = preview.wrapper { self.select(Some(wrapper)); }
        }
    }
}

pub(crate) fn wrap_button(t: &Theme, keys: &crate::shortcuts::Bindings) -> El {
    secondary(t, "selection/auto-layout", tr!("Wrap in auto layout"))
        .help(keys.hint(crate::Command::Wrap, tr!("Wrap in auto layout")))
        .on_press(|s: &mut App| s.with_editor(|e, _| e.preview_wrap()))
}

pub(crate) fn preview_dialog(t: &Theme, preview: &Preview) -> El {
    let dismiss = |s: &mut App| {
        if let Some(e) = s.editor_mut() { e.layout_preview = None; }
    };
    let (title, action) = if preview.wrapper.is_some() { (tr!("Wrap in auto layout"), tr!("Wrap")) } else { (tr!("Use fixed spacing"), tr!("Use fixed spacing")) };
    let diagrams = if let Some(before) = &preview.before {
        row().gap(12.0).child(before.view(t, 170.0, tr!("Current"))).child(preview.after.view(t, 170.0, tr!("Preview")))
    } else {
        preview.after.view(t, 352.0, tr!("Preview"))
    };
    let body = col().key("layout-preview/content").role("dialog").label(title).modal(true, dismiss)
        .w(388.0).padding(18.0).gap(12.0)
        .child(label(title, ty::TITLE, t.ink))
        .child(label(preview.summary.clone(), ty::MEDIUM, t.ink).w_full().wrap())
        .child(diagrams)
        .child(label(preview.detail.clone(), ty::SM, t.muted_fg).w_full().wrap())
        .child(row().w_full().items_center().gap(8.0).child(el().grow(1.0))
            .child(ghost(t, "layout-preview/cancel", tr!("Cancel")).on_press(dismiss))
            .child(primary(t, "layout-preview/apply", action).autofocus()
                .on_press(|s: &mut App| s.with_editor(|e, db| e.apply_layout_preview(db)))));
    modal(t, "layout-preview", body, dismiss)
}
