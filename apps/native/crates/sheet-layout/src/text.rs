//! Inline content as one paragraph: text with styled byte ranges, ready for a shaper.

use std::sync::Arc;

use sheet_css::color::Rgba;
use sheet_css::length::Length;
use sheet_css::style::{ComputedStyle, Direction, EffectsStyle, LineHeight, TextAlign, TextDetail, TextTransform, UnicodeBidi, WhiteSpace, WordBreak};

#[derive(Clone, Debug, PartialEq)]
pub struct TextBase {
    pub size: f32,
    pub weight: f32,
    pub family: Arc<str>,
    pub line_height: f32,
    /// The line height is a length, which text of another size on the line shares.
    pub fixed_lines: bool,
    pub letter_spacing: f32,
    /// OpenType features as a `font-feature-settings` list.
    pub features: Option<Arc<str>>,
    pub italic: bool,
    pub color: Rgba,
    pub visible: bool,
}

impl TextBase {
    pub fn from_style(s: &ComputedStyle) -> TextBase {
        TextBase {
            size: s.font_size,
            weight: s.font_weight,
            family: s.font_family.clone(),
            line_height: s.line_height_px(),
            fixed_lines: matches!(s.line_height, LineHeight::Px(_)),
            letter_spacing: s.letter_spacing,
            features: s.opentype_features(),
            italic: s.italic,
            color: s.color,
            visible: s.visible,
        }
    }
}

/// A byte range styled unlike the paragraph's base.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextSpan {
    pub start: usize,
    pub end: usize,
    pub size: Option<f32>,
    pub weight: Option<f32>,
    pub color: Option<Rgba>,
    pub italic: bool,
    pub underline: Option<Rgba>,
    pub overline: bool,
    pub background: Option<Rgba>,
    /// `visibility`, when it differs from the paragraph's.
    pub visible: Option<bool>,
    pub family: Option<String>,
    pub letter_spacing: Option<f32>,
    /// Features layered over the paragraph's, as a `font-feature-settings` list.
    pub features: Option<Arc<str>>,
    pub line_through: bool,
    /// The background fills the letters: its style is `node`'s.
    pub clip_text: bool,
    pub detail: Option<Arc<TextDetail>>,
    /// The node the range came from, for hit testing text back to its layer.
    pub node: Option<String>,
}

/// An inline element drawn as a box around its text: a badge, a chip, `<code>` with padding.
/// Horizontal padding takes room in the line, as CSS gives it; vertical padding and margins
/// take none and are not drawn, so the box is as tall as the text.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineBox {
    pub start: usize,
    pub end: usize,
    /// Percentages are of [`TextRun::block_width`], which resolves them: [`TextRun::pads`].
    pub pad_left: Length,
    pub pad_right: Length,
    pub background: Option<Rgba>,
    /// The left border's colour and width, drawn on every side.
    pub border: Option<(Rgba, f32)>,
    pub visible: bool,
    /// Corner radii: top-left, top-right, bottom-right, bottom-left as `[rx, ry]` pairs.
    /// Percentages are of the box each part of the element draws.
    pub radius: [[Length; 2]; 4],
    pub node: Option<String>,
}

impl InlineBox {
    /// The box an inline element's style draws, or `None` when it draws none (no padding, border,
    /// rounded background or background image), so plain `<b>` and `<em>` stay plain spans.
    pub fn from_style(s: &ComputedStyle) -> Option<InlineBox> {
        // A percentage may come to something once there is a box for it to be of.
        let some = |l: &Length| l.is_size() && l.fixed().is_none_or(|px| px > 0.0);
        let padded = some(&s.padding.left) || some(&s.padding.right);
        let border = (s.border.left.width > 0.0 && s.border.left.style != sheet_css::style::BorderStyle::None && s.border.left.color.is_visible()).then_some((s.border.left.color, s.border.left.width));
        let background = s.box_color();
        let rounded = background.is_some() && s.radius.iter().any(|[x, y]| some(x) && some(y));
        let pictured = s.effects.as_deref().is_some_and(EffectsStyle::has_box_image);
        let split_text = background.is_some() && s.effects.as_deref().is_some_and(|fx| fx.lowest_text_layer().is_some());
        (padded || border.is_some() || rounded || pictured || split_text).then(|| InlineBox {
            start: 0,
            end: 0,
            pad_left: s.padding.left.clone(),
            pad_right: s.padding.right.clone(),
            // Only a visible box supplies ink when nested boxes share a text range.
            background: background.filter(|_| s.visible),
            border,
            radius: s.radius.clone(),
            visible: s.visible,
            node: None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub base: TextBase,
    pub spans: Vec<TextSpan>,
    /// Boxed inline elements, by byte range. Nested elements may overlap until shaping.
    pub boxes: Vec<InlineBox>,
    /// How much room the block around the text has along its lines: what the percentages in the
    /// padding of inline elements are of. 0 while that depends on the text, as CSS counts them then.
    pub block_width: f32,
    pub align: TextAlign,
    /// The paragraph's base direction (bidi level), from the container's `direction`.
    pub direction: Direction,
    pub wrap: bool,
    pub ellipsis: bool,
    pub line_clamp: Option<u32>,
    pub underline: bool,
    pub overline: bool,
    pub line_through: bool,
    pub detail: Option<Arc<TextDetail>>,
}

impl TextRun {
    pub fn is_vertical(&self) -> bool {
        self.detail.as_deref().is_some_and(TextDetail::is_vertical)
    }

    /// How much padding `b` has before and after its text.
    pub fn pads(&self, b: &InlineBox) -> [f32; 2] {
        [&b.pad_left, &b.pad_right].map(|side| side.resolve(self.block_width).unwrap_or(0.0).max(0.0))
    }

    pub fn breaks(&self) -> WordBreak {
        self.detail.as_deref().map_or(WordBreak::Normal, TextDetail::wrapping)
    }

    pub fn is_blank(&self) -> bool {
        self.text.chars().all(|c| c.is_whitespace() || is_bidi_control(c))
    }

    /// `unicode-bidi: plaintext` text, one run per paragraph (newline), each laid out in the
    /// direction of its first strong character, else the container's. An empty paragraph
    /// keeps its line as an empty run.
    pub fn paragraphs(&self) -> Vec<TextRun> {
        let mut out = Vec::new();
        let mut start = 0;
        for end in self.text.match_indices('\n').map(|(i, _)| i).chain([self.text.len()]) {
            let text = &self.text[start..end];
            let clip = |a: usize, b: usize| (a.max(start).min(end) - start, b.max(start).min(end) - start);
            let mut part = TextRun {
                text: text.to_owned(),
                spans: self.spans.iter().filter(|s| s.start < end && s.end > start).map(|s| {
                    let (a, b) = clip(s.start, s.end);
                    TextSpan { start: a, end: b, ..s.clone() }
                }).collect(),
                boxes: self.boxes.iter().filter(|b| b.start < end && b.end > start).map(|b| {
                    let (a, z) = clip(b.start, b.end);
                    InlineBox { start: a, end: z, ..b.clone() }
                }).collect(),
                direction: text.chars().find_map(sheet_css::style::strong_direction).unwrap_or(self.direction),
                ..self.clone()
            };
            part.spans.retain(|s| s.end > s.start);
            part.boxes.retain(|b| b.end > b.start);
            out.push(part);
            start = end + 1;
        }
        out
    }

    /// `align` as `start`, `center`, `end` or `justify` of this paragraph's direction.
    pub fn logical_align(&self) -> TextAlign {
        self.align.logical(self.direction)
    }
}

/// The explicit bidi formatting characters inline elements' `unicode-bidi` adds to a run.
pub fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn stays_in_word(c: char) -> bool {
    is_bidi_control(c)
        || matches!(
            c,
            '_' | '\'' | '\u{2019}'
                | '\u{00AD}' | '\u{061C}' | '\u{200C}'..='\u{200F}' | '\u{2060}'..='\u{2065}' | '\u{FEFF}'
                | '\u{0300}'..='\u{036F}' | '\u{0483}'..='\u{0489}'
                | '\u{0591}'..='\u{05BD}' | '\u{05BF}' | '\u{05C1}'..='\u{05C2}' | '\u{05C4}'..='\u{05C5}' | '\u{05C7}'
                | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E4}' | '\u{06E7}'..='\u{06E8}' | '\u{06EA}'..='\u{06ED}'
                | '\u{0900}'..='\u{0903}' | '\u{093A}'..='\u{094F}' | '\u{0951}'..='\u{0957}' | '\u{0962}'..='\u{0963}'
                | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}'
                | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}' | '\u{E0100}'..='\u{E01EF}'
        )
}

pub fn transform(text: &str, t: TextTransform) -> String {
    match t {
        TextTransform::None => text.to_owned(),
        TextTransform::Upper => text.to_uppercase(),
        TextTransform::Lower => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                    start = false;
                } else {
                    out.push(c);
                    if c.is_alphanumeric() {
                        start = false;
                    } else if !stays_in_word(c) {
                        start = true;
                    }
                }
            }
            out
        }
    }
}

/// Builds a paragraph piece by piece, collapsing white space across pieces as CSS does.
pub struct RunBuilder {
    run: TextRun,
    pending_space: bool,
    /// The styles of the text that wrote the pending space, unless they are the paragraph's.
    space: Option<TextSpan>,
    base_style: ComputedStyle,
    /// What closes the container's own `unicode-bidi: bidi-override` at the end of the run.
    closer: &'static str,
    /// The embeddings, overrides and isolates open here, outermost first. A newline ends a
    /// bidi paragraph and every one of them, so each is reopened after it, as CSS asks.
    open: Vec<&'static str>,
}

impl RunBuilder {
    pub fn new(container: &ComputedStyle) -> RunBuilder {
        RunBuilder {
            run: TextRun {
                text: String::new(),
                base: TextBase::from_style(container),
                spans: Vec::new(),
                boxes: Vec::new(),
                block_width: 0.0,
                align: container.text_align,
                direction: container.direction,
                wrap: !matches!(container.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre),
                ellipsis: container.text_overflow_ellipsis,
                line_clamp: container.line_clamp,
                underline: container.underline,
                overline: container.overline,
                line_through: container.line_through,
                detail: container.text.clone(),
            },
            pending_space: false,
            space: None,
            base_style: container.clone(),
            closer: "",
            open: Vec::new(),
        }
        .with_container_bidi(container)
    }

    /// A block's own `unicode-bidi`: an override reorders all its text; `plaintext` gives each
    /// paragraph the direction of its own text (see [`TextRun::paragraphs`]). Isolation and
    /// embedding change nothing inside a block.
    fn with_container_bidi(mut self, container: &ComputedStyle) -> RunBuilder {
        if matches!(container.unicode_bidi, UnicodeBidi::BidiOverride | UnicodeBidi::IsolateOverride) {
            let open = if container.direction.is_rtl() { "\u{202E}" } else { "\u{202D}" };
            self.run.text.push_str(open);
            self.open.push(open);
            self.closer = "\u{202C}";
        }
        self
    }

    /// A newline, then whatever bidi scopes were open before it, reopened.
    fn newline(&mut self) {
        self.run.text.push('\n');
        for open in &self.open {
            self.run.text.push_str(open);
        }
    }

    /// Writes the pending space, styled as the text it came from.
    fn flush_space(&mut self) {
        if !std::mem::take(&mut self.pending_space) {
            return;
        }
        let start = self.run.text.len();
        self.run.text.push(' ');
        let Some(space) = self.space.take() else { return };
        match self.run.spans.last_mut() {
            Some(last) if last.end == start && *last == (TextSpan { start: last.start, end: last.end, ..space.clone() }) => last.end = start + 1,
            _ => self.run.spans.push(TextSpan { start, end: start + 1, ..space }),
        }
    }

    fn drop_space(&mut self) {
        self.pending_space = false;
        self.space = None;
    }

    /// Whether collapsible space here would follow a break or another space: the last
    /// character that isn't a bidi control is a newline or a space, or there is none.
    fn at_break(&self) -> bool {
        self.run.text.chars().rev().find(|&c| !is_bidi_control(c)).is_none_or(|c| c == '\n' || c == ' ')
    }

    /// Appends `text` as styled by `style` (the text's parent element), from `node`.
    pub fn push(&mut self, text: &str, style: &ComputedStyle, node: Option<&str>) {
        let text = transform(text, style.text_transform);
        let mut start = self.run.text.len();
        let before = self.pending_space;
        let opened = start;
        match style.white_space {
            WhiteSpace::Pre | WhiteSpace::PreWrap => {
                self.flush_space();
                for c in text.chars() {
                    if c == '\n' { self.newline() } else { self.run.text.push(c) }
                }
            }
            ws => {
                let keep_newlines = ws == WhiteSpace::PreLine;
                for c in text.chars() {
                    if keep_newlines && c == '\n' {
                        self.drop_space();
                        self.newline();
                    } else if c.is_whitespace() {
                        if !self.at_break() {
                            self.pending_space = true;
                        }
                    } else {
                        self.flush_space();
                        self.run.text.push(c);
                    }
                }
            }
        }
        let end = self.run.text.len();
        // The collapsed space before this text belongs to the element that wrote it.
        if before && end > start && self.run.text[start..].starts_with(' ') {
            start += 1;
        }
        if end > start {
            self.span(start, end, style, node);
        }
        if self.pending_space && !(before && end == opened) {
            self.space = self.styled(end, end, style, node);
        }
    }

    /// Where an inline element's text starts; pass it to [`RunBuilder::close_box`].
    pub fn open_box(&self) -> usize {
        self.run.text.len()
    }

    /// Ends the inline element opened at `start`, boxed as `boxed` says. A space collapsed in
    /// from before the element is outside its box, as a browser draws it. Nested boxes keep
    /// their own padding, and outer backgrounds paint before inner ones.
    pub fn close_box(&mut self, start: usize, mut boxed: InlineBox, node: Option<&str>) {
        let mut start = start;
        if self.run.text[start..].starts_with(' ') {
            start += 1;
        }
        let end = self.run.text.len();
        if end <= start {
            return;
        }
        // The box paints the element's background; its text needs no highlight as well.
        if let Some(space) = self.space.as_mut().filter(|s| s.node.as_deref() == node) {
            space.background = None;
        }
        for s in &mut self.run.spans {
            // A span can begin one byte early, at the collapsed space the box leaves out.
            if s.start < end && s.end > start && s.node.as_deref() == node {
                s.background = None;
            }
        }
        boxed.start = start;
        boxed.end = end;
        boxed.node = node.map(str::to_owned);
        let at = self.run.boxes.partition_point(|b| b.start < start);
        self.run.boxes.insert(at, boxed);
    }

    /// Opens an inline element's bidi embedding or isolate, as `unicode-bidi` and its
    /// `direction` ask (UAX #9 explicit formatting); pass the result to [`RunBuilder::close_bidi`].
    pub fn open_bidi(&mut self, bidi: UnicodeBidi, direction: Direction) -> &'static str {
        let rtl = direction.is_rtl();
        let (open, close) = match bidi {
            UnicodeBidi::Normal => return "",
            UnicodeBidi::Embed => (if rtl { "\u{202B}" } else { "\u{202A}" }, "\u{202C}"),
            UnicodeBidi::Isolate => (if rtl { "\u{2067}" } else { "\u{2066}" }, "\u{2069}"),
            UnicodeBidi::BidiOverride => (if rtl { "\u{202E}" } else { "\u{202D}" }, "\u{202C}"),
            UnicodeBidi::IsolateOverride => (if rtl { "\u{2067}\u{202E}" } else { "\u{2066}\u{202D}" }, "\u{202C}\u{2069}"),
            UnicodeBidi::Plaintext => ("\u{2068}", "\u{2069}"),
        };
        self.flush_space();
        self.run.text.push_str(open);
        self.open.push(open);
        close
    }

    /// Closes what [`RunBuilder::open_bidi`] opened. Collapsible space before it stays pending,
    /// outside the isolate, as the next word's separator.
    pub fn close_bidi(&mut self, close: &'static str) {
        if !close.is_empty() {
            self.run.text.push_str(close);
            self.open.pop();
        }
    }

    /// A forced break (`<br>`).
    pub fn line_break(&mut self) {
        self.drop_space();
        self.newline();
    }

    fn span(&mut self, start: usize, end: usize, s: &ComputedStyle, node: Option<&str>) {
        let span = self.styled(start, end, s, node);
        self.run.spans.extend(span);
    }

    /// The span of text styled by `s`, or `None` when the paragraph's own styles are the same.
    fn styled(&self, start: usize, end: usize, s: &ComputedStyle, node: Option<&str>) -> Option<TextSpan> {
        let b = &self.base_style;
        let mut span = TextSpan { start, end, node: node.map(str::to_owned), ..Default::default() };
        let mut differs = node.is_some();
        if (s.font_size - b.font_size).abs() > 0.01 {
            span.size = Some(s.font_size);
            differs = true;
        }
        if (s.font_weight - b.font_weight).abs() > 0.5 {
            span.weight = Some(s.font_weight);
            differs = true;
        }
        if s.color != b.color {
            span.color = Some(s.color);
            differs = true;
        }
        if s.visible != b.visible {
            span.visible = Some(s.visible);
            differs = true;
        }
        if s.italic != b.italic {
            span.italic = s.italic;
            differs = true;
        }
        if s.underline && !b.underline {
            span.underline = Some(s.color);
            differs = true;
        }
        if s.overline && !b.overline {
            span.overline = true;
            differs = true;
        }
        if s.line_through && !b.line_through {
            span.line_through = true;
            differs = true;
        }
        if s.text != b.text {
            // Details back at their initial values still differ from the paragraph's.
            span.detail = Some(s.text.clone().unwrap_or_default());
            differs = true;
        }
        if s.clips_to_text() {
            // Text right inside the block is filled along with the whole paragraph.
            span.clip_text = s.effects != b.effects || s.background_color != b.background_color;
            differs |= span.clip_text;
        }
        if let Some(color) = s.box_color() {
            span.background = Some(color);
            differs = true;
        }
        if s.font_family != b.font_family {
            span.family = Some(s.font_family.to_string());
            differs = true;
        }
        if s.letter_spacing != b.letter_spacing {
            span.letter_spacing = Some(s.letter_spacing);
            differs = true;
        }
        if let Some(features) = s.opentype_features_over(b) {
            span.features = Some(features);
            differs = true;
        }
        differs.then_some(span)
    }

    pub fn finish(mut self) -> TextRun {
        // Trailing collapsible space hangs and takes no room.
        self.pending_space = false;
        // One `plaintext` paragraph reads its own direction; several are split by the caller.
        if self.base_style.unicode_bidi == UnicodeBidi::Plaintext
            && !self.run.text.contains('\n')
            && let Some(direction) = self.run.text.chars().find_map(sheet_css::style::strong_direction)
        {
            self.run.direction = direction;
        }
        if !matches!(self.base_style.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap) {
            while self.run.text.ends_with(' ') {
                self.run.text.pop();
            }
            let len = self.run.text.len();
            for s in &mut self.run.spans {
                s.end = s.end.min(len);
                s.start = s.start.min(s.end);
            }
            self.run.spans.retain(|s| s.end > s.start);
            for b in &mut self.run.boxes {
                b.end = b.end.min(len);
                b.start = b.start.min(b.end);
            }
            self.run.boxes.retain(|b| b.end > b.start);
        }
        self.run.text.push_str(self.closer);
        self.run
    }
}
