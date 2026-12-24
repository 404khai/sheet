//! Temporary paint state for a committed insertion. The document and layout
//! are final from the first frame, even while their placeholders are visible.

use std::collections::{HashMap, VecDeque};
use rune::time::Instant;

use rune::{Color, Live};
use sheet_layout::Content;

use crate::editor::Editor;

/// Bound the work for a large import. Deeper layers enter with their parent.
const PARTS: usize = 48;
const HOLD: f32 = 0.16;
const FADE: f32 = 0.23;

pub(super) struct Reveal {
    pub started: Instant,
    pub previous_stage: Option<Color>,
    pub stage_alpha: f32,
    pub frames: Vec<String>,
    pub roots: Vec<[f32; 4]>,
    pub parts: Vec<Part>,
    by_id: HashMap<String, usize>,
}

pub(super) struct Part {
    pub rect: [f32; 4],
    pub shape: Shape,
    pub alpha: Live<f32>,
}

pub(super) enum Shape {
    Group,
    Block(f32),
    Text(Vec<[f32; 4]>),
}

impl Reveal {
    pub fn new(ed: &Editor, roots: &[String], started: Instant, previous_stage: Option<Color>) -> Self {
        let mut frames = Vec::new();
        for id in roots {
            if let Some(frame) = ed.top_root(&ed.layout, id) && !frames.contains(&frame) {
                frames.push(frame);
            }
        }
        let mut parts = Vec::new();
        let mut by_id = HashMap::new();
        // Start with the outer boxes, then fill in siblings in document order.
        let mut queue: VecDeque<_> = roots.iter().collect();
        while let Some(id) = queue.pop_front() {
            if parts.len() == PARTS { break; }
            let Some(&index) = ed.layout.by_node.get(id) else { continue };
            let b = &ed.layout.boxes[index];
            let style = &ed.styled.nodes[b.styled].style;
            let [_, _, w, h] = b.rect;
            if !style.visible || style.opacity == 0. || w < 1. || h < 1. { continue; }
            let shape = if b.children.is_empty() || style.background_color.a > 0. {
                Shape::Block(style.radius[0].resolve(w.min(h)).unwrap_or(0.))
            } else if let [child] = b.children.as_slice()
                && let Content::Text(run) = &ed.layout.boxes[*child].content
            {
                // A short heading can occupy a full-width box. Use the actual
                // shaped lines so their alignment and wrapping survive the fade.
                let [x, y, width, height] = ed.layout.boxes[*child].rect;
                let lines = sheet_render::text_host::review_text_boxes(run, [width, height], 0, run.text.len())
                    .into_iter().take(6).map(|[l, t, width, height]| {
                        let (l, t) = (x - b.rect[0] + l, y - b.rect[1] + t);
                        let line = |across: f32| (style.font_size * 0.7).min(across);
                        if run.is_vertical() {
                            [l + (width - line(width)) * 0.5, t, line(width), height]
                        } else {
                            [l, t + (height - line(height)) * 0.5, width, line(height)]
                        }
                    }).collect();
                Shape::Text(lines)
            } else {
                Shape::Group
            };
            by_id.insert(id.clone(), parts.len());
            parts.push(Part { rect: b.rect, shape, alpha: Live::new(0.) });
            let remaining = PARTS.saturating_sub(parts.len() + queue.len());
            queue.extend(ed.index.children(id).iter().filter(|id| ed.doc.element(id).is_some()).take(remaining));
        }
        Self {
            started, previous_stage, stage_alpha: 0., frames, parts, by_id,
            roots: roots.iter().filter_map(|id| ed.displayed_rect(id)).collect(),
        }
    }

    pub fn alpha(&self, id: &str) -> Option<&Live<f32>> {
        Some(&self.parts[*self.by_id.get(id)?].alpha)
    }

    pub fn still_fits(&self, ed: &Editor) -> bool {
        self.by_id.iter().all(|(id, &i)| ed.displayed_rect(id) == Some(self.parts[i].rect))
    }

    /// All parts settle within a single short pass, even for a large subtree.
    pub fn step(&mut self) -> bool {
        let age = self.started.elapsed().as_secs_f32();
        let stagger = (0.30 / self.parts.len().max(1) as f32).min(0.045);
        let opacity = |delay: f32| {
            let p = ((age - HOLD - delay) / FADE).clamp(0., 1.);
            p * p * (3. - 2. * p)
        };
        self.stage_alpha = opacity(0.);
        for (i, part) in self.parts.iter().enumerate() {
            part.alpha.set(opacity(i as f32 * stagger));
        }
        self.stage_alpha >= 1. && self.parts.last().is_none_or(|p| p.alpha.get() >= 1.)
    }
}

impl Drop for Reveal {
    fn drop(&mut self) {
        // Rune may still hold a memoized wrapper when navigation interrupts us.
        for part in &self.parts {
            part.alpha.set(1.);
        }
    }
}
