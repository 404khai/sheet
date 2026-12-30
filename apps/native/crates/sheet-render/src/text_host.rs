//! Layout's text and image questions, answered by Rune's shaper.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use rune::text::{Alignment, BrokenParagraph, Span, SpanBox, SpanBoxRun, SpanStyle, TextDecoration};
use rune::{Color, Family, TextStyle};
use sheet_css::{Length, Rgba};
use sheet_css::style::{DecorationLine, TextDetail, WordBreak};
use sheet_layout::text::InlineBox;
use sheet_layout::{Host, TextRun};

const FIT_SLACK: f32 = 1.0 / 256.0;

fn fit_width(w: f32) -> f32 {
    if w > 0.0 && w.is_finite() { w + FIT_SLACK } else { w }
}

pub fn paint_width(w: f32, scale: f32) -> f32 {
    if w > 0.0 && scale > 0.0 { (fit_width(w) - FIT_SLACK / scale).max(0.0) } else { w }
}

/// CSS colour (straight sRGB) → Rune colour (linear sRGB).
pub fn color(c: Rgba) -> Color {
    use rune::color::srgb_decode;
    Color { r: srgb_decode(c.r.clamp(0.0, 1.0)), g: srgb_decode(c.g.clamp(0.0, 1.0)), b: srgb_decode(c.b.clamp(0.0, 1.0)), a: c.a.clamp(0.0, 1.0) }
}

/// Families are `&'static str` in Rune; designs use a handful, so each name is leaked once.
fn intern(name: &str) -> &'static str {
    static NAMES: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    let mut guard = match NAMES.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(s) = map.get(name) {
        return s;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    map.insert(name.to_owned(), leaked);
    leaked
}

#[cfg(target_os = "macos")]
const UI_FONT: Family = Family::Named("System Font");
#[cfg(not(target_os = "macos"))]
const UI_FONT: Family = Family::Sans;

/// The generic families and system aliases Rune draws with a system slot, not by name.
pub(crate) fn system_family(name: &str) -> Option<Family> {
    match name.to_ascii_lowercase().as_str() {
        "monospace" | "ui-monospace" => Some(Family::SystemMono),
        "sans-serif" => Some(Family::Sans),
        "system-ui" | "-apple-system" | "blinkmacsystemfont" | "ui-sans-serif" => Some(UI_FONT),
        _ => None,
    }
}

fn resolve_family(css: &str) -> Family {
    let mut named = Vec::new();
    for part in sheet_css::tokens::split_top(css, ',') {
        let p = part.trim().trim_matches(['"', '\'']).trim();
        let slot = system_family(p).or_else(|| {
            matches!(p.to_ascii_lowercase().as_str(), "sfmono-regular" | "menlo" | "monaco" | "consolas").then_some(Family::SystemMono)
        });
        if let Some(slot) = slot {
            if named.is_empty() { return slot; }
            if let Family::Named(system) = slot { named.push(system.to_owned()); }
            break;
        }
        match p.to_ascii_lowercase().as_str() {
            "" => {}
            "allo" => named.push("Allo Variable".to_owned()),
            "inter" => named.push(crate::fonts::CANVAS_INTER.to_owned()),
            _ => named.push(p.to_owned()),
        }
    }
    if named.is_empty() { Family::Sans } else { Family::Named(intern(&named.join(", "))) }
}

/// A CSS `font-family` list → Rune's family: generic names to Rune's slots, the rest by name.
pub fn family(css: &str) -> Family {
    match css {
        "" | "sans-serif" => return Family::Sans,
        "system-ui" | "-apple-system" | "ui-sans-serif" => return UI_FONT,
        "monospace" | "ui-monospace" => return Family::SystemMono,
        _ => {}
    }
    thread_local! {
        static FAMILIES: RefCell<HashMap<String, Family>> = RefCell::new(HashMap::new());
    }
    FAMILIES.with_borrow_mut(|cache| {
        if let Some(&fam) = cache.get(css) {
            return fam;
        }
        let fam = resolve_family(css);
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(css.to_owned(), fam);
        fam
    })
}

fn alignment(run: &TextRun) -> Alignment {
    use sheet_css::style::TextAlign;
    match run.align {
        TextAlign::Start => Alignment::Start,
        TextAlign::Center => Alignment::Center,
        TextAlign::End => Alignment::End,
        TextAlign::Justify => Alignment::Justify,
        TextAlign::Left => Alignment::Left,
        TextAlign::Right => Alignment::Right,
    }
}

/// The paragraph direction the run lays out in: its container's `direction`, never guessed
/// from the text, so a Hebrew line in a left-to-right box starts at the left as in a browser.
pub fn text_dir(run: &TextRun) -> rune::text::TextDir {
    rune::text::TextDir::Fixed(if run.direction.is_rtl() { rune::text::Flow::Rtl } else { rune::text::Flow::Ltr })
}

pub fn style(run: &TextRun) -> TextStyle {
    let b = &run.base;
    let mut s = TextStyle::new(b.size.max(1.0), b.weight).family(family(&b.family)).lh(b.line_height.max(1.0)).tracking(b.letter_spacing);
    if b.italic {
        s = s.italic();
    }
    if let Some(features) = &b.features {
        s = s.intern_features(features);
    }
    s
}

/// Sets text drawing `run` in a box `w` wide, `zoom` times its size, to break and align its lines as
/// the run does.
pub fn paragraph(mut t: rune::El, run: &TextRun, w: f32, zoom: f32) -> rune::El {
    use sheet_css::style::TextAlign;
    if run.base.fixed_lines {
        t = t.line_height_mode(rune::text::LineHeightMode::Absolute);
    }
    if let Some(detail) = run.detail.as_deref() {
        let indent = detail.indent_in(w) * zoom;
        if indent != 0.0 {
            t = t.text_indent(indent);
        }
        if run.wrap && detail.wrapping() != WordBreak::Normal {
            t = t.wrap_anywhere();
        }
    }
    t = t.dir(if run.direction.is_rtl() { rune::Direction::Rtl } else { rune::Direction::Ltr });
    match run.logical_align() {
        TextAlign::Center => t.align(rune::Align::Center),
        TextAlign::End => t.align(rune::Align::End),
        TextAlign::Justify => t.justify(),
        TextAlign::Start | TextAlign::Left | TextAlign::Right => t,
    }
}

/// Lines under and through the text, when plain underlines can't show them.
pub(crate) fn decorations(run: &TextRun, w: f32, tint: Option<Color>) -> Vec<TextDecoration> {
    let (below, above) = split_decorations(run, w, tint);
    below.into_iter().chain(above).collect()
}

fn split_decorations(run: &TextRun, w: f32, tint: Option<Color>) -> (Vec<TextDecoration>, Vec<TextDecoration>) {
    use sheet_css::style::LineStyle;
    let plain = |detail: &Option<Arc<TextDetail>>| detail.as_deref().is_none_or(|d| d.line == DecorationLine::default());
    let lined = run.line_through || run.overline || run.spans.iter().any(|s| s.line_through || s.overline);
    if !lined && plain(&run.detail) && run.spans.iter().all(|s| plain(&s.detail)) {
        return (Vec::new(), Vec::new());
    }
    // Rune shifts a line from where the font puts it; CSS measures from the baseline.
    let shift = |by: f32| {
        by - with_review_text(run, f32::MAX, |layout, _| {
            layout.shaped.font_metrics.first().map_or(2.0, |m| if m.underline_offset < 0.0 { (-m.underline_offset).max(1.0) } else { 2.0 })
        })
    };
    let draw = |range: std::ops::Range<usize>, kind: TextDecoration, detail: Option<&Arc<TextDetail>>, ink: Rgba| {
        let line = detail.map(|d| d.line).unwrap_or_default();
        let ink = color(line.color.unwrap_or(ink));
        let mut out = kind.with_range(range).color(tint.map_or(ink, |t| t.alpha(t.a * ink.a)));
        out = match line.style {
            LineStyle::Solid => out,
            LineStyle::Double => out.double(),
            LineStyle::Dotted => out.dotted(),
            LineStyle::Dashed => out.dashed(),
            LineStyle::Wavy => out.wavy(),
        };
        if let Some(thickness) = line.thickness {
            out = out.thickness(thickness);
        }
        match line.offset {
            Some(offset) if out.decoration_line() == rune::text::DecorationLine::Underline => out.offset(shift(offset)),
            _ => out,
        }
    };
    let mut breaks: Vec<usize> = run.text.match_indices('\n').map(|(at, _)| at + 1).collect();
    if run.wrap {
        with_review_text(run, w, |layout, _| breaks.extend((0..layout.len()).filter_map(|i| Some(layout.get(i)?.text_range().end))));
        breaks.sort_unstable();
        breaks.dedup();
    }
    let mut below = Vec::new();
    let mut above = Vec::new();
    let mut add = |range: std::ops::Range<usize>, under: bool, over: bool, through: bool, detail: Option<&Arc<TextDetail>>, ink: Rgba| {
        // Line by line, or a line would run on under the space or break that ends it.
        let mut start = range.start;
        for end in breaks.iter().copied().filter(|&at| at > range.start && at < range.end).chain([range.end]) {
            let line = run.text.get(start..end).unwrap_or_default();
            let kept = if breaks.contains(&end) { line.trim_end_matches([' ', '\n']) } else { line };
            let range = start..start + kept.len();
            start = end;
            if range.is_empty() {
                continue;
            }
            if under {
                below.push(draw(range.clone(), TextDecoration::underline(0..0), detail, ink));
            }
            if over {
                below.push(draw(range.clone(), TextDecoration::overline(0..0), detail, ink));
            }
            if through {
                above.push(draw(range, TextDecoration::strikethrough(0..0), detail, ink));
            }
        }
    };
    // A paragraph decoration crosses style changes, but stops wherever the ink is hidden.
    for range in visible_ranges(run) {
        add(range, run.underline, run.overline, run.line_through, run.detail.as_ref(), run.base.color);
    }
    for s in &run.spans {
        if span_visible(run, s) {
            add(s.start..s.end, s.underline.is_some(), s.overline, s.line_through, s.detail.as_ref().or(run.detail.as_ref()), s.underline.or(s.color).unwrap_or(run.base.color));
        }
    }
    (below, above)
}

/// Whether text styled by `span` paints, inheriting the paragraph's visibility.
pub(crate) fn span_visible(run: &TextRun, span: &sheet_layout::TextSpan) -> bool {
    span.visible.unwrap_or(run.base.visible)
}

/// Contiguous visible byte ranges. Layout emits disjoint spans in order, and only records
/// visibility when it differs from the paragraph's. Ink color (even transparent) is independent.
pub(crate) fn visible_ranges(run: &TextRun) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut at = 0;
    for s in run.spans.iter().filter(|s| s.visible.is_some()) {
        if run.base.visible {
            if at < s.start { ranges.push(at..s.start); }
        } else if let Some(last) = ranges.last_mut().filter(|last| last.end == s.start) {
            last.end = s.end;
        } else {
            ranges.push(s.start..s.end);
        }
        at = s.end;
    }
    if run.base.visible && at < run.text.len() { ranges.push(at..run.text.len()); }
    ranges
}

/// How far vertical text stands from the right edge of its `w`×`h` box.
pub(crate) fn slack(run: &TextRun, [w, h]: [f32; 2]) -> f32 {
    match run.detail.as_deref().map(|d| d.writing) {
        Some(sheet_css::style::Writing::VerticalLr) => w - depth(run, h),
        _ => 0.0,
    }
}

/// How much room the run's lines take across them when they are `length` long.
pub(crate) fn depth(run: &TextRun, length: f32) -> f32 {
    with_review_text(run, length, |_, lines| lines.max(1) as f32 * run.base.line_height)
}

pub fn spans(run: &TextRun) -> Vec<Span> {
    run.spans
        .iter()
        .filter(|s| {
            s.size.is_some()
                || s.weight.is_some()
                || s.color.is_some()
                || s.italic
                || s.underline.is_some()
                || s.visible.is_some()
        })
        .map(|s| {
            let shown = span_visible(run, s);
            let inherited = !run.base.visible && run.underline;
            let mut out = Span::new(s.start, s.end);
            out.size = s.size;
            out.weight = s.weight;
            out.color = if !shown {
                Some(color(Rgba::TRANSPARENT))
            } else if !run.base.visible {
                Some(color(s.color.unwrap_or(run.base.color)))
            } else {
                s.color.map(color)
            };
            out.italic = s.italic;
            if shown {
                out.underline = s.underline.or_else(|| inherited.then_some(run.base.color)).map(color);
            }
            out
        })
        .collect()
}

/// Raster and vector drawing use the same fallback when Rune can draw plain underlines.
pub(crate) fn marked_spans(run: &TextRun, lines: &[TextDecoration]) -> Vec<Span> {
    let mut marked = spans(run);
    if !lines.is_empty() {
        // The explicit decorations draw every line.
        marked.iter_mut().for_each(|span| span.underline = None);
    } else if run.underline && run.base.visible {
        let ink = color(run.base.color);
        marked.extend(visible_ranges(run).into_iter().map(|r| Span::new(r.start, r.end).underline(ink)));
    }
    marked
}

pub(crate) fn span_styles(run: &TextRun) -> Vec<SpanStyle> {
    // Word spacing is extra room after each space. A span may take away the paragraph's.
    let words = run.spans.iter().map(|s| (s.start..s.end, s.detail.as_deref().or(run.detail.as_deref()), s.letter_spacing))
        .chain([(0..run.text.len(), run.detail.as_deref(), None)]);
    let spaced = words.clone().any(|(_, detail, _)| detail.is_some_and(|d| d.word_spacing != 0.0));
    let words = words.filter(|_| spaced);
    let mut spaces = std::collections::BTreeMap::new();
    for (range, detail, letters) in words {
        for (at, _) in run.text[range.clone()].match_indices([' ', '\u{a0}']) {
            spaces.entry(range.start + at).or_insert(letters.unwrap_or(run.base.letter_spacing) + detail.map_or(0.0, |d| d.word_spacing));
        }
    }
    let spaces = spaces.into_iter().map(|(at, room)| {
        let len = run.text[at..].chars().next().map_or(1, char::len_utf8);
        SpanStyle::new(at, at + len).letter_spacing(room)
    });
    run.spans.iter().filter_map(|span| {
        if span.family.is_none() && span.letter_spacing.is_none() && span.features.is_none() { return None; }
        let mut style = SpanStyle::new(span.start, span.end);
        if let Some(name) = &span.family { style = style.family(family(name)); }
        if let Some(spacing) = span.letter_spacing { style = style.letter_spacing(spacing); }
        if let Some(features) = &span.features { style = style.features_css(features); }
        Some(style)
    }).chain(spaces).collect()
}

/// Whether an inline box of the run holds another.
fn nests(run: &TextRun) -> bool {
    run.boxes.windows(2).any(|pair| pair[0].end > pair[1].start)
}

/// Rune renders one box per byte range. Flatten nested boxes into nonoverlapping runs,
/// keeping each box's padding at its original edges for both layout and painting.
fn box_runs(run: &TextRun) -> Cow<'_, [InlineBox]> {
    if !nests(run) {
        return Cow::Borrowed(&run.boxes);
    }
    let mut edges = BTreeMap::<_, (Vec<_>, f32)>::new();
    for b in &run.boxes {
        edges.entry(b.start).or_default().0.push(b);
        edges.entry(b.end).or_default().1 += run.pads(b)[1];
    }
    let mut active = Vec::new();
    let mut boxes = Vec::new();
    let mut edges = edges.into_iter().peekable();
    while let Some((start, (opening, _))) = edges.next() {
        let Some((end, (_, trailing))) = edges.peek() else { break };
        active.retain(|b: &&InlineBox| b.end > start);
        let leading = opening.iter().map(|b| run.pads(b)[0]).sum();
        active.extend(opening);
        let Some(inner) = active.last() else { continue };
        let mut b = (*inner).clone();
        b.start = start;
        b.end = *end;
        b.pad_left = Length::px(leading);
        b.pad_right = Length::px(*trailing);
        // A hidden inner box still contributes padding. Its background must not obscure the
        // nearest visible owner's, and its own border keeps the inner box's visibility.
        b.background = active.iter().rev().find_map(|b| b.background);
        // All rings in an overlapping run use their original box and padding.
        b.border = None;
        if inner.start != start {
            b.radius[0] = [Length::ZERO; 2];
            b.radius[3] = [Length::ZERO; 2];
        }
        if inner.end != *end {
            b.radius[1] = [Length::ZERO; 2];
            b.radius[2] = [Length::ZERO; 2];
        }
        boxes.push(b);
    }
    Cow::Owned(boxes)
}

/// The radii `b` has in points, or `None` when one of them is a percentage of what it is drawn on.
pub(crate) fn fixed_radii(b: &InlineBox) -> Option<crate::css_geom::Radii> {
    let mut radii = crate::css_geom::Radii::default();
    for (to, [x, y]) in radii.iter_mut().zip(&b.radius) {
        *to = [x.fixed()?.max(0.0), y.fixed()?.max(0.0)];
    }
    Some(radii)
}

/// The boxed inline elements as Rune draws them, by byte range. It rounds each corner evenly and
/// by points: [`box_fragments`] has the others.
pub fn span_boxes(run: &TextRun, decorations: bool) -> Vec<(std::ops::Range<usize>, rune::text::SpanBox)> {
    box_runs(run)
        .iter()
        .map(|b| {
            let [before, after] = run.pads(b);
            let mut sb = rune::text::SpanBox::new().pad_x(before, after).corners(fixed_radii(b).unwrap_or_default().map(|[x, y]| x.min(y)));
            if decorations && let Some(bg) = b.background {
                sb = sb.bg(color(bg));
            }
            if decorations && b.visible && let Some((c, w)) = b.border {
                sb = sb.border(color(c), w);
            }
            (b.start..b.end, sb)
        })
        .collect()
}

/// One part of a boxed inline element: what it has on a line, or a piece of that where text in the
/// other direction comes between. Only the parts with its start and its end have those sides.
pub(crate) struct Fragment<'a> {
    pub inline: &'a InlineBox,
    /// All the element's text on this line.
    pub range: std::ops::Range<usize>,
    pub rect: [f32; 4],
    /// How wide the border and the padding are at the top, right, bottom and left.
    pub border: [f32; 4],
    pub padding: [f32; 4],
    pub corners: [[f32; 2]; 4],
}

/// The parts of the `wanted` inline elements, line by line and outer ones first, in the
/// coordinates of the shaped text.
fn fragments(run: &TextRun, width: f32, wanted: impl Fn(&InlineBox) -> bool) -> Vec<Fragment<'_>> {
    let wanted: Vec<_> = run.boxes.iter().enumerate().filter(|(_, b)| wanted(b)).map(|(i, b)| {
        // Inline boxes are ordered outermost first at a shared start. Shaping uses
        // their combined padding; an inner box begins after its ancestors' padding.
        let ancestors = || run.boxes[..i].iter().filter(|outer| outer.start <= b.start && outer.end >= b.end);
        let leading = ancestors().filter(|outer| outer.start == b.start).map(|outer| run.pads(outer)[0]).sum::<f32>();
        let trailing = ancestors().filter(|outer| outer.end == b.end).map(|outer| run.pads(outer)[1]).sum::<f32>();
        (b, leading, trailing)
    }).collect();
    if wanted.is_empty() { return Vec::new(); }

    let flat = box_runs(run);
    // Rune rounds the corners at the start and the end of a box. Each on its own tells the side it
    // is on, which depends on the direction of the text there.
    let probe = |start: bool| flat.iter().map(|b| {
        let [before, after] = run.pads(b);
        SpanBoxRun {
            start: b.start as u32,
            end: b.end as u32,
            style: SpanBox::new().pad_x(before, after).bg(Color::WHITE).corners([1.0; 4]).with_open_edges(!start, start),
        }
    }).collect::<Vec<_>>();
    let (starts, ends) = (probe(true), probe(false));
    let align = alignment(run);
    let style = style(run);
    with_box_layout(run, &spans(run), style, &starts, Some(width), align, |layout| {
        let visible = visible_lines(run, layout.len());
        let collect = |probe: &[SpanBoxRun]| {
            let mut pieces = Vec::new();
            rune::text::span_box_decorations_in_lines(layout, 0..visible, probe, style.size, 1.0, [0.0, 0.0], &mut pieces);
            pieces
        };
        // Whether a rounded side of a piece is its right one.
        let at_right = |corners: Option<[f32; 4]>| corners.and_then(|[left, right, ..]| if left > 0.0 { Some(false) } else { (right > 0.0).then_some(true) });
        let mut by_line: Vec<Vec<_>> = vec![Vec::new(); visible];
        for (start, end) in collect(&starts).into_iter().zip(collect(&ends)) {
            let line = start.line_index as usize;
            let Some(slot) = by_line.get_mut(line) else { continue };
            let Some(of) = flat.iter().find(|b| (b.start..b.end).contains(&(start.byte as usize))) else { continue };
            slot.push((start.rect, of, at_right(start.corners), at_right(end.corners)));
        }
        let mut parts = Vec::new();
        for (line, mut pieces) in by_line.into_iter().enumerate() {
            let Some(bytes) = layout.get(line).map(|line| line.text_range()) else { continue };
            pieces.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
            for &(b, leading, trailing) in &wanted {
                let stroke = b.border.map_or(0.0, |(_, width)| width);
                let [before, after] = run.pads(b);
                // Each part, how much of it at the left and the right is its ancestors' padding, and
                // which of its corners are the element's.
                let mut on_line: Vec<(Fragment<'_>, [f32; 2], [bool; 4])> = Vec::new();
                for &([x, y, w, h], of, start, end) in pieces.iter().filter(|(_, of, ..)| of.start < b.end && of.end > b.start) {
                    // Pieces that touch are one part.
                    if on_line.last().is_none_or(|(part, ..)| part.rect[0] + part.rect[2] + 1.0 < x) {
                        on_line.push((Fragment {
                            inline: b,
                            range: bytes.start.max(b.start)..bytes.end.min(b.end),
                            rect: [x, y, w, h],
                            border: [stroke, 0.0, stroke, 0.0],
                            padding: [0.0; 4],
                            corners: [[0.0; 2]; 4],
                        }, [0.0; 2], [false; 4]));
                    }
                    let Some((part, beyond, rounded)) = on_line.last_mut() else { continue };
                    let [left, top, across, down] = part.rect;
                    let (right, bottom, top) = ((left + across).max(x + w), (top + down).max(y + h), top.min(y));
                    part.rect = [left, top, right - left, bottom - top];
                    let start = start.filter(|_| of.start == b.start).map(|right| (right, before, leading));
                    let end = end.filter(|_| of.end == b.end).map(|right| (right, after, trailing));
                    for (right, padding, outer) in start.into_iter().chain(end) {
                        let (side, corners) = if right { (1, [1, 2]) } else { (3, [0, 3]) };
                        part.border[side] = stroke;
                        part.padding[side] += padding;
                        corners.into_iter().for_each(|k| rounded[k] = true);
                        beyond[usize::from(right)] += outer;
                    }
                }
                parts.extend(on_line.into_iter().filter_map(|(mut part, [left, right], rounded)| {
                    part.rect[0] += left;
                    part.rect[2] -= left + right;
                    let [_, _, along, across] = part.rect;
                    // Radii are of the box as it stands on the page, whichever way its text runs.
                    let [w, h] = if run.is_vertical() { [across, along] } else { [along, across] };
                    for (corner, [x, y]) in part.corners.iter_mut().zip(&b.radius).zip(rounded).filter_map(|(corner, own)| own.then_some(corner)) {
                        *corner = [x.resolve(w), y.resolve(h)].map(|r| r.unwrap_or(0.0).max(0.0));
                    }
                    (part.rect[2] > 0.0).then_some(part)
                }));
            }
        }
        parts
    })
}

/// The parts of every boxed inline element in the run's `size` box, in the order they paint.
pub(crate) fn box_fragments(run: &TextRun, size: [f32; 2]) -> Vec<Fragment<'_>> {
    let turned = Turned::of(run, size);
    let mut parts = fragments(run, if turned.is_some() { size[1] } else { size[0] }, |_| true);
    if let Some(turned) = turned {
        for part in &mut parts {
            part.rect = turned.to_box(part.rect);
            for around in [&mut part.border, &mut part.padding] {
                turned.turn(around);
            }
            // Corner radii stay in physical `[rx, ry]` axes from `ComputedStyle::radius`.
            turned.turn(&mut part.corners);
        }
    }
    parts
}

/// Borders that enclose split runs, in the coordinates of the shaped text: their rectangle,
/// corners, color, and width on each side. Rune accepts nonoverlapping span boxes, so these rings
/// paint over the flattened runs.
pub(crate) fn nested_borders(run: &TextRun, width: f32) -> Vec<([f32; 4], [f32; 4], Color, [f32; 4])> {
    if !nests(run) { return Vec::new(); }
    fragments(run, width, |b| b.border.is_some()).into_iter().filter_map(|part| {
        if !part.inline.visible { return None; }
        let (ink, _) = part.inline.border?;
        Some((part.rect, part.corners.map(|[x, y]| x.min(y)), color(ink), part.border))
    }).collect()
}

/// Whether text measured `width` wide holds a word its box must break.
fn breaks_words(run: &TextRun, room: Option<f32>, width: f32) -> bool {
    match (run.breaks(), room) {
        (WordBreak::Normal, _) | (_, None) => false,
        // The narrowest a box may get counts its longest word, except under `anywhere`.
        (WordBreak::BreakWord, Some(room)) => room > 0.0 && width > room + FIT_SLACK * 2.0,
        (WordBreak::Anywhere, Some(room)) => width > room + FIT_SLACK * 2.0,
    }
}

/// Measures with the same span boxes used in painting. Rune's ordinary inline slots do not
/// keep a leading pad with its next glyph or a trailing pad with its previous glyph.
fn measure_layout(run: &TextRun, spans: &[Span], style: TextStyle, width: Option<f32>) -> (f32, f32) {
    let boxes: Vec<_> = span_boxes(run, false).into_iter().map(|(range, style)| SpanBoxRun {
        start: range.start as u32, end: range.end as u32, style,
    }).collect();
    with_box_layout(run, spans, style, &boxes, width, Alignment::Start, |layout| {
        let w = if width.is_some() { layout.width() } else { layout.full_width() };
        (rune::text::text_width(w), rune::text::spec_height(layout, style, 1.0, true))
    })
}

pub(crate) fn with_system<T>(read: impl FnOnce(&mut rune::text::TextSystem) -> T) -> T {
    crate::fonts::register();
    thread_local! {
        static TEXT: std::cell::RefCell<rune::text::TextSystem> = std::cell::RefCell::new(rune::text::TextSystem::default());
    }
    TEXT.with_borrow_mut(|system| {
        system.follow_full_faces();
        system.begin_frame();
        read(system)
    })
}

fn with_box_layout<T>(
    run: &TextRun,
    spans: &[Span],
    style: TextStyle,
    boxes: &[SpanBoxRun],
    width: Option<f32>,
    align: Alignment,
    read: impl FnOnce(&BrokenParagraph) -> T,
) -> T {
    with_scaled_layout(run, spans, style, boxes, width, align, 1.0, |_, layout| read(layout))
}

/// [`with_box_layout`] on a screen with `scale` pixels to a point, which it is measured in.
#[allow(clippy::too_many_arguments)]
fn with_scaled_layout<T>(
    run: &TextRun,
    spans: &[Span],
    style: TextStyle,
    boxes: &[SpanBoxRun],
    width: Option<f32>,
    align: Alignment,
    scale: f32,
    read: impl FnOnce(&rune::text::TextSystem, &BrokenParagraph) -> T,
) -> T {
    use rune::text::{self, TextInput};
    let styles = span_styles(run);
    let unwrapped = [(0, run.text.len() as u32)];
    let spec = TextInput {
        content: &run.text, spans, span_boxes: boxes, style,
        blocks: &[], code_block: text::CodeBlockLayout::DEFAULT, pills: &[], inline_boxes: &[],
        line_widgets: &[], line_layouts: &[], no_wrap_ranges: if run.wrap { &[] } else { &unwrapped }, span_styles: &styles, element_features: &[],
        mono_tab_columns: text::DEFAULT_MONO_TAB_COLUMNS, line_height_mode: if run.base.fixed_lines { text::LineHeightMode::Absolute } else { text::LineHeightMode::Relative },
        text_indent: run.detail.as_deref().map_or(0.0, |d| d.indent_in(width.filter(|w| *w < f32::MAX).unwrap_or(0.0))), hanging_indent: text::HangingIndent::None, shape_key: None, wrap_anywhere: run.wrap && run.breaks() != WordBreak::Normal,
        pretty: false, total_fit: false, redacted: false, masked_display: false, by_line: false, by_paragraph: false,
        word_break: text::WordBreak::Normal, text_box_trim: text::TextBoxTrim::None, text_box_edge: text::TextBoxEdge::TEXT,
        word_spacing: 0.0, font_width: text::FontWidth::NORMAL, font_synthesis: text::FontSynthesis::ALL, balance: false,
        dir: text_dir(run),
        language: None,
    };
    with_system(|system| {
        let layout = system.layout_for_spec(&spec, scale, width.map(|w| fit_width(w) * scale), align);
        read(system, &layout)
    })
}

/// `run` as a line limit shows it: up to the end of its last line, then an ellipsis. `None`
/// when everything fits, or the ellipsis has no room and Rune must trim the line for it.
pub(crate) fn cut_to_limit(run: &TextRun, width: f32) -> Option<TextRun> {
    let limit = run.line_clamp.filter(|_| run.wrap && run.boxes.is_empty() && !run.is_vertical())? as usize;
    let end = with_review_text(run, width, |layout, _| {
        (layout.len() > limit).then(|| layout.get(limit.checked_sub(1)?).map(|line| line.text_range().end))?
    })?;
    let mut cut = run.clone();
    // A line drops the space or the one break that ends it; blank lines before it stay.
    let line = &run.text[..end];
    let end = line.strip_suffix('\n').unwrap_or(line).trim_end_matches(' ').len();
    cut.text.truncate(end);
    cut.text.push('…');
    cut.spans.retain_mut(|span| {
        span.end = span.end.min(end);
        span.start < span.end
    });
    with_review_text(&cut, width, |layout, _| layout.len() <= limit && layout.width() <= fit_width(width)).then_some(cut)
}

/// `run` as it shows in lines `length` long: cut off at its line limit or the end of its line, with
/// an ellipsis that looks like the text it stands for.
pub(crate) fn shown_run(run: &TextRun, length: f32) -> Cow<'_, TextRun> {
    if let Some(cut) = cut_to_limit(run, length) {
        return Cow::Owned(cut);
    }
    let one_line = !run.wrap && run.ellipsis;
    let limit = if one_line { 1 } else { run.line_clamp.filter(|_| run.wrap).map_or(usize::MAX, |n| n.max(1) as usize) };
    // Rune lets a line stick out this much before it trims it.
    const LEEWAY: f32 = 0.5;
    let fits = |run: &TextRun| with_review_text(run, length, |layout, _| layout.len() <= limit && (!one_line || layout.width() <= length + LEEWAY));
    if limit == usize::MAX || fits(run) {
        return Cow::Borrowed(run);
    }
    // Where each letter starts, up to the end of the last line that shows.
    let ends: Vec<usize> = with_review_text(run, length, |layout, _| {
        let end = layout.get(limit.min(layout.len()).saturating_sub(1)).map_or(0, |line| line.text_range().end);
        (0..layout.len().min(limit)).filter_map(|i| layout.get(i)).flat_map(|line| line.glyph_runs()).flat_map(|glyphs| {
            glyphs.clusters().filter(|c| c.raw().is_grapheme_start()).map(|c| c.text_range().start).collect::<Vec<_>>()
        }).chain([end]).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
    });
    let cut = |end: usize| {
        let kept = run.text[..end].trim_end();
        let end = kept.len();
        let mut cut = run.clone();
        cut.text = format!("{kept}…");
        cut.spans.retain_mut(|span| {
            // The ellipsis belongs to what it is the first letter of.
            span.end = if span.end > end { end + '…'.len_utf8() } else { span.end };
            span.start <= end && span.start < span.end
        });
        cut.boxes.retain_mut(|part| {
            part.end = if part.end > end { end + '…'.len_utf8() } else { part.end };
            part.start <= end && part.start < part.end
        });
        cut
    };
    let most = ends.partition_point(|&end| fits(&cut(end)));
    Cow::Owned(cut(ends.get(most.saturating_sub(1)).copied().unwrap_or(0)))
}

/// The lines under and through `run`, in lines `length` long from `origin` on: on a screen with
/// `scale` pixels to a point, which they are measured in and drawn on.
pub(crate) fn rules(run: &TextRun, length: f32, origin: [f32; 2], scale: f32) -> Vec<(rune::text::PaintedDeco, bool)> {
    if !run.underline && !run.overline && !run.line_through && run.spans.iter().all(|s| s.underline.is_none() && !s.overline && !s.line_through) {
        return Vec::new();
    }
    let boxes: Vec<_> = span_boxes(run, false).into_iter().map(|(range, style)| SpanBoxRun {
        start: range.start as u32, end: range.end as u32, style,
    }).collect();
    let (below, above) = split_decorations(run, length, None);
    let styled: Vec<_> = below.iter().chain(&above).cloned().collect();
    let marked = marked_spans(run, &styled);
    with_scaled_layout(run, &spans(run), style(run), &boxes, Some(length), alignment(run), scale, |system, layout| {
        let lines = 0..visible_lines(run, layout.len());
        if styled.is_empty() {
            let mut out = Vec::new();
            system.decorations_with_rings_in_lines(layout, lines, &marked, &[], 0.0, scale, origin, &mut out);
            return out.into_iter().map(|d| (d, false)).collect();
        }
        let mut under_out = Vec::new();
        if !below.is_empty() {
            system.styled_decorations_in_lines(layout, lines.clone(), &marked, &below, color(run.base.color), scale, origin, &mut under_out);
        }
        let mut over_out = Vec::new();
        if !above.is_empty() {
            system.styled_decorations_in_lines(layout, lines, &marked, &above, color(run.base.color), scale, origin, &mut over_out);
        }
        under_out.into_iter().map(|d| (d, false)).chain(over_out.into_iter().map(|d| (d, true))).collect()
    })
}

fn visible_lines(run: &TextRun, count: usize) -> usize {
    if !run.wrap && run.ellipsis { return count.min(1); }
    run.line_clamp.map_or(count, |n| count.min(n as usize))
}

/// Hit tests and highlights use the same shaping and alignment as the canvas renderer.
pub(crate) fn with_review_text<T>(run: &TextRun, width: f32, read: impl FnOnce(&BrokenParagraph, usize) -> T) -> T {
    with_scaled_text(run, width, 1.0, read)
}

/// [`with_review_text`] on a screen with `scale` pixels to a point, which it is measured in: a
/// line of text stands on a whole one of them.
pub(crate) fn with_scaled_text<T>(run: &TextRun, width: f32, scale: f32, read: impl FnOnce(&BrokenParagraph, usize) -> T) -> T {
    let boxes: Vec<_> = span_boxes(run, false).into_iter().map(|(range, style)| SpanBoxRun {
        start: range.start as u32, end: range.end as u32, style,
    }).collect();
    let align = alignment(run);
    with_scaled_layout(run, &spans(run), style(run), &boxes, Some(width), align, scale, |_, layout| {
        read(layout, visible_lines(run, layout.len()))
    })
}

/// How much of `run` shows once it is `cut`: the ellipsis is not part of the text.
fn shown(run: &TextRun, cut: Option<&TextRun>) -> usize {
    cut.map_or(run.text.len(), |cut| cut.text.len() - '…'.len_utf8())
}

/// How a `w`×`h` box turns the lines of its text: `None` when they run across it.
struct Turned {
    left: bool,
    slack: f32,
    size: [f32; 2],
}

impl Turned {
    fn of(run: &TextRun, size: [f32; 2]) -> Option<Self> {
        let detail = run.detail.as_deref().filter(|d| d.is_vertical())?;
        Some(Self { left: detail.writing == sheet_css::style::Writing::SidewaysLr, slack: slack(run, size), size })
    }

    /// Where a point of the box is along and across its lines.
    fn to_lines(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [w, h] = self.size;
        if self.left { [h - y, x] } else { [y, w - self.slack - x] }
    }

    /// Where a rectangle of the lines is in the box.
    fn to_box(&self, [x, y, along, across]: [f32; 4]) -> [f32; 4] {
        let [w, h] = self.size;
        if self.left { [y, h - x - along, across, along] } else { [w - self.slack - y - across, x, across, along] }
    }

    /// Moves what goes around a rectangle of the lines, clockwise from its top or its top left
    /// corner, to where those are in the box.
    fn turn<T>(&self, around: &mut [T; 4]) {
        if self.left { around.rotate_left(1) } else { around.rotate_right(1) }
    }
}

/// UTF-8 cursor offsets in one shaped text run, between two points of its `size` box. Dragging
/// can cross wrapped lines in that run.
pub fn review_text_hits(run: &TextRun, size: [f32; 2], from: [f32; 2], to: [f32; 2]) -> Option<[usize; 2]> {
    let turned = Turned::of(run, size);
    let width = if turned.is_some() { size[1] } else { size[0] };
    let [from, to] = [from, to].map(|p| turned.as_ref().map_or(p, |t| t.to_lines(p)));
    // Painting centers or ends the last line with its ellipsis.
    let cut = cut_to_limit(run, width);
    let shown = shown(run, cut.as_ref());
    let run = cut.as_ref().unwrap_or(run);
    with_review_text(run, width, |layout, visible| {
        let last_line = layout.get(visible.checked_sub(1)?)?;
        let end = last_line.text_range().end.min(shown);
        let at = |[x, y]: [f32; 2]| rune::text::cursor_from_point(layout, x, y).index().min(end);
        Some([at(from), at(to)])
    })
}

/// The rectangles of `start..end` in the run's `size` box, one for each line.
pub fn review_text_boxes(run: &TextRun, size: [f32; 2], start: usize, end: usize) -> Vec<[f32; 4]> {
    if run.text.get(start..end).is_none_or(str::is_empty) {
        return Vec::new();
    }
    let turned = Turned::of(run, size);
    let width = if turned.is_some() { size[1] } else { size[0] };
    // Painting centers or ends the last line with its ellipsis.
    let cut = cut_to_limit(run, width);
    let end = end.min(shown(run, cut.as_ref()));
    if start >= end {
        return Vec::new();
    }
    let run = cut.as_ref().unwrap_or(run);
    with_review_text(run, width, |layout, visible| {
        rune::text::range_boxes(layout, start, end, false).into_iter().filter_map(|(b, line)| {
            let left = b.x0.max(0.0) as f32;
            let right = (b.x1 as f32).min(width);
            let rect = [left, b.y0 as f32, right - left, (b.y1 - b.y0) as f32];
            (line < visible && right > left).then(|| turned.as_ref().map_or(rect, |t| t.to_box(rect)))
        }).collect()
    })
}

/// Rune's measurement with no window: the same shaping the frame will draw with.
pub struct RuneHost<'a> {
    pub images: &'a dyn Fn(&str) -> Option<(f32, f32)>,
}

const MEASURE_CACHE_LEN: usize = 8192;

struct MeasureEntry {
    text: Box<str>,
    family: Arc<str>,
    size: u32,
    weight: u32,
    line_height: u32,
    letter_spacing: u32,
    features: Option<Arc<str>>,
    italic: bool,
    breaks: WordBreak,
    max_width: Option<u32>,
    result: (f32, f32),
}

fn measure_slot(run: &TextRun, max_width: Option<u32>) -> usize {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    run.text.hash(&mut h);
    run.base.family.hash(&mut h);
    run.base.size.to_bits().hash(&mut h);
    run.base.weight.to_bits().hash(&mut h);
    run.base.line_height.to_bits().hash(&mut h);
    run.base.letter_spacing.to_bits().hash(&mut h);
    run.base.features.hash(&mut h);
    run.base.italic.hash(&mut h);
    run.breaks().hash(&mut h);
    max_width.hash(&mut h);
    (h.finish() as usize) & (MEASURE_CACHE_LEN - 1)
}

impl Host for RuneHost<'_> {
    fn measure_text(&mut self, run: &TextRun, max_width: Option<f32>) -> (f32, f32) {
        let max_width = max_width.filter(|_| run.wrap);
        let metric_plain = run.boxes.is_empty() && !run.detail.as_deref().is_some_and(TextDetail::shapes)
            && run.spans.iter().all(|s| s.size.is_none() && s.weight.is_none() && !s.italic && s.family.is_none() && s.letter_spacing.is_none() && s.features.is_none() && s.detail == run.detail);
        if metric_plain {
            let max_bits = max_width.map(f32::to_bits);
            let slot = measure_slot(run, max_bits);
            let size_bits = run.base.size.to_bits();
            let weight_bits = run.base.weight.to_bits();
            let lh_bits = run.base.line_height.to_bits();
            let tracking_bits = run.base.letter_spacing.to_bits();
            thread_local! {
                static CACHE: RefCell<Vec<Option<MeasureEntry>>> = RefCell::new((0..MEASURE_CACHE_LEN).map(|_| None).collect());
            }
            let hit = CACHE.with_borrow(|cache| {
                cache[slot].as_ref().and_then(|e| {
                    (e.size == size_bits
                        && e.weight == weight_bits
                        && e.line_height == lh_bits
                        && e.letter_spacing == tracking_bits
                        && e.features == run.base.features
                        && e.italic == run.base.italic
                        && e.breaks == run.breaks()
                        && e.max_width == max_bits
                        && &*e.text == run.text.as_str()
                        && e.family == run.base.family)
                        .then_some(e.result)
                })
            });
            if let Some(res) = hit {
                return res;
            }
            let style = style(run);
            let (mut w, mut h) = rune::text::measure(&run.text, &[], style, max_width.map(fit_width));
            if breaks_words(run, max_width, w) {
                (w, h) = measure_layout(run, &[], style, max_width);
            }
            let lines = (h / style.line_px()).round().max(1.0);
            let result = (w, h.max(lines * run.base.line_height));
            CACHE.with_borrow_mut(|cache| {
                cache[slot] = Some(MeasureEntry {
                    text: run.text.as_str().into(),
                    family: run.base.family.clone(),
                    size: size_bits,
                    weight: weight_bits,
                    line_height: lh_bits,
                    letter_spacing: tracking_bits,
                    features: run.base.features.clone(),
                    italic: run.base.italic,
                    breaks: run.breaks(),
                    max_width: max_bits,
                    result,
                });
            });
            return result;
        }
        let style = style(run);
        let spans = spans(run);
        let (w, h) = if run.detail.as_deref().is_some_and(TextDetail::shapes) {
            measure_layout(run, &spans, style, max_width)
        } else if run.boxes.is_empty() {
            let mode = if run.base.fixed_lines { rune::text::LineHeightMode::Absolute } else { rune::text::LineHeightMode::Relative };
            let options = rune::text::RichLayoutOptions::new().line_height_mode(mode);
            let size = rune::text::measure_styled(&run.text, &spans, &span_styles(run), style, max_width.map(fit_width), options);
            if breaks_words(run, max_width, size.0) { measure_layout(run, &spans, style, max_width) } else { size }
        } else {
            measure_layout(run, &spans, style, max_width)
        };
        // A CSS line box is the line height even when the font's own extent is smaller.
        let lines = (h / style.line_px()).round().max(1.0);
        (w, h.max(lines * run.base.line_height))
    }
    fn balance_text(&mut self, run: &TextRun, width: f32) -> Option<String> {
        // Browsers leave longer paragraphs alone.
        const MOST_LINES: usize = 6;
        let ends = |width: f32| with_review_text(run, width, |layout, _| {
            // Lines a limit hides count too, or a narrower box would never have more.
            (0..layout.len()).filter_map(|i| layout.get(i)).map(|line| line.text_range().end).collect::<Vec<_>>()
        });
        // Boxes sit on whole pixels, so one that fits its text can be up to half a pixel short.
        // Only the fit allows for that: the lines are drawn at the box's own width.
        if ends(width + 0.5).len() < 2 {
            return None;
        }
        let wrapped = ends(width);
        if !(2..=MOST_LINES).contains(&wrapped.len()) {
            return None;
        }
        let (mut low, mut high) = (width / wrapped.len() as f32 / 2.0, width);
        while high - low > 1.0 {
            let mid = (low + high) / 2.0;
            if ends(mid).len() > wrapped.len() { low = mid } else { high = mid }
        }
        let mut text = run.text.clone();
        let mut lines = ends(high);
        lines.pop();
        for end in lines {
            // A space hangs at the end of its line, so a break in its place moves nothing.
            if text[..end].ends_with(' ') {
                text.replace_range(end - 1..end, "\n");
            }
        }
        Some(text)
    }
    fn limit_height(&mut self, run: &TextRun, max_width: Option<f32>, lines: u32, height: f32) -> f32 {
        let even = lines as f32 * run.base.line_height;
        // Larger text makes its own line taller.
        if height <= even || run.spans.iter().all(|s| s.size.is_none()) {
            return height.min(even);
        }
        let boxes: Vec<_> = span_boxes(run, false).into_iter().map(|(range, style)| SpanBoxRun {
            start: range.start as u32, end: range.end as u32, style,
        }).collect();
        let last = with_box_layout(run, &spans(run), style(run), &boxes, max_width, Alignment::Start, |layout| {
            Some(layout.get((lines as usize).checked_sub(1)?)?.bottom())
        });
        last.map_or(height, |bottom| height.min(bottom.max(even)))
    }
    fn line_count(&mut self, run: &TextRun, width: f32) -> u32 {
        with_review_text(run, width, |layout, _| layout.len().max(1) as u32)
    }
    fn image_size(&mut self, src: &str) -> Option<(f32, f32)> {
        (self.images)(src)
    }
}
