//! Smart guides: while a free-positioned layer moves, its edges and centre catch on those of
//! its siblings and its parent, and a guide line shows what it caught on.

use sheet_model::Node;

use crate::editor::{Editor, Gesture};

/// How close, in screen points, an edge has to come to catch. Dividing by the zoom keeps the
/// pull the same under the pointer: fine detail zoomed in, whole frames zoomed out.
pub const REACH: f32 = 6.0;
/// A press that barely travels is a click, which must never move a layer onto a guide.
pub const SLOP: f32 = 3.0;

/// Boxes are `[x, y, w, h]` in page points.
type Rect = [f32; 4];

/// A line to draw: at `at` on one axis, running `from` `to` on the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    pub vertical: bool,
    pub at: f32,
    pub from: f32,
    pub to: f32,
}

/// Layout puts boxes on whole points, so a centre can come to rest this far off its line.
const OFF: f32 = 0.5;

/// One move's snapping: what was there at the press, and what the layer caught on last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapping {
    rect: Rect,
    targets: Vec<Rect>,
    /// How far the pointer has travelled since the press, in screen points.
    travel: [f32; 2],
    pub guides: Vec<Guide>,
}

impl Snapping {
    /// The move to make for a pointer that has travelled `moved` page points.
    pub fn apply(&mut self, moved: [f32; 2], reach: f32) -> [f32; 2] {
        let mut rect = self.rect;
        rect[0] += moved[0];
        rect[1] += moved[1];
        // One screen point, in page points: the most a guide may miss by without showing it.
        let slack = (reach / REACH).min(OFF);
        let caught = [0, 1].map(|axis| nearest(rect, &self.targets, moved[axis], axis, reach, slack));
        let mut out = moved;
        for axis in [0, 1] {
            let Some(whole) = caught[axis] else { continue };
            out[axis] = whole;
            rect[axis] = self.rect[axis] + whole;
        }
        self.guides.clear();
        for axis in [0, 1] {
            if caught[axis].is_some() {
                guides(rect, &self.targets, axis, slack, &mut self.guides);
            }
        }
        out
    }

    pub fn release(&mut self) {
        self.guides.clear();
    }
}

/// The two edges and the centre of `r` along `axis`.
fn lines(r: Rect, axis: usize) -> [f32; 3] {
    [r[axis], r[axis] + r[axis + 2] / 2.0, r[axis] + r[axis + 2]]
}

/// Edges pair with either edge; a centre only with a centre.
const PAIRS: [(usize, usize); 5] = [(0, 0), (0, 2), (1, 1), (2, 0), (2, 2)];

/// The move that catches `rect` on the nearest line, if any. It is a whole number of points,
/// so the preview is exactly what layout draws once saved. A line that no whole move gets
/// within `slack` of (a half-point centre, zoomed in) is passed over.
fn nearest(rect: Rect, targets: &[Rect], moved: f32, axis: usize, reach: f32, slack: f32) -> Option<f32> {
    let mine = lines(rect, axis);
    targets
        .iter()
        .flat_map(|&target| {
            let theirs = lines(target, axis);
            PAIRS.map(|(a, b)| theirs[b] - mine[a])
        })
        .filter(|d| d.abs() <= reach && ((moved + d).round() - (moved + d)).abs() <= slack)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .map(|d| (moved + d).round())
}

/// One guide for each line `rect` now shares with a target, long enough to join them.
fn guides(rect: Rect, targets: &[Rect], axis: usize, slack: f32, out: &mut Vec<Guide>) {
    let cross = 1 - axis;
    let mine = lines(rect, axis);
    let first = out.len();
    for &target in targets {
        let theirs = lines(target, axis);
        for (a, b) in PAIRS {
            if (theirs[b] - mine[a]).abs() > slack {
                continue;
            }
            let (from, to) = (
                rect[cross].min(target[cross]),
                (rect[cross] + rect[cross + 2]).max(target[cross] + target[cross + 2]),
            );
            match out[first..].iter_mut().find(|g| (g.at - theirs[b]).abs() <= 0.01) {
                Some(guide) => (guide.from, guide.to) = (guide.from.min(from), guide.to.max(to)),
                None => out.push(Guide { vertical: axis == 0, at: theirs[b], from, to }),
            }
        }
    }
}

impl Editor {
    /// Moves the dragged layer for the pointer's `travel` since the press, snapping unless
    /// `free`. Returns whether guides are showing or just left, so the view must rebuild.
    pub fn steer_move(&mut self, travel: [f32; 2], free: bool) -> bool {
        let zoom = self.zoom;
        let Gesture::Moving { moved, snap, .. } = &mut self.gesture else { return false };
        let guided = !snap.guides.is_empty();
        snap.travel = travel;
        *moved = [travel[0] / zoom, travel[1] / zoom];
        if !free && travel[0].hypot(travel[1]) > SLOP {
            *moved = snap.apply(*moved, REACH / zoom);
        } else {
            snap.release();
        }
        let (moved, guided) = (*moved, guided || !snap.guides.is_empty());
        self.drag_live.set(moved);
        self.drag_screen.set([moved[0] * zoom, moved[1] * zoom]);
        guided
    }

    /// ⌘ or Ctrl went down or came up while the pointer was still.
    pub fn free_move(&mut self, free: bool) {
        if let Gesture::Moving { snap, .. } = &self.gesture {
            let travel = snap.travel;
            self.steer_move(travel, free);
        }
    }

    /// What moving sibling layers `ids` by their shared bounds can catch on: their parent box and
    /// the other siblings on screen.
    pub fn snapping(&self, ids: &[&str]) -> Snapping {
        let bounds = ids.iter().filter_map(|id| self.displayed_rect(id)).reduce(|a, b| {
            let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
            [x, y, (a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y]
        });
        let (Some(rect), Some(&id)) = (bounds, ids.first()) else { return Snapping::default() };
        let parent = self
            .doc
            .nodes
            .get(id)
            .and_then(Node::parent_id)
            .filter(|p| !self.doc.is_page_node(p));
        let siblings = match parent.or(self.page.as_deref()) {
            Some(parent) => self.index.children(parent).to_vec(),
            None => self.doc.visible_roots(&None),
        };
        let view = self.padded_view();
        let targets = siblings
            .iter()
            .map(String::as_str)
            .filter(|other| !ids.contains(other) && self.shows(other))
            .filter_map(|other| self.displayed_rect(other))
            .filter(|&[x, y, w, h]| {
                view.is_none_or(|[left, top, right, bottom]| x <= right && x + w >= left && y <= bottom && y + h >= top)
            })
            .chain(parent.and_then(|p| self.displayed_rect(p)))
            .filter(|r| r[2] > 0.0 && r[3] > 0.0)
            .collect();
        Snapping { rect, targets, ..Default::default() }
    }

    /// An element the person can see; a guide to anything else would point at nothing.
    fn shows(&self, id: &str) -> bool {
        matches!(self.doc.nodes.get(id), Some(Node::Element(_)))
            && self.styled.by_id.get(id).is_some_and(|&i| {
                let style = &self.styled.nodes[i].style;
                style.visible && style.opacity > 0.001
            })
    }
}

#[cfg(test)]
mod tests;
