//! A frame drawn from its layout alone: fills, and bars where the words are. It stands in until
//! the artwork is rasterized, and wherever it never will be.

use rune::{Color, Shape};
use sheet_layout::Content;

use crate::editor::Editor;
use crate::theme::Theme;

/// Enough boxes to recognise a screen by at this size.
const BOXES: usize = 160;

/// `id` scaled by `k`, with its corner at the origin.
pub(super) fn sketch(t: &Theme, ed: &Editor, id: &str, k: f32) -> Shape {
    let Some(&root) = ed.layout.by_node.get(id) else { return Shape::new() };
    let [left, top, width, height] = ed.layout.boxes[root].rect;
    let (width, height) = (width * k, height * k);
    let mut shape = Shape::with_capacity(BOXES);
    let mut stack = vec![root];
    let mut seen = 0;
    while let Some(i) = stack.pop() {
        let b = &ed.layout.boxes[i];
        let style = &ed.styled.nodes[b.styled].style;
        if !b.anonymous && (!style.visible || style.opacity <= 0.05) { continue; }
        stack.extend(b.children.iter().rev());
        // Never paint past the frame, which is cropped to its box.
        let [x, y, w, h] = b.rect;
        let (x, y) = ((x - left) * k, (y - top) * k);
        let (right, bottom) = ((x + w * k).min(width), (y + h * k).min(height));
        let (x, y) = (x.max(0.), y.max(0.));
        let (w, h) = (right - x, bottom - y);
        if !(w >= 0.75 && h >= 0.75) { continue; }
        seen += 1;
        if seen > BOXES { break; }
        if !b.anonymous && style.background_color.is_visible() {
            let radius = style.radius[0][0].fixed().unwrap_or(0.) as f32 * k;
            shape = shape.rounded_rect([x, y, w, h], radius.min(w * 0.5).min(h * 0.5), sheet_render::color(style.background_color));
        } else if i == root {
            shape = shape.rect([x, y, w, h], t.canvas);
        }
        match &b.content {
            Content::Text(run) | Content::Field(run) if !run.is_blank() => {
                shape = words(shape, [x, y, w, h], run.base.size * k, run.base.line_height * k, sheet_render::color(run.base.color));
            }
            Content::Image { .. } => shape = shape.rounded_rect([x, y, w, h], 1., t.muted_fg.alpha(0.22)),
            Content::Svg => shape = shape.rounded_rect([x, y, w, h], (w.min(h) * 0.3).min(3.), t.muted_fg.alpha(0.3)),
            _ => {}
        }
    }
    shape
}

/// One bar per line, about as tall as lowercase letters. The last of several lines is short.
fn words(mut shape: Shape, [x, y, w, h]: [f32; 4], size: f32, line: f32, ink: Color) -> Shape {
    let line = if line.is_finite() && line > 0. { line } else { size * 1.2 }.max(1.5);
    let lines = (h / line).round().clamp(1., 6.);
    let step = h / lines;
    let bar = (size * 0.46).clamp(0.6, step);
    for n in 0..lines as usize {
        let across = if lines > 1. && n + 1 == lines as usize { w * 0.62 } else { w };
        shape = shape.rounded_rect([x, y + step * n as f32 + (step - bar) * 0.5, across, bar], bar * 0.5, ink.alpha(0.5 * ink.a));
    }
    shape
}
