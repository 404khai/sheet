//! Smart guides: a free-positioned selection catches on its siblings' and parent's edges
//! and centres, visible design grids and ruler guides, and matches the gaps between
//! siblings. Resizing catches only on lines.

use rune::Mods;
use sheet_db::frame_grids::GridKind;
use sheet_model::Node;

use crate::editor::{Editor, Gesture, MIN_SIZE};

/// How close, in screen points, an edge has to come to catch. Dividing by the zoom keeps the
/// pull the same under the pointer: fine detail zoomed in, whole frames zoomed out.
pub const REACH: f32 = 6.0;
pub(crate) const PINK: u32 = 0xff3b7f;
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

/// One of two equal spaces, measured along the row or column in page points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapGuide {
    pub vertical: bool,
    pub at: f32,
    pub from: f32,
    pub to: f32,
}

impl GapGuide {
    pub fn distance(self) -> f32 {
        self.to - self.from
    }
}

/// Layout puts boxes on whole points, so a centre can come to rest this far off its line.
const OFF: f32 = 0.5;

/// Guides are lines, never boxes: they cannot take part in the sibling gap sweep.
#[derive(Clone, Debug, Default, PartialEq)]
struct AxisLines {
    fixed: Vec<f32>,
    squares: Vec<GridStep>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct GridStep {
    origin: f32,
    len: f32,
    step: f32,
}

impl GridStep {
    /// Constant work even for a one-point grid across a very large board.
    fn nearest(self, at: f32) -> f32 {
        self.origin + ((at - self.origin) / self.step).round().clamp(0., (self.len / self.step).floor()) * self.step
    }
}

impl AxisLines {
    fn draw(&self, rect: Rect, axis: usize, mine: &[f32], square: bool, slack: f32, out: &mut Vec<Guide>) {
        let cross = 1 - axis;
        for &at in mine {
            let steps = self.squares.iter().filter(|_| square).map(|s| s.nearest(at));
            for line in self.fixed.iter().copied().chain(steps) {
                if (line - at).abs() <= slack && !out.iter().any(|g| g.vertical == (axis == 0) && g.at == line) {
                    out.push(Guide { vertical: axis == 0, at: line, from: rect[cross], to: rect[cross] + rect[cross + 2] });
                }
            }
        }
    }
}

/// One move's snapping: what was there at the press, and what the layer caught on last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapping {
    rect: Rect,
    siblings: Vec<Rect>,
    parent: Option<Rect>,
    extra: [AxisLines; 2],
    /// Built on the first move past slop, never for a click or resize.
    spaces: Option<[Vec<Spacing>; 2]>,
    /// Page position of the press that started a move, fixed across mid-drag camera pans.
    pub(crate) press: [f32; 2],
    /// Replay the same pointer when a modifier changes without motion.
    last: Option<MovePointer>,
    pub guides: Vec<Guide>,
    pub gaps: Vec<GapGuide>,
}

impl Snapping {
    /// The move to make for a pointer that has travelled `moved` page points.
    fn apply(&mut self, moved: [f32; 2], reach: f32, locked: Option<usize>) -> [f32; 2] {
        self.release();
        let mut rect = self.rect;
        rect[0] += moved[0];
        rect[1] += moved[1];
        // One screen point, in page points: the most a guide may miss by without showing it.
        let slack = (reach / REACH).min(OFF);
        let targets = self.siblings.iter().copied().chain(self.parent);
        let spaces = self.spaces.get_or_insert_with(|| [0, 1].map(|axis| {
            spacings(&self.siblings, axis, self.rect[axis + 2])
        }));
        let mut aligned = [None; 2];
        let mut spaced = [None; 2];
        let mut fallback = [None; 2];
        let mut out = moved;
        for axis in [0, 1] {
            if locked == Some(axis) { continue; }
            let mine = lines(rect, axis);
            let extra = &self.extra[axis];
            let boxes = targets.clone().flat_map(|target| {
                let theirs = lines(target, axis);
                PAIRS.map(|(a, b)| theirs[b] - mine[a])
            });
            let fixed = extra.fixed.iter().flat_map(|&line| mine.map(|at| line - at));
            let landing = |d: f32| (moved[axis] + d).round();
            aligned[axis] = nearest(boxes.chain(fixed), moved[axis], reach, slack).map(landing);
            // Keep the square landing in reserve if a gap loses its overlap.
            if aligned[axis].is_none() {
                let steps = extra.squares.iter().flat_map(|s| mine.map(|at| s.nearest(at) - at));
                fallback[axis] = nearest(steps, moved[axis], reach, slack).map(landing);
            }
            // A line wins a tie. Compare resolved whole-point landings, not unrounded
            // corrections, which can round farther away or differ at fractional zoom.
            let distance = |s: &Spacing| (s.start - rect[axis]).abs();
            spaced[axis] = spaces[axis].iter().copied()
                .filter(|s| distance(s) <= reach && s.overlap(rect, axis).is_some())
                .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                .filter(|s| aligned[axis].is_none_or(|a| {
                    let landing = s.start - self.rect[axis];
                    (landing - moved[axis]).abs() < (a - moved[axis]).abs() || landing == a
                }));
            out[axis] = spaced[axis].map(|s| s.start - self.rect[axis]).or(aligned[axis]).or(fallback[axis]).unwrap_or(moved[axis]);
        }
        rect[0] = self.rect[0] + out[0];
        rect[1] = self.rect[1] + out[1];
        // A catch on the other axis may have taken us out of the row or column.
        // Fall back to the best line rather than drawing a gap through empty space.
        while let Some(axis) = (0..2).find(|&axis| spaced[axis].is_some_and(|s| s.overlap(rect, axis).is_none())) {
            spaced[axis] = None;
            out[axis] = aligned[axis].or(fallback[axis]).unwrap_or(moved[axis]);
            rect[axis] = self.rect[axis] + out[axis];
        }
        for axis in [0, 1] {
            let square = fallback[axis].is_some() && spaced[axis].is_none();
            if aligned[axis].is_some() || spaced[axis].is_some() || square {
                guides(rect, targets.clone(), axis, slack, &mut self.guides);
                self.extra[axis].draw(rect, axis, &lines(rect, axis), square, slack, &mut self.guides);
            }
            if let Some(s) = spaced[axis] && let Some(at) = s.overlap(rect, axis) {
                self.gaps.extend(s.spans.map(|[from, to]| GapGuide { vertical: axis == 1, at, from, to }));
            }
        }
        out
    }

    /// The adjusted resize delta and the target line each dragged edge caught, if any.
    pub fn apply_resize(&self, handle: [i8; 2], delta: [f32; 2], reach: f32) -> ([f32; 2], [Option<f32>; 2]) {
        let start = self.rect;
        // One screen point, in page points: the most a guide may miss by without showing it.
        let slack = (reach / REACH).min(OFF);
        let mut out = delta;
        let mut caught = [None; 2];
        for axis in [0, 1] {
            let h = handle[axis];
            if h == 0 { continue; }
            let at_rest = if h > 0 { start[axis] + start[2 + axis] } else { start[axis] };
            let moving = at_rest + delta[axis];
            let distance = |line: f32| (line - moving).abs();
            let reachable = |&line: &f32| {
                if distance(line) > reach { return false; }
                let candidate = line - at_rest;
                let size = (start[2 + axis] + f32::from(h) * candidate).max(MIN_SIZE).round();
                let final_edge = if h > 0 { start[axis] + size } else { start[axis] + start[2 + axis] - size };
                (final_edge - line).abs() <= slack
            };
            let closest = |&a: &f32, &b: &f32| distance(a).total_cmp(&distance(b));
            let extra = &self.extra[axis];
            let boxes = self.siblings.iter().copied().chain(self.parent).flat_map(|r| lines(r, axis));
            let best = boxes.chain(extra.fixed.iter().copied()).filter(reachable).min_by(closest)
                .or_else(|| extra.squares.iter().map(|s| s.nearest(moving)).filter(reachable).min_by(closest));
            if let Some(line) = best {
                out[axis] = line - at_rest;
                caught[axis] = Some(line);
            }
        }
        (out, caught)
    }

    /// CSS can constrain either dimension. Check the dragged edges and span the guides
    /// using the actual border box from the live layout.
    pub fn guide_resize(&mut self, handle: [i8; 2], caught: [Option<f32>; 2], rect: Option<Rect>, reach: f32) {
        self.release();
        let Some(rect) = rect else { return };
        let slack = (reach / REACH).min(OFF);
        for axis in [0, 1] {
            let Some(line) = caught[axis] else { continue };
            let edge = if handle[axis] > 0 { rect[axis] + rect[2 + axis] } else { rect[axis] };
            if (edge - line).abs() <= slack {
                resize_guides(rect, self.siblings.iter().copied().chain(self.parent), axis, edge, slack, &mut self.guides);
                self.extra[axis].draw(rect, axis, &[line], true, 0., &mut self.guides);
            }
        }
    }

    fn release(&mut self) {
        self.guides.clear();
        self.gaps.clear();
    }

    fn showing(&self) -> bool {
        !self.guides.is_empty() || !self.gaps.is_empty()
    }

    /// An alignment line runs across the caught axis; a gap runs along it.
    pub fn caught(&self, axis: usize) -> bool {
        self.guides.iter().any(|g| g.vertical == (axis == 0)) || self.gaps.iter().any(|g| g.vertical == (axis == 1))
    }
}

/// One guide for each target line the dragged edge of `rect` now shares, joining their boxes.
fn resize_guides(rect: Rect, targets: impl Iterator<Item = Rect>, axis: usize, at: f32, slack: f32, out: &mut Vec<Guide>) {
    let cross = 1 - axis;
    let first = out.len();
    for target in targets {
        for line in lines(target, axis) {
            if (line - at).abs() > slack {
                continue;
            }
            let (from, to) = (
                rect[cross].min(target[cross]),
                (rect[cross] + rect[cross + 2]).max(target[cross] + target[cross + 2]),
            );
            match out[first..].iter_mut().find(|g| (g.at - line).abs() <= 0.01) {
                Some(guide) => (guide.from, guide.to) = (guide.from.min(from), guide.to.max(to)),
                None => out.push(Guide { vertical: axis == 0, at: line, from, to }),
            }
        }
    }
}

/// The two edges and the centre of `r` along `axis`.
fn lines(r: Rect, axis: usize) -> [f32; 3] {
    [r[axis], r[axis] + r[axis + 2] / 2.0, r[axis] + r[axis + 2]]
}

/// Edges pair with either edge; a centre only with a centre.
const PAIRS: [(usize, usize); 5] = [(0, 0), (0, 2), (1, 1), (2, 0), (2, 2)];

/// The correction to the nearest line before rounding. A line that no whole move gets
/// within `slack` of (a half-point centre, zoomed in) is passed over.
fn nearest(corrections: impl Iterator<Item = f32>, moved: f32, reach: f32, slack: f32) -> Option<f32> {
    corrections
        .filter(|d| d.abs() <= reach && ((moved + d).round() - (moved + d)).abs() <= slack)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
}

/// One possible landing place, the two gaps it creates and the band shared by the
/// stationary boxes. Draw both measurements through the middle of the common overlap.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spacing {
    start: f32,
    spans: [[f32; 2]; 2],
    band: [f32; 2],
}

impl Spacing {
    fn overlap(self, rect: Rect, axis: usize) -> Option<f32> {
        let cross = 1 - axis;
        let lo = self.band[0].max(rect[cross]);
        let hi = self.band[1].min(rect[cross] + rect[cross + 2]);
        (lo < hi).then_some((lo + hi) / 2.0)
    }

    /// Keep only clear bands. A label sharing a card's edge can split the sweep
    /// without splitting the gap, so join consecutive bands with identical spans.
    fn push_clear(self, blocked: &mut [(f32, f32)], previous: &mut Option<usize>, out: &mut Vec<Self>) {
        blocked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let [mut from, end] = self.band;
        for (to, next) in blocked.iter().copied().chain([(end, end)]) {
            if from < to {
                if let Some(last) = previous.and_then(|i| out.get_mut(i))
                    && last.band[1] == from && last.start == self.start && last.spans == self.spans
                {
                    last.band[1] = to;
                } else {
                    *previous = Some(out.len());
                    out.push(Self { band: [from, to], ..self });
                }
            }
            from = from.max(next);
        }
    }
}

/// Sweep across rows (or columns) once per drag. Only facing edges with no other
/// edge between them can bound a gap. Track edges rather than whole boxes: a
/// label starting after a card can end before the card's exposed edge.
fn spacings(siblings: &[Rect], axis: usize, size: f32) -> Vec<Spacing> {
    if siblings.len() < 2 { return Vec::new(); }
    let cross = 1 - axis;
    let start = |i: usize| siblings[i][axis];
    let end = |i: usize| start(i) + siblings[i][axis + 2];
    let mut edges: Vec<_> = (0..siblings.len()).flat_map(|i| [(start(i), true, i), (end(i), false, i)]).collect();
    // Touching boxes leave no gap. Sort coincident edges from the narrowest
    // box to the widest, so the active group exposes both extents.
    edges.sort_by(|&(x, is_start, a), &(y, other_start, b)| {
        x.total_cmp(&y).then(is_start.cmp(&other_start))
            .then_with(|| siblings[a][axis + 2].total_cmp(&siblings[b][axis + 2]))
    });
    let mut groups = Vec::with_capacity(edges.len());
    for group in edges.chunk_by(|a, b| a.0 == b.0 && a.1 == b.1) {
        let first = groups.len();
        groups.resize(first + group.len(), first..first + group.len());
    }
    let mut events: Vec<_> = edges.iter().enumerate().flat_map(|(i, &(_, _, id))| {
        let r = siblings[id];
        [(r[cross], i, true), (r[cross] + r[cross + 2], i, false)]
    }).collect();
    events.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut row = std::collections::BTreeSet::<usize>::new();
    let mut since = vec![0; edges.len()];
    let mut previous_bands = vec![[None; 3]; edges.len()];
    let mut out = Vec::new();
    let mut blocked = Vec::new();
    for (now, &(at, i, entering)) in events.iter().enumerate() {
        // Only this edge group and its predecessor can gain or lose a gap.
        let previous = row.range(..groups[i].start).next_back().copied();
        for left in previous.into_iter().chain([i]) {
            let group = groups[left].clone();
            let opened = std::mem::replace(&mut since[group.start], now);
            let from = events[opened].0;
            if from >= at || edges[left].1 { continue; }
            let Some(&right) = row.range(group.end..).next() else { continue };
            let (x, true, _) = edges[right] else { continue };
            let gap = x - edges[left].0;
            if gap <= OFF { continue; }
            // The narrowest pair suffices for containment. When extending,
            // measure from the outside edge of the widest box on that side.
            let extents = |edge: usize| {
                let mut boxes = row.range(groups[edge].clone()).map(|&j| edges[j].2);
                let inner = boxes.next()?;
                Some((inner, boxes.next_back().unwrap_or(inner)))
            };
            let Some((a, outer_a)) = extents(left) else { continue };
            let Some((b, outer_b)) = extents(right) else { continue };

            // A sibling can cover the gap or the proposed landing in just part
            // of this band. A backdrop containing the whole arrangement has
            // neither edge strictly inside it, so it never obstructs the row.
            let [split, forward, backward] = &mut previous_bands[group.start];
            let mut add = |x: f32, spans: [[f32; 2]; 2], previous: &mut Option<usize>| {
                let lo = x.min(start(a));
                let hi = (x + size).max(end(b));
                blocked.clear();
                let first = edges.partition_point(|&(p, ..)| p <= lo);
                let last = edges.partition_point(|&(p, ..)| p < hi);
                let obstructs = |edge: usize| {
                    let (_, is_start, j) = edges[edge];
                    if !is_start && start(j) > lo { return false; } // Already checked at its start.
                    let r = siblings[j];
                    let top = r[cross].max(from);
                    let bottom = (r[cross] + r[cross + 2]).min(at);
                    if top < bottom && spans.into_iter().chain([[x, x + size]]).any(|[l, h]| start(j) < h && end(j) > l) {
                        if top == from && bottom == at { return true; }
                        blocked.push((top, bottom));
                    }
                    false
                };
                // In a grid, avoid scanning the same columns across every row.
                // Any obstacle is still active or left since this gap opened.
                let covered = if now - opened < last - first {
                    let gone = events[opened..now].iter().filter_map(|&(_, j, enter)| {
                        (!enter && (first..last).contains(&j)).then_some(j)
                    });
                    row.range(first..last).copied().chain(gone).any(obstructs)
                } else {
                    (first..last).any(obstructs)
                };
                if !covered {
                    Spacing { start: x, spans, band: [from, at] }.push_clear(&mut blocked, previous, &mut out);
                }
            };
            // Split the space. Don't label unequal gaps if layout has to round.
            let half = (gap - size) / 2.0;
            if half > OFF && half.fract() == 0.0 {
                let x = end(a) + half;
                add(x, [[end(a), x], [x + size, start(b)]], split);
            }
            let after = end(outer_b) + gap;
            add(after, [[end(a), start(b)], [end(outer_b), after]], forward);
            let before = start(outer_a) - gap - size;
            add(before, [[before + size, start(outer_a)], [end(a), start(b)]], backward);
        }
        if entering { row.insert(i); } else { row.remove(&i); }
    }
    out
}

/// One guide for each line `rect` now shares with a target, long enough to join them.
fn guides(rect: Rect, targets: impl Iterator<Item = Rect>, axis: usize, slack: f32, out: &mut Vec<Guide>) {
    let cross = 1 - axis;
    let mine = lines(rect, axis);
    let first = out.len();
    for target in targets {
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

/// Pointer travel in screen points and current pointer position in page points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MovePointer {
    travel: [f32; 2],
    at: [f32; 2],
}

impl Editor {
    /// The drop point follows the axis lock, but not the pull of a nearby guide.
    pub fn preview_move(&mut self, d: &rune::Drag, at: [f32; 2], mods: Mods) -> ([f32; 2], bool) {
        self.steer_move(MovePointer { travel: [d.dx, d.dy], at }, mods)
    }

    /// Return the drop point and whether a guide or a slot needs redrawing.
    fn steer_move(&mut self, pointer: MovePointer, mods: Mods) -> ([f32; 2], bool) {
        let zoom = self.zoom;
        let MovePointer { travel, mut at } = pointer;
        let Gesture::Moving { id, rest, moved, snap, .. } = &mut self.gesture else { return (at, false) };
        let guided = snap.showing();
        snap.last = Some(pointer);
        *moved = [travel[0] / zoom, travel[1] / zoom];
        let locked = mods.shift.then(|| usize::from(travel[0].abs() >= travel[1].abs()));
        if let Some(axis) = locked {
            moved[axis] = 0.0;
            at[axis] = snap.press[axis];
        }
        if !(mods.cmd || mods.ctrl) && travel[0].hypot(travel[1]) > SLOP {
            *moved = snap.apply(*moved, REACH / zoom, locked);
        } else {
            snap.release();
        }
        let (moved, guided) = (*moved, guided || snap.showing());
        self.drag_live.set(moved);
        self.drag_screen.set([moved[0] * zoom, moved[1] * zoom]);
        // A slot takes one layer. Refresh it even if a guide already needs a redraw.
        let single = (rest.is_empty() && !self.slots.is_empty()).then(|| id.clone());
        let changed = single.is_some_and(|id| self.preview_slot_drop(&id, at));
        (at, guided || changed)
    }

    /// Reapply the modifiers at the last pointer move, if the drag is underway.
    pub fn drag_modifiers(&mut self, mods: Mods) {
        match &self.gesture {
            Gesture::Moving { snap: Snapping { last: Some(pointer), .. }, .. } => { self.steer_move(*pointer, mods); }
            Gesture::Resizing { last: Some(delta), .. } => { self.preview_resize_with(*delta, mods.shift, mods.cmd || mods.ctrl); }
            _ => {}
        }
    }

    /// Whether the active move or resize is showing snapping guides.
    pub fn snap_guides_showing(&self) -> bool {
        match &self.gesture {
            Gesture::Moving { snap, .. } | Gesture::Resizing { snap, .. } => snap.showing(),
            _ => false,
        }
    }

    /// What resizing `id`, whose box at the press is `rect`, can catch on: its siblings and,
    /// inside a frame, the frame itself.
    pub fn resize_snapping(&self, id: &str, rect: Rect) -> Snapping {
        let mut snap = self.snapping(&[id]);
        snap.rect = rect;
        snap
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
        let container = parent.or(self.page.as_deref());
        let view = self.padded_view();
        // Only direct children can be targets, so nothing inside a moving subtree
        // can catch the selection. A selected layer left in the flow is not a target either.
        let selected: std::collections::HashSet<_> = ids.iter().copied().chain(self.selection().map(String::as_str)).collect();
        let near_view = |[x, y, w, h]: Rect| {
            view.is_none_or(|[l, t, r, b]| x <= r && x + w >= l && y <= b && y + h >= t)
        };
        let target = |other: &str| {
            if selected.contains(other) || !self.shows(other) { return None; }
            let r = self.displayed_rect(other)?;
            (near_view(r) && r[2] > 0. && r[3] > 0.).then_some(r)
        };
        let siblings = if let Some(near) = view.and_then(|v| self.sibling_candidates(container, v)) {
            near.into_iter().filter(|&i| near_view(self.layout.boxes[i].rect))
                .filter_map(|i| self.styled.nodes[self.layout.boxes[i].styled].node_id())
                .filter_map(target).collect()
        } else if let Some(parent) = container {
            self.index.children(parent).iter().filter_map(|id| target(id)).collect()
        } else {
            self.doc.visible_roots(&None).iter().filter_map(|id| target(id)).collect()
        };
        // The parent contributes alignment lines, never a sibling gap.
        let parent = parent.and_then(|p| self.displayed_rect(p)).filter(|r| r[2] > 0.0 && r[3] > 0.0);
        Snapping { rect, siblings, parent, extra: self.snap_lines(id), ..Default::default() }
    }

    /// View shortcuts can change the targets while the pointer is held still.
    pub(crate) fn refresh_snap_lines(&mut self, mods: Mods) {
        let id = match &self.gesture {
            Gesture::Moving { id, .. } | Gesture::Resizing { id, .. } => id,
            Gesture::Guide { .. } if !self.rulers => {
                self.gesture = Gesture::Idle;
                return;
            }
            _ => return,
        };
        let extra = self.snap_lines(id);
        if let Gesture::Moving { snap, .. } | Gesture::Resizing { snap, .. } = &mut self.gesture {
            snap.extra = extra;
        }
        self.drag_modifiers(mods);
    }

    fn snap_lines(&self, id: &str) -> [AxisLines; 2] {
        let mut extra: [AxisLines; 2] = Default::default();
        if self.prototype.is_some() { return extra; }
        if self.rulers {
            for guide in self.page_guides() {
                extra[usize::from(!guide.vertical)].fixed.push(guide.at);
            }
        }
        if self.layout_grids && !self.frame_grids.is_empty() && let Some(board) = self.enclosing_board(id)
            && board != id && !self.is_selected(&board) && let Some(bounds) = self.displayed_rect(&board)
        {
            for grid in self.frame_grids.visible_grids(&board) {
                if grid.kind == GridKind::Grid {
                    for axis in [0, 1] {
                        extra[axis].squares.push(GridStep {
                            origin: bounds[axis], len: bounds[axis + 2], step: f32::from(grid.spacing),
                        });
                    }
                } else {
                    let axis = usize::from(grid.kind == GridKind::Rows);
                    let bands = crate::frame_grids::bands(grid, bounds[axis + 2]);
                    extra[axis].fixed.extend(bands.into_iter().flatten().map(|edge| bounds[axis] + edge));
                }
            }
        }
        extra
    }

    fn enclosing_board(&self, id: &str) -> Option<String> {
        let mut root = self.top_root(&self.layout, id)?;
        // An added page can itself be the layout root. Its direct children are the boards.
        if self.page.as_ref() == Some(&root) {
            let mut child = id;
            while let Some(parent) = self.doc.nodes.get(child)?.parent_id() {
                if parent == root { break; }
                child = parent;
            }
            root = child.to_owned();
        }
        crate::frame_grids::is_board(self, &root).then_some(root)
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
