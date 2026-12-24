//! Constraints for free-positioned layers: how a layer keeps its place when its frame
//! resizes. They are plain CSS on the layer, so exports behave the same way:
//!
//! | Pin    | Horizontal                                  |
//! |--------|---------------------------------------------|
//! | Start  | `left`, `width`                             |
//! | End    | `right`, `width`                            |
//! | Both   | `left`, `right`, no width (stretches)       |
//! | Center | `left: calc(50% + Npx)`, `width`            |
//! | Scale  | `left` and `width` in % of the frame        |
//!
//! and the same with `top` / `bottom` / `height` vertically.

use std::collections::BTreeMap;

use sheet_db::Db;
use sheet_model::Node;

use crate::editor::{Editor, fmt_px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

impl Axis {
    /// `(start, end, size)` properties.
    fn keys(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Axis::X => ("left", "right", "width"),
            Axis::Y => ("top", "bottom", "height"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    Start,
    End,
    Both,
    Center,
    Scale,
}

impl Pin {
    pub const ALL: [Pin; 5] = [Pin::Start, Pin::End, Pin::Both, Pin::Center, Pin::Scale];

    pub fn id(self) -> &'static str {
        match self {
            Pin::Start => "start",
            Pin::End => "end",
            Pin::Both => "both",
            Pin::Center => "center",
            Pin::Scale => "scale",
        }
    }

    pub fn from_id(id: &str) -> Option<Pin> {
        Pin::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn label(self, axis: Axis) -> &'static str {
        match (self, axis) {
            (Pin::Start, Axis::X) => tr!("Left"),
            (Pin::End, Axis::X) => tr!("Right"),
            (Pin::Both, Axis::X) => tr!("Left and right"),
            (Pin::Start, Axis::Y) => tr!("Top"),
            (Pin::End, Axis::Y) => tr!("Bottom"),
            (Pin::Both, Axis::Y) => tr!("Top and bottom"),
            (Pin::Center, _) => tr!("Center"),
            (Pin::Scale, _) => tr!("Scale"),
        }
    }
}

fn set(v: &str) -> Option<String> {
    Some(v.to_owned())
}

/// The pin `styles` express on `axis`.
pub fn read(styles: &sheet_model::Props, axis: Axis) -> Pin {
    let (start, end, size) = axis.keys();
    let has = |k: &str| styles.get(k).is_some_and(|v| !v.trim().is_empty() && v.trim() != "auto");
    let start_v = styles.get(start).map(|v| v.trim()).unwrap_or("");
    if start_v.starts_with("calc(50%") {
        Pin::Center
    } else if start_v.ends_with('%') && styles.get(size).is_some_and(|v| v.trim().ends_with('%')) {
        Pin::Scale
    } else if has(start) && has(end) {
        Pin::Both
    } else if has(end) && !has(start) {
        Pin::End
    } else {
        Pin::Start
    }
}

/// The styles that pin a layer `at` px from its frame's start, `size` px long, in a frame
/// `frame` px long, so it sits exactly where it is now.
pub fn place(axis: Axis, pin: Pin, at: f32, size: f32, frame: f32) -> BTreeMap<String, Option<String>> {
    let (start, end, size_key) = axis.keys();
    let pct = |v: f32| {
        let p = if frame > 0.0 { v / frame * 100.0 } else { 0.0 };
        format!("{}%", (p * 100.0).round() / 100.0)
    };
    let (s, e, z) = match pin {
        Pin::Start => (set(&fmt_px(at)), None, set(&fmt_px(size))),
        Pin::End => (None, set(&fmt_px(frame - at - size)), set(&fmt_px(size))),
        Pin::Both => (set(&fmt_px(at)), set(&fmt_px(frame - at - size)), None),
        Pin::Center => {
            let offset = at - frame / 2.0;
            let calc = if offset < 0.0 { format!("calc(50% - {}px)", -offset) } else { format!("calc(50% + {offset}px)") };
            (Some(calc), None, set(&fmt_px(size)))
        }
        Pin::Scale => (Some(pct(at)), None, Some(pct(size))),
    };
    BTreeMap::from([(start.to_owned(), s), (end.to_owned(), e), (size_key.to_owned(), z)])
}

impl Editor {
    /// The box (page points) a free layer is positioned against: its nearest positioned
    /// ancestor below the page. `None` for a top-level frame.
    pub fn containing_box(&self, id: &str) -> Option<[f32; 4]> {
        let mut cur = self.doc.nodes.get(id).and_then(Node::parent_id).map(str::to_owned);
        while let Some(c) = cur {
            if self.page.as_deref() == Some(c.as_str()) {
                return None;
            }
            let positioned = self.styled.by_id.get(&c).is_some_and(|&i| self.styled.nodes[i].style.position != sheet_css::style::Position::Static);
            if positioned {
                return self.layout.by_node.get(&c).map(|&b| self.layout.boxes[b].rect);
            }
            cur = self.doc.nodes.get(&c).and_then(Node::parent_id).map(str::to_owned);
        }
        None
    }

    /// The selected free layer's pin on `axis`, when it has a frame to pin to.
    pub fn constraint(&self, axis: Axis) -> Option<Pin> {
        let id = self.selected.as_deref()?;
        self.movable(id)?;
        self.containing_box(id)?;
        Some(read(&self.doc.element(id)?.styles, axis))
    }

    /// Pins the selected free layer on `axis`, keeping it where it is now.
    pub fn set_constraint(&mut self, db: &Db, axis: Axis, pin: Pin) {
        let Some(id) = self.selected.clone() else { return };
        let (Some(frame), Some(&b)) = (self.containing_box(&id), self.layout.by_node.get(&id)) else { return };
        let r = self.layout.boxes[b].rect;
        let styles = match axis {
            Axis::X => place(axis, pin, (r[0] - frame[0]).round(), r[2].round(), frame[2].round()),
            Axis::Y => place(axis, pin, (r[1] - frame[1]).round(), r[3].round(), frame[3].round()),
        };
        self.patch_styles(db, &id, styles, "Constraint");
    }

    /// The styles that keep free-positioned layer `id` pinned as it is, `by` page points from
    /// where it is laid out, for the axes not pinned to the start. Unlike [`Self::keep_constraints`]
    /// nothing is rounded, so layers moved together keep their distances.
    pub fn shift_constraints(&self, id: &str, by: [f32; 2], styles: &mut BTreeMap<String, Option<String>>) {
        let (Some(e), Some(frame), Some(&b)) = (self.doc.element(id), self.containing_box(id), self.layout.by_node.get(id)) else { return };
        let r = self.layout.boxes[b].rect;
        for (i, axis) in [Axis::X, Axis::Y].into_iter().enumerate() {
            let pin = read(&e.styles, axis);
            if pin == Pin::Start {
                continue;
            }
            styles.extend(place(axis, pin, r[i] - frame[i] + by[i], r[i + 2], frame[i + 2]));
            if matches!(pin, Pin::End | Pin::Both) {
                // Layout rounds boxes, so an authored offset shifts by itself.
                let (start, end, _) = axis.keys();
                for (key, by) in [(start, by[i]), (end, -by[i])] {
                    let authored = e.styles.get(key).and_then(|v| v.trim().strip_suffix("px")).and_then(|v| v.trim().parse::<f32>().ok());
                    if let Some(at) = authored {
                        styles.insert(key.into(), Some(fmt_px(at + by)));
                    }
                }
            }
        }
    }

    /// Rewrites a move or resize of `id` (raw `left`/`top`/`width`/`height` px in `styles`)
    /// so each axis keeps the pin the layer has. Start-pinned axes stay as they are.
    pub fn keep_constraints(&self, id: &str, styles: &mut BTreeMap<String, Option<String>>) {
        let (Some(e), Some(frame), Some(&b)) = (self.doc.element(id), self.containing_box(id), self.layout.by_node.get(id)) else { return };
        let r = self.layout.boxes[b].rect;
        let px = |k: &str| styles.get(k).and_then(|v| v.as_deref()).and_then(|v| v.trim().strip_suffix("px")).and_then(|v| v.trim().parse::<f32>().ok());
        for (axis, at, size, frame_len) in [(Axis::X, px("left").unwrap_or(r[0] - frame[0]), px("width").unwrap_or(r[2]), frame[2]), (Axis::Y, px("top").unwrap_or(r[1] - frame[1]), px("height").unwrap_or(r[3]), frame[3])] {
            let pin = read(&e.styles, axis);
            if pin != Pin::Start {
                styles.extend(place(axis, pin, at.round(), size.round(), frame_len.round()));
            }
        }
    }
}
