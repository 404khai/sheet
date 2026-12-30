//! The outlines of text inside inline SVGs, which SVG places by itself and not in lines.

use std::collections::HashMap;

use sheet_css::cascade::Source;
use sheet_css::style::{Direction, Display, TextAlign};
use sheet_css::{ComputedStyle, StyledTree};
use sheet_layout::TextRun;
use sheet_layout::text::TextBase;

use super::typeset::{Paragraph, Shape};

/// What the letters of each text node draw.
pub(super) type Letters = HashMap<usize, Vec<Shape>>;

/// Letters in a row, and where they are told to go.
struct Piece {
    node: usize,
    text: String,
    at: [Option<f32>; 2],
    by: [f32; 2],
}

/// Attributes and properties that place letters in ways that aren't followed here, with the values
/// that change nothing.
const PLACED: &[(&str, &[&str])] = &[
    ("rotate", &["0"]), ("textLength", &[]), ("baseline-shift", &["baseline", "0"]), ("dominant-baseline", &["auto", "alphabetic", "baseline"]),
    ("alignment-baseline", &["auto", "alphabetic", "baseline"]), ("writing-mode", &["horizontal-tb", "lr", "lr-tb", "initial"]), ("direction", &["ltr"]),
    ("text-decoration", &["none"]), ("text-decoration-line", &["none"]), ("word-spacing", &["normal", "0", "0px"]),
];

/// Those of them that text also takes from what is around it.
const INHERITED: &[&str] = &["dominant-baseline", "writing-mode", "direction", "word-spacing"];

/// White space of which SVG makes one space. Any other kind, such as one that doesn't break, is a letter.
const SPACES: [char; 4] = [' ', '\t', '\n', '\r'];

/// A length without a unit, in pixels or in letters. A list of them places each letter apart.
fn length(value: &str, s: &ComputedStyle) -> Option<f32> {
    let value = value.trim();
    let number = |v: &str| v.trim().parse::<f32>().ok().filter(|v| v.is_finite());
    match value.strip_suffix("em") {
        Some(ems) => number(ems).map(|v| v * s.font_size),
        None => number(value.strip_suffix("px").unwrap_or(value)),
    }
}

fn collect<'a>(styled: &'a StyledTree, at: usize, value: &impl Fn(usize, &str) -> Option<&'a str>, start: &mut Piece, out: &mut Vec<Piece>) -> Option<()> {
    let node = &styled.nodes[at];
    if node.style.display == Display::None {
        return Some(());
    }
    if !matches!(node.tag(), Some("text" | "tspan" | "a")) {
        return None;
    }
    if PLACED.iter().any(|(name, plain)| value(at, name).filter(|v| !matches!(*v, "" | "inherit" | "unset" | "revert")).is_some_and(|v| !plain.contains(&v))) {
        return None;
    }
    for (k, (to, by)) in [("x", "dx"), ("y", "dy")].into_iter().enumerate() {
        if let Some(v) = value(at, to) {
            start.at[k] = Some(length(v, &node.style)?);
        }
        if let Some(v) = value(at, by) {
            start.by[k] += length(v, &node.style)?;
        }
    }
    for &child in &node.children {
        match &styled.nodes[child].source {
            Source::Text { text, .. } => {
                // Any stretch of white space is one space, and none at the start.
                let mut own = String::new();
                for c in text.chars() {
                    let spaced = own.chars().next_back().or_else(|| out.iter().rev().find_map(|p| p.text.chars().next_back())).is_none_or(|last| last == ' ');
                    match SPACES.contains(&c) {
                        true if spaced => {}
                        true => own.push(' '),
                        false => own.push(c),
                    }
                }
                if !own.is_empty() {
                    out.push(Piece { node: child, text: own, at: std::mem::take(&mut start.at), by: std::mem::take(&mut start.by) });
                }
            }
            _ => collect(styled, child, value, start, out)?,
        }
    }
    Some(())
}

/// The outlines of the `<text>` at `root`, or `None` when something about it can't be followed.
/// `value` reads an attribute or a CSS property of a node.
pub(super) fn outlines<'a>(styled: &'a StyledTree, root: usize, ratio: f32, value: impl Fn(usize, &str) -> Option<&'a str>) -> Option<Letters> {
    // The closest element that sets an effective value counts, ignoring inheritance keywords.
    let closest = |name: &str| {
        std::iter::successors(Some(root), |&at| styled.nodes[at].parent)
            .find_map(|at| value(at, name).filter(|v| !matches!(*v, "" | "inherit" | "unset" | "revert")))
    };
    let followed = |name: &str, v: &str| PLACED.iter().any(|(own, plain)| *own == name && plain.contains(&v));
    let style = &styled.nodes[root].style;
    let detail = style.text.as_deref();
    if INHERITED.iter().any(|name| closest(name).is_some_and(|v| !followed(name, v)))
        || closest("direction").is_none() && style.direction.is_rtl()
        || closest("word-spacing").is_none() && detail.is_some_and(|d| d.word_spacing != 0.0)
        || closest("writing-mode").is_none() && detail.is_some_and(|d| d.is_vertical())
    {
        return None;
    }
    let mut pieces = Vec::new();
    let mut start = Piece { node: root, text: String::new(), at: [Some(0.0); 2], by: [0.0; 2] };
    collect(styled, root, &value, &mut start, &mut pieces)?;
    if let Some(last) = pieces.last_mut() {
        last.text.truncate(last.text.trim_end_matches(SPACES).len());
    }
    let mut out = Letters::new();
    let mut pen = [0.0f32; 2];
    let mut rest = &pieces[..];
    while let Some(first) = rest.first() {
        // Letters are aligned together up to the next that have a place of their own.
        let count = 1 + rest[1..].iter().take_while(|piece| piece.at == [None; 2]).count();
        let (chunk, after) = rest.split_at(count);
        rest = after;
        pen = [first.at[0].unwrap_or(pen[0]), first.at[1].unwrap_or(pen[1])];
        let set: Vec<(&Piece, Paragraph, f32)> = chunk.iter().filter(|piece| !piece.text.is_empty()).map(|piece| {
            let run = TextRun {
                text: piece.text.clone(), base: TextBase::from_style(&styled.nodes[styled.nodes[piece.node].parent.unwrap_or(root)].style),
                spans: Vec::new(), boxes: Vec::new(), block_width: 0.0, align: TextAlign::Start, direction: Direction::Ltr, wrap: false, ellipsis: false,
                line_clamp: None, underline: false, overline: false, line_through: false, detail: None,
            };
            let paragraph = Paragraph::shaped(run, f32::MAX, ratio);
            let width = paragraph.lines.iter().flat_map(|line| &line.clusters).map(|c| c.right).fold(0.0, f32::max);
            (piece, paragraph, width)
        }).collect();
        let whole: f32 = set.iter().map(|(piece, _, width)| piece.by[0] + width).sum();
        let anchor = std::iter::successors(styled.nodes[first.node].parent, |&at| styled.nodes[at].parent).find_map(|at| value(at, "text-anchor"));
        pen[0] -= match anchor {
            Some("middle") => whole / 2.0,
            Some("end") => whole,
            _ => 0.0,
        };
        for (piece, paragraph, width) in set {
            pen = [pen[0] + piece.by[0], pen[1] + piece.by[1]];
            let mut shapes = Vec::new();
            for line in &paragraph.lines {
                for cluster in &line.clusters {
                    shapes.extend(paragraph.shapes(cluster, [pen[0], pen[1] - line.baseline])?);
                }
            }
            out.insert(piece.node, shapes);
            pen[0] += width;
        }
    }
    Some(out)
}
