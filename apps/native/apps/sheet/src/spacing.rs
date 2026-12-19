//! Spacing handles edit the same longhands as the inspector.

use std::collections::BTreeMap;

use sheet_css::style::{Align, FlexDirection, Position};
use sheet_css::{ComputedStyle, Length};
use sheet_db::Db;

use crate::editor::{Editor, fmt_px};

#[cfg(test)]
mod tests;

pub const PADS: [&str; 4] = ["padding-top", "padding-right", "padding-bottom", "padding-left"];

pub fn distributed(align: Option<Align>) -> bool {
    matches!(align, Some(Align::SpaceBetween | Align::SpaceAround | Align::SpaceEvenly))
}

pub fn is_field(name: &str) -> bool {
    PADS.contains(&name) || matches!(name, "row-gap" | "column-gap")
}

fn padding(style: &ComputedStyle) -> [Length; 4] {
    let p = style.padding;
    [p.top, p.right, p.bottom, p.left]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spacing {
    Pad(usize),
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handle {
    pub key: usize,
    pub kind: Spacing,
    pub hit: [f32; 4],
    pub along_x: bool,
    pub value: f32,
}

#[derive(Clone, Copy)]
pub struct Values {
    pads: [f32; 4],
    gap: f32,
    property: &'static str,
    reverse: bool,
}

fn used(length: Length, reference: f32) -> f32 {
    match length {
        Length::Calc { px, .. } if px != 0.0 => px,
        _ => length.resolve(reference).unwrap_or(0.0),
    }.max(0.0)
}

fn overlaps([x, y, w, h]: [f32; 4], [a, b, c, d]: [f32; 4]) -> bool {
    a < x + w && x < a + c && b < y + h && y < b + d
}

impl Editor {
    pub fn padding_side_value(&self, name: &str) -> String {
        let Some(side) = PADS.iter().position(|&key| name == key) else { return String::new() };
        self.target_style().and_then(|s| padding(s)[side].fixed()).map(|v| v.to_string())
            .or_else(|| self.inspection.declared.get(name).map(|s| sheet_css::cascade::split_important(s).0))
            .unwrap_or_default()
    }

    pub fn spacing_scrub_start(&self, name: &str) -> Option<f32> {
        if let Some(side) = PADS.iter().position(|&key| name == key) {
            return Some(self.spacing_values()?.pads[side]);
        }
        let s = self.target_style()?;
        let frame = &self.layout.boxes[*self.layout.by_node.get(self.selected.as_ref()?)?];
        match name {
            "row-gap" => Some(used(s.row_gap, frame.content_size.1)),
            "column-gap" => Some(used(s.column_gap, frame.content_size.0)),
            _ => None,
        }
    }

    fn spacing_values(&self) -> Option<Values> {
        let id = self.selected.as_deref()?;
        let element = self.doc.element(id)?;
        let s = self.target_style()?;
        if !(s.display.is_flex() || s.display.is_grid()) || !self.can_move(id) || self.in_instance.contains(id)
            || !s.transforms().is_empty() || !s.visible || !self.additional_selection.is_empty()
        {
            return None;
        }
        let b = &self.layout.boxes[*self.layout.by_node.get(id)?];
        let parent = element.parent_id.as_ref().and_then(|p| self.layout.by_node.get(p)).copied().unwrap_or(0);
        let parent = &self.layout.boxes[parent];
        let reference = if matches!(s.position, Position::Absolute | Position::Fixed) {
            let border = self.styled.nodes[parent.styled].style.border;
            parent.rect[2] - border.left.used_width() - border.right.used_width()
        } else {
            parent.content_size.0
        };
        let row = matches!(s.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        Some(Values {
            pads: padding(s).map(|length| used(length, reference)),
            gap: if row { used(s.column_gap, b.content_size.0) } else { used(s.row_gap, b.content_size.1) },
            property: self.main_gap(),
            reverse: matches!(s.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse),
        })
    }

    pub fn spacing_handles(&self, [x, y, w, h]: [f32; 4]) -> Vec<Handle> {
        let mut out = Vec::new();
        let Some(v) = self.spacing_values() else { return out };
        let Some(id) = self.selected.as_ref() else { return out };
        let b = &self.layout.boxes[self.layout.by_node[id]];
        let s = &self.styled.nodes[b.styled].style;
        let (iw, ih) = (w - 8.0, h - 8.0);
        if iw < 12.0 || ih < 12.0 { return out; }
        let hit = |cx: f32, cy: f32, along_x| {
            let (tw, th) = if along_x { (12.0, ih.min(28.0)) } else { (iw.min(28.0), 12.0) };
            [x + 4.0 + (cx - x - 4.0 - tw / 2.0).clamp(0.0, iw - tw),
             y + 4.0 + (cy - y - 4.0 - th / 2.0).clamp(0.0, ih - th), tw, th]
        };
        let z = self.zoom;
        const CELL: f32 = 32.0;
        let mut grid: std::collections::HashMap<(i32, i32), Vec<usize>> = std::collections::HashMap::new();
        let cells = |r: [f32; 4]| {
            let x0 = (r[0] / CELL).floor() as i32;
            let x1 = ((r[0] + r[2]) / CELL).floor() as i32;
            let y0 = (r[1] / CELL).floor() as i32;
            let y1 = ((r[1] + r[3]) / CELL).floor() as i32;
            (x0..=x1, y0..=y1)
        };
        let mut try_push = |handle: Handle| {
            let (xs, ys) = cells(handle.hit);
            for cx in xs.clone() {
                for cy in ys.clone() {
                    if grid.get(&(cx, cy)).is_some_and(|ids| ids.iter().any(|&i| overlaps(out[i].hit, handle.hit))) {
                        return;
                    }
                }
            }
            let idx = out.len();
            out.push(handle);
            for cx in xs {
                for cy in ys.clone() {
                    grid.entry((cx, cy)).or_default().push(idx);
                }
            }
        };
        if s.display.is_flex() && !distributed(s.justify_content) {
            let row = v.property == "column-gap";
            let axis = usize::from(!row);
            let cross = 1 - axis;
            let mut kids: Vec<_> = b.children.iter().filter_map(|&i| {
                let child = &self.layout.boxes[i];
                let style = &self.styled.nodes[child.styled].style;
                (child.anonymous || (!matches!(style.position, Position::Absolute | Position::Fixed)
                    && style.transforms().is_empty() && style.visible)).then_some(child.rect)
            }).collect();
            kids.sort_by(|a, b| a[cross].total_cmp(&b[cross]).then_with(|| a[axis].total_cmp(&b[axis])));
            let mut lines: Vec<&mut [[f32; 4]]> = Vec::new();
            let mut start = 0;
            let mut line_end = f32::NEG_INFINITY;
            let mut cuts = Vec::new();
            for (idx, rect) in kids.iter().enumerate() {
                if idx > start && rect[cross] >= line_end {
                    cuts.push(idx);
                    start = idx;
                    line_end = rect[cross] + rect[cross + 2];
                } else {
                    line_end = line_end.max(rect[cross] + rect[cross + 2]);
                }
            }
            let mut rest = kids.as_mut_slice();
            let mut prev_cut = 0;
            for cut in cuts {
                let (line, tail) = rest.split_at_mut(cut - prev_cut);
                lines.push(line);
                rest = tail;
                prev_cut = cut;
            }
            if !rest.is_empty() { lines.push(rest); }
            let shared = |a: [f32; 4], c: [f32; 4]| {
                (a[cross].max(c[cross]), (a[cross] + a[cross + 2]).min(c[cross] + c[cross + 2]))
            };
            let mut key_seq = 0usize;
            for line in lines {
                line.sort_by(|a, b| a[axis].total_cmp(&b[axis]));
                for (k, &a) in line.iter().enumerate() {
                    let end = a[axis] + a[axis + 2];
                    let mut next = None;
                    for &c in &line[k + 1..] {
                        if c[axis] - end > v.gap + 0.1 { break; }
                        let (lo, hi) = shared(a, c);
                        if hi > lo {
                            next = Some((c, lo, hi));
                            break;
                        }
                    }
                    let Some((c, lo, hi)) = next else { key_seq += 1; continue };
                    if (c[axis] - end - v.gap).abs() > 0.1 { key_seq += 1; continue; }
                    let main = (end + c[axis]) * z / 2.0;
                    let mid = (lo + hi) * z / 2.0;
                    let rect = if row { hit(main, mid, true) } else { hit(mid, main, false) };
                    try_push(Handle { key: 4 + key_seq, kind: Spacing::Gap, hit: rect, along_x: row, value: v.gap });
                    key_seq += 1;
                }
            }
        }
        let [pt, pr, pb, pl] = v.pads;
        let border = s.border;
        for (side, (cx, cy)) in [
            (x + w / 2.0, y + (border.top.used_width() + pt / 2.0) * z),
            (x + w - (border.right.used_width() + pr / 2.0) * z, y + h / 2.0),
            (x + w / 2.0, y + h - (border.bottom.used_width() + pb / 2.0) * z),
            (x + (border.left.used_width() + pl / 2.0) * z, y + h / 2.0),
        ].into_iter().enumerate() {
            let along_x = side % 2 == 1;
            if (along_x && iw < 24.0) || (!along_x && ih < 24.0) { continue; }
            let rect = hit(cx, cy, along_x);
            try_push(Handle { key: side, kind: Spacing::Pad(side), hit: rect, along_x, value: v.pads[side] });
        }
        out
    }

    pub fn begin_spacing(&mut self) {
        if self.gesture.is_idle() { self.spacing_start = self.spacing_values(); }
    }

    pub fn drag_spacing(&mut self, kind: Spacing, delta: f32, mirror: bool) {
        let Some(start) = self.spacing_start else { return };
        let mut styles = BTreeMap::new();
        match kind {
            Spacing::Pad(side) => {
                let grow = if side == 0 || side == 3 { delta } else { -delta };
                let v = (start.pads[side] + grow.round()).max(0.0);
                if v != start.pads[side] {
                    styles.insert(PADS[side].to_owned(), Some(fmt_px(v)));
                    if mirror {
                        styles.insert(PADS[(side + 2) % 4].to_owned(), Some(fmt_px(v)));
                    }
                }
            }
            Spacing::Gap => {
                let grow = if start.reverse { -delta } else { delta };
                let v = (start.gap + grow.round()).max(0.0);
                if v != start.gap { styles.insert(start.property.to_owned(), Some(fmt_px(v))); }
            }
        }
        self.preview_styles(styles);
    }

    pub fn end_spacing(&mut self, db: &Db, cancelled: bool) {
        if self.spacing_start.take().is_none() { return; }
        self.end_style_preview(db, cancelled, "Adjust spacing");
    }
}
