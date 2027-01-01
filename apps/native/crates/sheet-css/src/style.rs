//! The computed style of one box: typed, with inheritance applied.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use sheet_model::material::{self, Material};

use crate::color::{ColorValue, Rgba, parse_color};
use crate::length::{Length, Units, parse_length};
use crate::paint::{BackgroundClip, Blend, BoxArea, ClipShape, ColorFilter, FilterOp, Image, Shadow, TileSize, Transform, is_position, parse_blend, parse_clip, parse_filter, parse_image_layers, parse_position, parse_shadows, parse_transforms};
use crate::tokens::split_ws;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Display {
    #[default]
    Inline,
    Block,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    /// `contents`: the box disappears, its children take its place.
    Contents,
    None,
}

impl Display {
    pub fn is_inline_level(self) -> bool {
        matches!(self, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid)
    }
    pub fn is_flex(self) -> bool {
        matches!(self, Display::Flex | Display::InlineFlex)
    }
    pub fn is_grid(self) -> bool {
        matches!(self, Display::Grid | Display::InlineGrid)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlexDirection {
    #[default]
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Wrap {
    #[default]
    NoWrap,
    Wrap,
    WrapReverse,
}

/// `align-items`, `justify-content`, … in one vocabulary; `None` is `normal`/unset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    End,
    Center,
    Stretch,
    Baseline,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Overflow {
    #[default]
    Visible,
    Hidden,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BorderStyle {
    #[default]
    None,
    Solid,
    Dashed,
    Dotted,
    Double,
}

/// `background-repeat`: how a background layer fills the box beside one tile of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BackgroundRepeat {
    #[default]
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

impl BackgroundRepeat {
    /// Whether the layer tiles along `(x, y)`; `repeat-x` is `repeat no-repeat`.
    pub fn tiles(self) -> (bool, bool) {
        match self {
            Self::Repeat => (true, true),
            Self::RepeatX => (true, false),
            Self::RepeatY => (false, true),
            Self::NoRepeat => (false, false),
        }
    }

    /// One keyword for both axes, or one per axis. `space` and `round` are not painted with the
    /// gaps or fitted tiles they name, so they read as `repeat` rather than dropping the layer.
    pub fn parse(v: &str) -> Option<Self> {
        let axis = |keyword: &str| match keyword {
            "repeat" | "space" | "round" => Some(true),
            "no-repeat" => Some(false),
            _ => None,
        };
        let (x, y) = match split_ws(v).as_slice() {
            [x, y] => (axis(x)?, axis(y)?),
            [both] => match axis(both) {
                Some(tiles) => (tiles, tiles),
                None if *both == "repeat-x" => (true, false),
                None if *both == "repeat-y" => (false, true),
                None => return None,
            },
            _ => return None,
        };
        Some(match (x, y) {
            (true, true) => Self::Repeat,
            (true, false) => Self::RepeatX,
            (false, true) => Self::RepeatY,
            (false, false) => Self::NoRepeat,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
    Justify,
    /// Physical: the left edge whatever the paragraph's direction.
    Left,
    /// Physical: the right edge whatever the paragraph's direction.
    Right,
}

impl TextAlign {
    /// `left` and `right` as `start` and `end` of a paragraph laid out in `direction`.
    pub fn logical(self, direction: Direction) -> TextAlign {
        match (self, direction) {
            (TextAlign::Left, Direction::Ltr) | (TextAlign::Right, Direction::Rtl) => TextAlign::Start,
            (TextAlign::Left, Direction::Rtl) | (TextAlign::Right, Direction::Ltr) => TextAlign::End,
            (other, _) => other,
        }
    }
}

/// `font-variant-numeric`, inherited: the figure styles it turns on, one bit per entry of `FEATURES`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NumericVariant(u8);

impl NumericVariant {
    /// CSS keyword and OpenType tag. The first three pairs each exclude one another.
    const FEATURES: [(&str, &str); 8] = [
        ("lining-nums", "lnum"), ("oldstyle-nums", "onum"),
        ("proportional-nums", "pnum"), ("tabular-nums", "tnum"),
        ("diagonal-fractions", "frac"), ("stacked-fractions", "afrc"),
        ("ordinal", "ordn"), ("slashed-zero", "zero"),
    ];

    /// `None` for a value CSS rejects: an unknown or repeated keyword, or both of a pair.
    pub fn parse(value: &str) -> Option<Self> {
        if value.eq_ignore_ascii_case("normal") {
            return Some(Self::default());
        }
        let mut bits = 0u8;
        for word in value.split_whitespace() {
            let i = Self::FEATURES.iter().position(|(keyword, _)| word.eq_ignore_ascii_case(keyword))?;
            let taken = if i < 6 { 0b11 << (i & !1) } else { 1 << i };
            if bits & taken != 0 {
                return None;
            }
            bits |= 1 << i;
        }
        (bits != 0).then_some(Self(bits))
    }

    fn tags(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        Self::FEATURES.into_iter().enumerate().filter(move |(i, _)| self.0 & (1 << i) != 0).map(|(_, names)| names)
    }

    pub fn css(self) -> String {
        if self.0 == 0 { "normal".into() } else { self.tags().map(|(keyword, _)| keyword).collect::<Vec<_>>().join(" ") }
    }
}

/// The tags and values a `font-feature-settings` list sets, or `None` for a list CSS rejects.
pub(crate) fn parse_features(list: &str) -> Option<Vec<(&str, u16)>> {
    crate::tokens::split_top(list, ',').into_iter().map(|feature| {
        let quote = feature.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (tag, value) = feature[1..].split_once(quote)?;
        let value = match value.trim() {
            "" => 1,
            v if v.eq_ignore_ascii_case("on") => 1,
            v if v.eq_ignore_ascii_case("off") => 0,
            v => v.parse().ok()?,
        };
        let valid = tag.len() == 4 && tag.bytes().all(|b| matches!(b, b' '..=b'~') && b != b'\\');
        valid.then_some((tag, value))
    }).collect()
}

/// One entry of a `font-feature-settings` list, its value in plain digits: the shaper rejects `+1`.
fn feature_css((tag, value): (&str, u16)) -> String {
    let quote = if tag.contains('\'') { '"' } else { '\'' };
    format!("{quote}{tag}{quote} {value}")
}

/// Features the shaper turns on by itself: `DEFAULT_FEATURES` in the pinned Rune's `rune-font`.
const SHAPER_DEFAULT_FEATURES: [&str; 16] = [
    "ccmp", "locl", "liga", "clig", "calt", "kern", "mark", "mkmk", "rclt", "rlig", "abvm", "blwm", "curs", "dist", "rand", "rvrn",
];

/// Text properties few designs set, inherited together and shared until one changes.
#[derive(Clone, Debug, PartialEq)]
pub struct TextDetail {
    /// `text-indent`; percentages are of the width the text wraps in.
    pub indent: Length,
    pub word_spacing: f32,
    /// `-webkit-text-stroke`: its width, and its color unless that is the text's own.
    pub stroke_width: f32,
    pub stroke_color: Option<Rgba>,
    /// `paint-order: stroke`: the letters cover the inner half of their outline.
    pub stroke_under: bool,
    /// `text-wrap: balance`.
    pub balance: bool,
    /// `overflow-wrap`.
    pub breaks: WordBreak,
    /// `word-break: break-all` or `break-word`.
    pub break_words: bool,
    pub writing: Writing,
    pub line: DecorationLine,
}

impl Default for TextDetail {
    fn default() -> Self {
        Self {
            indent: Length::ZERO,
            word_spacing: 0.0,
            stroke_width: 0.0,
            stroke_color: None,
            stroke_under: false,
            balance: false,
            breaks: WordBreak::default(),
            break_words: false,
            writing: Writing::default(),
            line: DecorationLine::default(),
        }
    }
}

impl TextDetail {
    pub fn is_vertical(&self) -> bool {
        self.writing != Writing::Horizontal
    }

    /// Where words may break: `word-break` does what `overflow-wrap` doesn't.
    pub fn wrapping(&self) -> WordBreak {
        if self.break_words { WordBreak::Anywhere } else { self.breaks }
    }

    /// The indent of the first line of text that wraps at `width`.
    pub fn indent_in(&self, width: f32) -> f32 {
        self.indent.resolve(width).unwrap_or(0.0)
    }

    /// Whether the shaper must know about any of this to measure the text.
    pub fn shapes(&self) -> bool {
        self.indent != Length::ZERO || self.word_spacing != 0.0
    }
}

/// Where a word too long for its line may break.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum WordBreak {
    #[default]
    Normal,
    /// `overflow-wrap: break-word`: anywhere, though the box stays as wide as its longest word.
    BreakWord,
    /// `overflow-wrap: anywhere` and `word-break: break-all`.
    Anywhere,
}

/// `writing-mode`. Vertical text is drawn turned on its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Writing {
    #[default]
    Horizontal,
    VerticalRl,
    VerticalLr,
    SidewaysLr,
}

/// How underlines and strike-throughs are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct DecorationLine {
    pub style: LineStyle,
    pub color: Option<Rgba>,
    pub thickness: Option<f32>,
    pub offset: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineStyle {
    #[default]
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

/// CSS `direction`, inherited: the inline base direction of text, flex rows and grid columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

impl Direction {
    pub fn is_rtl(self) -> bool {
        self == Direction::Rtl
    }
}

/// CSS `unicode-bidi`: how an inline element takes part in its paragraph's bidi reordering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum UnicodeBidi {
    #[default]
    Normal,
    Embed,
    Isolate,
    BidiOverride,
    IsolateOverride,
    Plaintext,
}

/// The direction of a character whose UAX #9 bidi class is strong: `L` is left to right,
/// `R` and `AL` right to left. Digits, punctuation and marks have none.
pub fn strong_direction(c: char) -> Option<Direction> {
    use unicode_bidi::BidiClass;
    match unicode_bidi::bidi_class(c) {
        BidiClass::L => Some(Direction::Ltr),
        BidiClass::R | BidiClass::AL => Some(Direction::Rtl),
        _ => None,
    }
}

/// Properties designs often author that are kept in the document (and exports) but that the
/// canvas does not draw yet, so an import can say so rather than leave it to a screenshot.
pub fn unrendered_property(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "text-orientation" | "float" | "clear" | "vertical-align" | "hyphens" | "columns" | "column-count" | "column-width"
            | "table-layout" | "border-collapse" | "border-spacing"
            | "list-style" | "list-style-type" | "font-variant"
    )
}

/// The physical longhand a flow-relative one names in `direction` (horizontal writing mode):
/// `margin-inline-start` is `margin-right` right to left. `None` for other properties.
pub fn physical_property(name: &str, direction: Direction) -> Option<Cow<'static, str>> {
    let (start, end) = if direction.is_rtl() { ("right", "left") } else { ("left", "right") };
    let side = |logical: &str| -> Option<&'static str> {
        Some(match logical {
            "inline-start" => start,
            "inline-end" => end,
            "block-start" => "top",
            "block-end" => "bottom",
            _ => return None,
        })
    };
    match name {
        "inline-size" => return Some(Cow::Borrowed("width")),
        "block-size" => return Some(Cow::Borrowed("height")),
        "min-inline-size" => return Some(Cow::Borrowed("min-width")),
        "min-block-size" => return Some(Cow::Borrowed("min-height")),
        "max-inline-size" => return Some(Cow::Borrowed("max-width")),
        "max-block-size" => return Some(Cow::Borrowed("max-height")),
        _ => {}
    }
    for prefix in ["margin-", "padding-"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return side(rest).map(|s| Cow::Owned(format!("{prefix}{s}")));
        }
    }
    if let Some(rest) = name.strip_prefix("inset-") {
        return side(rest).map(Cow::Borrowed);
    }
    if let Some(rest) = name.strip_prefix("border-") {
        for suffix in ["-width", "-style", "-color"] {
            if let Some(logical) = rest.strip_suffix(suffix) {
                return side(logical).map(|s| Cow::Owned(format!("border-{s}{suffix}")));
            }
        }
        let corner = |logical: &str| -> Option<&'static str> {
            Some(match logical {
                "start" => start,
                "end" => end,
                _ => return None,
            })
        };
        if let Some(corners) = rest.strip_suffix("-radius")
            && let Some((block, inline)) = corners.split_once('-')
        {
            let vertical = match block {
                "start" => "top",
                "end" => "bottom",
                _ => return None,
            };
            return corner(inline).map(|h| Cow::Owned(format!("border-{vertical}-{h}-radius")));
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextTransform {
    #[default]
    None,
    Upper,
    Lower,
    Capitalize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WhiteSpace {
    #[default]
    Normal,
    NoWrap,
    Pre,
    PreWrap,
    PreLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ObjectFit {
    #[default]
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    Px(f32),
    /// A multiple of the font size; inherits as the number.
    Factor(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Edges<T> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: f32,
    pub style: BorderStyle,
    pub color: Rgba,
}

impl Border {
    pub const NONE: Border = Border { width: 0.0, style: BorderStyle::None, color: Rgba::TRANSPARENT };
    /// Width as laid out: zero when there is no style.
    pub fn used_width(&self) -> f32 {
        if self.style == BorderStyle::None { 0.0 } else { self.width }
    }
}

impl Default for Border {
    fn default() -> Self {
        Border::NONE
    }
}

/// A grid track list, as far as the native layout follows it.
#[derive(Clone, Debug, PartialEq)]
pub enum Track {
    Fixed(Length),
    Fr(f32),
    Auto,
    MinMax(Box<Track>, Box<Track>),
    MinContent,
    MaxContent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TrackList {
    None,
    Tracks(Vec<Track>),
    /// `repeat(auto-fill|auto-fit, track)`.
    AutoRepeat { fit: bool, track: Track },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridLine {
    #[default]
    Auto,
    Line(i16),
    Span(u16),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GridStyle {
    pub columns: TrackList,
    pub rows: TrackList,
    pub auto_rows: Vec<Track>,
    pub auto_flow_column: bool,
    pub column: (GridLine, GridLine),
    pub row: (GridLine, GridLine),
    /// `grid-template-areas` rows of cell names; `None` is an empty cell (`.`).
    pub areas: Vec<Vec<Option<String>>>,
    /// `grid-area: <custom-ident>`, resolved against the parent's areas during layout.
    pub area: Option<String>,
    /// Which edges of `column` and `row` a declaration set, so a named area leaves explicit ones alone.
    pub column_set: (bool, bool),
    pub row_set: (bool, bool),
}

fn bounds_of(areas: &[Vec<Option<String>>], name: &str) -> Option<(usize, usize, usize, usize)> {
    let mut bounds: Option<(usize, usize, usize, usize)> = None;
    for (row, cells) in areas.iter().enumerate() {
        for (column, cell) in cells.iter().enumerate() {
            if cell.as_deref() != Some(name) {
                continue;
            }
            bounds = Some(match bounds {
                None => (row, column, row + 1, column + 1),
                Some((r0, c0, r1, c1)) => (r0.min(row), c0.min(column), r1.max(row + 1), c1.max(column + 1)),
            });
        }
    }
    bounds
}

impl GridStyle {
    /// The `(row_start, column_start, row_end, column_end)` half-open cell bounds of a named area.
    pub fn area_bounds(&self, name: &str) -> Option<(usize, usize, usize, usize)> {
        bounds_of(&self.areas, name)
    }
}

impl Default for GridStyle {
    fn default() -> Self {
        Self {
            columns: TrackList::None,
            rows: TrackList::None,
            auto_rows: Vec::new(),
            auto_flow_column: false,
            column: (GridLine::Auto, GridLine::Auto),
            row: (GridLine::Auto, GridLine::Auto),
            areas: Vec::new(),
            area: None,
            column_set: (false, false),
            row_set: (false, false),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EffectsStyle {
    pub layers: Vec<crate::effects::Layer>,
    pub(crate) composed_filter: usize,
    pub(crate) composed_backdrop: usize,
    pub background_images: Vec<Image>,
    /// The CSS layer each of those images is: `none` paints nothing but still counts as a layer.
    pub background_layers: Vec<usize>,
    /// How many layers `background-image` names, each `none` included.
    pub background_layer_count: usize,
    /// `background-size` per layer.
    pub background_size: Vec<TileSize>,
    /// `background-position` per layer.
    pub background_position: Vec<[Length; 2]>,
    /// `background-repeat` per layer.
    pub background_repeat: Vec<BackgroundRepeat>,
    /// `background-origin` per layer: the box its position and size are measured in.
    pub background_origin: Vec<BoxArea>,
    /// `background-clip` per layer. The color follows the lowest layer's.
    pub background_clip: Vec<BackgroundClip>,
    /// `background-blend-mode` per layer. Empty when every layer simply covers the ones below.
    pub background_blend: Vec<Blend>,
    pub outline: Border,
    pub outline_offset: f32,
    pub blend: Blend,
    /// The functions of `filter` in order: each works on what the ones before it drew.
    pub filter: Vec<FilterOp>,
    pub clip: Option<ClipShape>,
    pub mask_images: Vec<Image>,
    /// Which CSS layer each mask picture is, where a `none` still counts as one.
    pub mask_layers: Vec<usize>,
    pub mask_size: Vec<TileSize>,
    pub mask_position: Vec<[Length; 2]>,
    pub mask_repeat: Vec<BackgroundRepeat>,
    pub shadows: Vec<Shadow>,
    pub text_shadows: Vec<Shadow>,
    pub transforms: Vec<Transform>,
    pub transform_origin: [Length; 2],
    /// Computed list, including any material defaults. A color step between two
    /// blurs is significant because its output can clamp before the next blur.
    pub backdrop_filter: Vec<FilterOp>,
    pub material: Option<Material>,
}

impl Default for EffectsStyle {
    fn default() -> Self {
        Self {
            layers: Vec::new(),
            composed_filter: 0,
            composed_backdrop: 0,
            background_images: Vec::new(),
            background_layers: Vec::new(),
            background_layer_count: 1,
            background_size: Vec::new(),
            background_position: Vec::new(),
            background_repeat: Vec::new(),
            background_origin: Vec::new(),
            background_clip: Vec::new(),
            background_blend: Vec::new(),
            // `medium`; its color starts as the text's once that is known.
            outline: Border { width: 3.0, ..Border::NONE },
            outline_offset: 0.0,
            blend: Blend::Normal,
            filter: Vec::new(),
            clip: None,
            mask_images: Vec::new(),
            mask_layers: Vec::new(),
            mask_size: Vec::new(),
            mask_position: Vec::new(),
            mask_repeat: Vec::new(),
            shadows: Vec::new(),
            text_shadows: Vec::new(),
            transforms: Vec::new(),
            transform_origin: [Length::pct(50.0), Length::pct(50.0)],
            backdrop_filter: Vec::new(),
            material: None,
        }
    }
}

impl EffectsStyle {
    /// Fill in missing preset steps only after both declarations have cascaded.
    /// An explicit blur(0px) asks for sharp glass.
    fn apply_material(&mut self, material: Material) {
        let steps = &mut self.backdrop_filter;
        let at = steps.iter().position(|op| matches!(op, FilterOp::Blur(_))).unwrap_or_else(|| {
            steps.insert(0, FilterOp::Blur(material.kind.blur()));
            0
        });
        if !steps.iter().any(|op| matches!(op, FilterOp::Color(ColorFilter::Saturate(_)))) {
            steps.insert(at + 1, FilterOp::Color(ColorFilter::Saturate(material.kind.saturation())));
        }
    }

    /// Include every blur when sizing the backdrop or checking a cache boundary.
    pub fn backdrop_blurs(&self) -> impl Iterator<Item = f32> + '_ {
        self.backdrop_filter.iter().filter_map(|op| match op {
            FilterOp::Blur(v) => Some(*v),
            _ => None,
        })
    }

    /// The inspector edits the first blur in a chain.
    pub fn backdrop_blur(&self) -> f32 {
        self.backdrop_blurs().next().unwrap_or(0.)
    }

    /// The effective filter list for inspection, inheritance and browser output.
    pub fn backdrop_css(&self) -> String {
        let mut filter = String::new();
        for &op in &self.backdrop_filter {
            if !filter.is_empty() { filter.push(' '); }
            let step = match op {
                FilterOp::Blur(v) => {
                    filter.push_str(&format!("blur({v}px)"));
                    continue;
                }
                FilterOp::Color(step) => step,
                FilterOp::DropShadow(_) => continue,
            };
            let (name, value) = match step {
                ColorFilter::Brightness(v) => ("brightness", v),
                ColorFilter::Contrast(v) => ("contrast", v),
                ColorFilter::Saturate(v) => ("saturate", v),
                ColorFilter::Grayscale(v) => ("grayscale", v),
                ColorFilter::Sepia(v) => ("sepia", v),
                ColorFilter::Invert(v) => ("invert", v),
                ColorFilter::Opacity(v) => ("opacity", v),
                ColorFilter::HueRotate(v) => ("hue-rotate", v),
            };
            let unit = if matches!(step, ColorFilter::HueRotate(_)) { "rad" } else { "" };
            filter.push_str(&format!("{name}({value}{unit})"));
        }
        if filter.is_empty() { "none".into() } else { filter }
    }

    /// The CSS layer the painted image at `index` is.
    pub fn background_layer(&self, index: usize) -> usize {
        self.background_layers.get(index).copied().unwrap_or(index)
    }

    /// The `background-size` of the painted image at `index`: CSS repeats the list for any layers
    /// past its end, so one size covers every layer.
    pub fn background_size_for(&self, index: usize) -> Option<&TileSize> {
        if self.background_size.is_empty() { None } else { self.background_size.get(self.background_layer(index) % self.background_size.len()) }
    }

    /// The `background-repeat` of the painted image at `index`: CSS repeats the list for any
    /// layers past its end, so one keyword covers every layer.
    pub fn background_repeat_for(&self, index: usize) -> BackgroundRepeat {
        if self.background_repeat.is_empty() {
            BackgroundRepeat::Repeat
        } else {
            self.background_repeat[self.background_layer(index) % self.background_repeat.len()]
        }
    }

    /// The `background-origin` of the CSS layer `layer`.
    pub fn background_origin_for(&self, layer: usize) -> BoxArea {
        if self.background_origin.is_empty() { BoxArea::Padding } else { self.background_origin[layer % self.background_origin.len()] }
    }

    /// The `background-clip` of the CSS layer `layer`.
    pub fn background_clip_for(&self, layer: usize) -> BackgroundClip {
        if self.background_clip.is_empty() { BackgroundClip::Box(BoxArea::Border) } else { self.background_clip[layer % self.background_clip.len()] }
    }

    /// The `background-clip` of the painted image at `index`.
    pub fn image_clip(&self, index: usize) -> BackgroundClip {
        self.background_clip_for(self.background_layer(index))
    }

    /// Whether a background image shows in the box around the letters, not only in them.
    pub fn has_box_image(&self) -> bool {
        (0..self.background_images.len()).any(|index| self.image_clip(index) != BackgroundClip::Text)
    }

    /// The `background-clip` of the background color, which the lowest layer sets.
    pub fn color_clip(&self) -> BackgroundClip {
        self.background_clip_for(self.background_layer_count.saturating_sub(1))
    }

    /// The lowest CSS layer that shows only in the letters.
    pub fn lowest_text_layer(&self) -> Option<usize> {
        (0..self.background_layer_count.max(1)).rev().find(|&layer| self.background_clip_for(layer) == BackgroundClip::Text)
    }

    /// The standard deviation of `filter`'s blurs, taken together.
    pub fn filter_blur(&self) -> f32 {
        self.filter.iter().fold(0.0, |all, op| if let FilterOp::Blur(v) = op { all.hypot(*v) } else { all })
    }

    /// `filter: brightness(…)` as a factor when it is the only color step; else 1, which leaves
    /// colors unchanged.
    pub fn brightness(&self) -> f32 {
        let mut steps = self.color_filters();
        match (steps.next(), steps.next()) {
            (Some(ColorFilter::Brightness(factor)), None) => factor,
            _ => 1.0,
        }
    }

    /// `filter`'s color steps in order.
    pub fn color_filters(&self) -> impl Iterator<Item = ColorFilter> + '_ {
        self.filter.iter().filter_map(|op| if let FilterOp::Color(step) = op { Some(*step) } else { None })
    }

    pub(crate) fn authored_filter(&self) -> &[FilterOp] {
        &self.filter[..self.filter.len().saturating_sub(self.composed_filter)]
    }

    pub(crate) fn authored_backdrop_filter(&self) -> &[FilterOp] {
        &self.backdrop_filter[..self.backdrop_filter.len().saturating_sub(self.composed_backdrop)]
    }

    /// `filter`'s drop shadows in order.
    pub fn drop_shadows(&self) -> impl Iterator<Item = Shadow> + '_ {
        self.filter.iter().filter_map(|op| if let FilterOp::DropShadow(shadow) = op { Some(*shadow) } else { None })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    pub position: Position,
    pub inset: Edges<Length>,
    pub width: Length,
    pub height: Length,
    /// Frames often differ only in position and size. Keep those values
    /// independent and copy the remaining properties on the first write.
    pub properties: Arc<StyleProperties>,
}

impl std::ops::Deref for ComputedStyle {
    type Target = StyleProperties;
    fn deref(&self) -> &StyleProperties { &self.properties }
}

impl std::ops::DerefMut for ComputedStyle {
    fn deref_mut(&mut self) -> &mut StyleProperties { Arc::make_mut(&mut self.properties) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StyleProperties {
    pub min_width: Length,
    pub min_height: Length,
    pub max_width: Length,
    pub max_height: Length,
    pub aspect_ratio: Option<f32>,
    pub margin: Edges<Length>,
    pub padding: Edges<Length>,
    pub border: Edges<Border>,
    /// Corner radii, the horizontal and then the vertical one: top-left, top-right, bottom-right,
    /// bottom-left. Percentages are of the box's width and height.
    pub radius: [[Length; 2]; 4],
    pub box_sizing_border: bool,

    pub flex_direction: FlexDirection,
    pub flex_wrap: Wrap,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Length,
    pub align_items: Option<Align>,
    pub align_self: Option<Align>,
    pub align_content: Option<Align>,
    pub justify_content: Option<Align>,
    pub justify_items: Option<Align>,
    pub justify_self: Option<Align>,
    pub row_gap: Length,
    pub column_gap: Length,
    pub order: i32,
    pub unicode_bidi: UnicodeBidi,
    pub grid: Option<Box<GridStyle>>,

    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub z_index: Option<i32>,
    pub opacity: f32,
    pub visible: bool,

    pub background_color: Rgba,
    /// Form control tint. None lets the native control use its platform default.
    pub accent_color: Option<Rgba>,
    pub appearance_none: bool,
    pub effects: Option<Box<EffectsStyle>>,
    pub object_fit: ObjectFit,
    /// Where `object-fit` puts the picture: percentages are of the space left over.
    pub object_position: [Length; 2],

    // Inherited.
    pub color: Rgba,
    pub font_size: f32,
    pub font_weight: f32,
    pub font_family: Arc<str>,
    pub italic: bool,
    pub line_height: LineHeight,
    pub letter_spacing: f32,
    pub numeric: NumericVariant,
    /// `font-feature-settings`; `None` is `normal`.
    pub font_features: Option<Arc<str>>,
    pub text: Option<Arc<TextDetail>>,
    pub text_align: TextAlign,
    pub direction: Direction,
    pub text_transform: TextTransform,
    pub white_space: WhiteSpace,
    pub underline: bool,
    pub overline: bool,
    pub line_through: bool,
    pub text_overflow_ellipsis: bool,
    pub line_clamp: Option<u32>,
    pub cursor_pointer: bool,
}

pub(crate) fn default_font_family() -> Arc<str> {
    static DEFAULT: OnceLock<Arc<str>> = OnceLock::new();
    DEFAULT.get_or_init(|| Arc::from("Arial, sans-serif")).clone()
}

pub(crate) fn monospace_font_family() -> Arc<str> {
    static MONO: OnceLock<Arc<str>> = OnceLock::new();
    MONO.get_or_init(|| Arc::from("monospace")).clone()
}

impl ComputedStyle {
    /// The style the document scope starts from: what the TS renderer's defaults sheet sets.
    pub fn root() -> ComputedStyle {
        ComputedStyle {
            display: Display::Block,
            position: Position::Static,
            inset: Edges { top: Length::Auto, right: Length::Auto, bottom: Length::Auto, left: Length::Auto },
            width: Length::Auto,
            height: Length::Auto,
            properties: Arc::new(StyleProperties::initial()),
        }
    }
}

impl StyleProperties {
    fn initial() -> Self {
        Self {
            min_width: Length::Auto,
            min_height: Length::Auto,
            max_width: Length::Auto,
            max_height: Length::Auto,
            aspect_ratio: None,
            margin: Edges { top: Length::ZERO, right: Length::ZERO, bottom: Length::ZERO, left: Length::ZERO },
            padding: Edges { top: Length::ZERO, right: Length::ZERO, bottom: Length::ZERO, left: Length::ZERO },
            border: Edges::default(),
            radius: [const { [Length::ZERO, Length::ZERO] }; 4],
            box_sizing_border: false,
            flex_direction: FlexDirection::Row,
            flex_wrap: Wrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Length::Auto,
            align_items: None,
            align_self: None,
            align_content: None,
            justify_content: None,
            justify_items: None,
            justify_self: None,
            row_gap: Length::ZERO,
            column_gap: Length::ZERO,
            order: 0,
            unicode_bidi: UnicodeBidi::Normal,
            grid: None,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            z_index: None,
            opacity: 1.0,
            visible: true,
            background_color: Rgba::TRANSPARENT,
            accent_color: None,
            appearance_none: false,
            effects: None,
            object_fit: ObjectFit::Fill,
            object_position: [Length::pct(50.0), Length::pct(50.0)],
            color: Rgba::BLACK,
            font_size: 16.0,
            font_weight: 400.0,
            font_family: default_font_family(),
            italic: false,
            line_height: LineHeight::Normal,
            letter_spacing: 0.0,
            numeric: NumericVariant::default(),
            font_features: None,
            text: None,
            text_align: TextAlign::Start,
            direction: Direction::Ltr,
            text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            underline: false,
            overline: false,
            line_through: false,
            text_overflow_ellipsis: false,
            line_clamp: None,
            cursor_pointer: false,
        }
    }
}

impl ComputedStyle {

    #[inline]
    pub fn grid_mut(&mut self) -> &mut GridStyle {
        self.grid.get_or_insert_with(|| Box::new(GridStyle::default()))
    }

    #[inline]
    pub fn effects_mut(&mut self) -> &mut EffectsStyle {
        self.effects.get_or_insert_with(|| Box::new(EffectsStyle::default()))
    }

    #[inline]
    pub fn transforms(&self) -> &[Transform] {
        self.effects.as_deref().map_or(&[], |e| &e.transforms)
    }

    #[inline]
    pub fn transform_origin(&self) -> [Length; 2] {
        self.effects.as_deref().map_or([Length::pct(50.0), Length::pct(50.0)], |e| e.transform_origin.clone())
    }

    #[inline]
    pub fn background_images(&self) -> &[Image] {
        self.effects.as_deref().map_or(&[], |e| &e.background_images)
    }

    #[inline]
    pub fn shadows(&self) -> &[Shadow] {
        self.effects.as_deref().map_or(&[], |e| &e.shadows)
    }

    #[inline]
    pub fn text_shadows(&self) -> &[Shadow] {
        self.effects.as_deref().map_or(&[], |e| &e.text_shadows)
    }

    #[inline]
    pub fn drop_shadows(&self) -> Vec<Shadow> {
        self.effects.as_deref().map_or(Vec::new(), |e| e.drop_shadows().collect())
    }

    #[inline]
    pub fn filter_blur(&self) -> f32 {
        self.effects.as_deref().map_or(0.0, EffectsStyle::filter_blur)
    }

    #[inline]
    pub fn brightness(&self) -> f32 {
        self.effects.as_deref().map_or(1.0, EffectsStyle::brightness)
    }

    #[inline]
    pub fn backdrop_blur(&self) -> f32 {
        self.effects.as_deref().map_or(0.0, EffectsStyle::backdrop_blur)
    }

    #[inline]
    pub fn has_backdrop(&self) -> bool {
        self.effects.as_deref().is_some_and(|fx| !fx.backdrop_filter.is_empty())
    }

    #[inline]
    pub fn material(&self) -> Option<Material> {
        self.effects.as_deref()?.material
    }

    /// Whether part of the background shows only in the letters.
    #[inline]
    pub fn clips_to_text(&self) -> bool {
        self.effects.as_deref().is_some_and(|e| e.lowest_text_layer().is_some())
    }

    /// Where the background color shows.
    #[inline]
    pub fn color_clip(&self) -> BackgroundClip {
        self.effects.as_deref().map_or(BackgroundClip::Box(BoxArea::Border), EffectsStyle::color_clip)
    }

    /// The background color behind the letters, which is not one that only fills them.
    pub fn box_color(&self) -> Option<Rgba> {
        if self.color_clip() == BackgroundClip::Text { return None; }
        let fill = self.background_color;
        let Some(material) = self.material() else { return fill.is_visible().then_some(fill) };
        // A rectangle or frame often starts with an opaque fill. Use it as a tint
        // over the material and leave the authored fill intact for removal/undo.
        let [r, g, b, a] = material.tint();
        let base = Rgba::rgb8(r, g, b);
        let tint = fill.a.min(if material.dark { 0.18 } else { 0.32 });
        let alpha = tint + (1.0 - tint) * f32::from(a) / 255.0;
        Some(base.mix(fill.with_alpha(1.0), tint / alpha, false).with_alpha(alpha))
    }

    fn set_text(&mut self, change: impl FnOnce(&mut TextDetail)) {
        let mut text = self.text.as_deref().cloned().unwrap_or_default();
        change(&mut text);
        if self.text.as_deref() != Some(&text) {
            self.text = (text != TextDetail::default()).then(|| Arc::new(text));
        }
    }

    /// A child's starting point: inherited properties from `self`, the rest initial.
    pub fn inherit(&self) -> ComputedStyle {
        let mut s = ComputedStyle::root();
        s.display = Display::Inline;
        if let Some(fx) = self.effects.as_deref()
            && !fx.text_shadows.is_empty()
        {
            s.effects_mut().text_shadows = fx.text_shadows.clone();
        }
        let values = Arc::make_mut(&mut s.properties);
        values.color = self.color;
        values.accent_color = self.accent_color;
        values.font_size = self.font_size;
        values.font_weight = self.font_weight;
        values.font_family = self.font_family.clone();
        values.italic = self.italic;
        values.line_height = self.line_height;
        values.letter_spacing = self.letter_spacing;
        values.numeric = self.numeric;
        values.font_features = self.font_features.clone();
        values.text = self.text.clone();
        values.text_align = self.text_align;
        values.direction = self.direction;
        values.text_transform = self.text_transform;
        values.white_space = self.white_space;
        values.visible = self.visible;
        values.cursor_pointer = self.cursor_pointer;
        values.underline = self.underline;
        values.overline = self.overline;
        values.line_through = self.line_through;
        s
    }

    /// OpenType features for this text as a `font-feature-settings` list. The low-level property
    /// comes last, so it wins over `font-variant-numeric` as in a browser.
    pub fn opentype_features(&self) -> Option<Arc<str>> {
        if self.numeric == NumericVariant::default() {
            return self.font_features.clone();
        }
        let tags = self.numeric.tags().map(|(_, tag)| format!("'{tag}' 1"));
        Some(tags.chain(self.font_features.as_deref().map(str::to_owned)).collect::<Vec<_>>().join(", ").into())
    }

    /// `opentype_features` for a span inside a paragraph styled `base`, whose features the shaper
    /// has already turned on: the ones the span drops go back to their defaults.
    pub fn opentype_features_over(&self, base: &ComputedStyle) -> Option<Arc<str>> {
        if self.numeric == base.numeric && self.font_features == base.font_features {
            return None;
        }
        let (own, base) = (self.opentype_features(), base.opentype_features());
        let kept = own.as_deref().and_then(parse_features).unwrap_or_default();
        let dropped = base.as_deref().and_then(parse_features).unwrap_or_default().into_iter()
            .filter(|(tag, _)| !kept.iter().any(|(own, _)| own == tag))
            .map(|(tag, _)| feature_css((tag, SHAPER_DEFAULT_FEATURES.contains(&tag).into())));
        Some(dropped.chain(own.as_deref().map(str::to_owned)).collect::<Vec<_>>().join(", ").into())
    }

    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            LineHeight::Normal => self.font_size * 1.2,
            LineHeight::Px(px) => px,
            LineHeight::Factor(f) => f * self.font_size,
        }
    }
}

pub(crate) fn align(v: &str) -> Option<Option<Align>> {
    let v = v.trim().to_ascii_lowercase();
    let v = v.trim_start_matches("safe ").trim_start_matches("unsafe ");
    Some(Some(match v {
        "normal" | "auto" => return Some(None),
        "start" | "flex-start" | "self-start" | "left" => Align::Start,
        "end" | "flex-end" | "self-end" | "right" => Align::End,
        "center" => Align::Center,
        "stretch" => Align::Stretch,
        "baseline" | "first baseline" | "last baseline" => Align::Baseline,
        "space-between" => Align::SpaceBetween,
        "space-around" => Align::SpaceAround,
        "space-evenly" => Align::SpaceEvenly,
        _ => return None,
    }))
}

fn track(s: &str, u: &Units) -> Option<Track> {
    let l = s.trim().to_ascii_lowercase();
    if let Some(fr) = l.strip_suffix("fr") {
        return fr.parse().ok().map(Track::Fr);
    }
    match l.as_str() {
        "auto" => return Some(Track::Auto),
        "min-content" => return Some(Track::MinContent),
        "max-content" => return Some(Track::MaxContent),
        _ => {}
    }
    if let Some((name, body)) = crate::tokens::function(s) {
        if name == "minmax" {
            let p = crate::tokens::split_top(body, ',');
            return Some(Track::MinMax(Box::new(track(p.first()?, u)?), Box::new(track(p.get(1)?, u)?)));
        }
        if name == "fit-content" {
            return Some(Track::Auto);
        }
    }
    parse_length(s, u).map(Track::Fixed)
}

fn strip_line_names(s: &str) -> Cow<'_, str> {
    if !s.contains('[') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else {
            out.push_str(&rest[open..]);
            return Cow::Owned(out);
        };
        out.push(' ');
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

pub(crate) fn track_list(s: &str, u: &Units) -> Option<TrackList> {
    let l = s.trim().to_ascii_lowercase();
    if l == "none" {
        return Some(TrackList::None);
    }
    let cleaned = strip_line_names(s);
    let mut out = Vec::new();
    for part in split_ws(&cleaned) {
        if let Some((name, body)) = crate::tokens::function(part)
            && name == "repeat"
        {
            let p = crate::tokens::split_top(body, ',');
            let count = p.first()?.trim().to_ascii_lowercase();
            let inner = strip_line_names(p.get(1)?);
            let tracks: Vec<Track> = split_ws(&inner).into_iter().map(|x| track(x, u)).collect::<Option<_>>()?;
            if tracks.is_empty() {
                return None;
            }
            match count.as_str() {
                "auto-fill" | "auto-fit" => {
                    return Some(TrackList::AutoRepeat { fit: count == "auto-fit", track: tracks.into_iter().next()? });
                }
                n => {
                    let n: usize = n.parse().ok()?;
                    for _ in 0..n.min(256) {
                        out.extend(tracks.iter().cloned());
                    }
                }
            }
            continue;
        }
        out.push(track(part, u)?);
    }
    Some(TrackList::Tracks(out))
}

fn grid_line(s: &str) -> GridLine {
    let l = s.trim().to_ascii_lowercase();
    if let Some(n) = l.strip_prefix("span") {
        return n.trim().parse().map(GridLine::Span).unwrap_or(GridLine::Auto);
    }
    l.parse().map(GridLine::Line).unwrap_or(GridLine::Auto)
}

fn css_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\u{000C}' | '\r')
}

/// A CSS identifier, without the keyword checks placement values need.
fn grid_name_chars(value: &str) -> bool {
    let name_start = |c: char| c.is_alphabetic() || c == '_' || !c.is_ascii();
    let name_char = |c: char| c.is_alphanumeric() || c == '_' || c == '-' || !c.is_ascii();
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first == '-' {
        if !chars.clone().next().is_some_and(name_start) {
            return false;
        }
    } else if !name_start(first) {
        return false;
    }
    chars.all(name_char)
}

/// A `grid-area` custom identifier, as opposed to `auto`, `span` or a line number.
fn grid_ident(s: &str) -> Option<String> {
    let value = s.trim();
    if value.is_empty() || !grid_name_chars(value) {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    if matches!(lower.as_str(), "auto" | "span" | "default" | "inherit" | "initial" | "unset" | "revert" | "revert-layer") {
        return None;
    }
    Some(value.to_owned())
}

pub(crate) fn grid_areas(v: &str) -> Option<Vec<Vec<Option<String>>>> {
    let text = v.trim_matches(css_whitespace);
    if text.eq_ignore_ascii_case("none") {
        return Some(Vec::new());
    }
    let mut rows: Vec<Vec<Option<String>>> = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| css_whitespace(*c)) {
            chars.next();
        }
        let quote = *chars.peek()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        chars.next();
        let mut row = String::new();
        let mut closed = false;
        for c in chars.by_ref() {
            if c == quote {
                closed = true;
                break;
            }
            row.push(c);
        }
        if !closed {
            return None;
        }
        let mut cells: Vec<Option<String>> = Vec::new();
        let mut cell = row.chars().peekable();
        while let Some(&c) = cell.peek() {
            if css_whitespace(c) {
                cell.next();
            } else if c == '.' {
                while cell.peek() == Some(&'.') {
                    cell.next();
                }
                cells.push(None);
            } else {
                let mut token = String::new();
                while let Some(&c) = cell.peek() {
                    if css_whitespace(c) || c == '.' {
                        break;
                    }
                    token.push(c);
                    cell.next();
                }
                // Quoted cells are plain names: CSS-wide keywords are valid area names.
                if !grid_name_chars(&token) {
                    return None;
                }
                cells.push(Some(token));
            }
        }
        if cells.is_empty() {
            return None;
        }
        rows.push(cells);
        if chars.peek().is_none() {
            break;
        }
    }
    if rows.is_empty() || rows.iter().any(|row| row.len() != rows[0].len()) {
        return None;
    }
    let mut names: Vec<&str> = Vec::new();
    for row in &rows {
        for name in row.iter().flatten() {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
    }
    for name in names {
        let (r0, c0, r1, c1) = bounds_of(&rows, name)?;
        let count = rows.iter().flatten().filter(|cell| cell.as_deref() == Some(name)).count();
        if count != (r1 - r0) * (c1 - c0) {
            return None;
        }
    }
    Some(rows)
}

fn grid_shorthand(v: &str, pair: &mut (GridLine, GridLine)) -> bool {
    let parts: Vec<&str> = v.split('/').map(str::trim).collect();
    if parts.is_empty() || parts.len() > 2 || parts.iter().any(|part| part.is_empty()) {
        return false;
    }
    let end = parts.get(1).map_or(GridLine::Auto, |part| grid_line(part));
    *pair = (grid_line(parts[0]), end);
    true
}

fn weight(v: &str, parent: f32) -> Option<f32> {
    Some(match v.trim().to_ascii_lowercase().as_str() {
        "normal" => 400.0,
        "bold" => 700.0,
        "bolder" => if parent < 400.0 { 400.0 } else if parent < 600.0 { 700.0 } else { 900.0 },
        "lighter" => if parent < 600.0 { 100.0 } else if parent < 800.0 { 400.0 } else { 700.0 },
        x => x.parse::<f32>().ok()?.clamp(1.0, 1000.0),
    })
}

pub(crate) fn font_size(v: &str, parent: f32, rem: f32, u: &Units) -> Option<f32> {
    let l = v.trim().to_ascii_lowercase();
    Some(match l.as_str() {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        _ => {
            // em and % are of the parent's size here.
            let units = Units { em: parent, rem, ..*u };
            parse_length(v, &units)?.resolve(parent)?
        }
    })
}

pub(crate) fn display(lower: &str) -> Option<Display> {
    Some(match lower.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["none"] => Display::None,
        ["block"] | ["flow-root"] | ["list-item"] | ["block", "flow"] | ["table"] | ["table-row"] | ["table-cell"] => Display::Block,
        ["inline"] => Display::Inline,
        ["inline-block"] | ["inline-table"] => Display::InlineBlock,
        ["flex"] | ["block", "flex"] | ["-webkit-box"] | ["-webkit-flex"] => Display::Flex,
        ["inline-flex"] | ["inline", "flex"] => Display::InlineFlex,
        ["grid"] | ["block", "grid"] => Display::Grid,
        ["inline-grid"] | ["inline", "grid"] => Display::InlineGrid,
        ["contents"] => Display::Contents,
        _ => return None,
    })
}

fn border_width(v: &str, u: &Units) -> Option<f32> {
    match v.to_ascii_lowercase().as_str() {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        _ => parse_length(v, u).and_then(|l| l.fixed()).map(|w| w.max(0.0)),
    }
}

fn border_style(lower: &str) -> BorderStyle {
    match lower {
        "solid" | "groove" | "ridge" | "inset" | "outset" | "auto" => BorderStyle::Solid,
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        "double" => BorderStyle::Double,
        _ => BorderStyle::None,
    }
}

/// Applies the winning declarations of one element on top of its inherited start.
pub fn compute(declared: &BTreeMap<String, String>, parent: &ComputedStyle, rem: f32, viewport: (f32, f32)) -> ComputedStyle {
    if declared.is_empty() {
        return compute_slice(&[], parent, rem, viewport);
    }
    let slice: Vec<(String, String)> = declared.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    compute_slice(&slice, parent, rem, viewport)
}

pub(crate) fn compute_slice(declared: &[(String, String)], parent: &ComputedStyle, rem: f32, viewport: (f32, f32)) -> ComputedStyle {
    let get = |key: &str| declared.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let mut s = parent.inherit();
    let mut text_fill = None;
    let base = Units { em: parent.font_size, rem, vw: viewport.0, vh: viewport.1 };
    // Font size first: em units elsewhere follow it.
    if let Some(v) = get("font-size") {
        match v.trim() {
            "inherit" | "unset" => {}
            "initial" => s.font_size = 16.0,
            _ => {
                if let Some(px) = font_size(v, parent.font_size, rem, &base) {
                    s.font_size = px.max(0.0);
                }
            }
        }
    }
    // Direction next: flow-relative properties resolve against it.
    if let Some(v) = get("direction") {
        match v.trim().to_ascii_lowercase().as_str() {
            "rtl" => s.direction = Direction::Rtl,
            "ltr" | "initial" => s.direction = Direction::Ltr,
            _ => {}
        }
    }
    let u = Units { em: s.font_size, ..base };
    let len = |v: &str| parse_length(v, &u);
    let mut current = s.color;
    if let Some(v) = get("color")
        && let Some(c) = parse_color(v)
    {
        current = c.resolve(parent.color);
    }
    s.color = current;
    // Border colours start as currentColor.
    let border = &mut s.border;
    for b in [&mut border.top, &mut border.right, &mut border.bottom, &mut border.left] {
        b.color = current;
    }
    let color = |v: &str| parse_color(v).map(|c: ColorValue| c.resolve(current));
    // A color of its own, or `None` to follow the text's.
    let ink = |v: &str| parse_color(v).filter(|c| *c != ColorValue::Current).map(|c| c.resolve(current));
    let px = |v: &str| len(v).and_then(|l| l.fixed()).unwrap_or(0.0);
    // Only declarations that reset a previous alias need the initial
    // values. Holding a second Arc during ordinary writes forces a copy.
    let resets = |v: &str| v.eq_ignore_ascii_case("initial") || v.eq_ignore_ascii_case("unset") || v.eq_ignore_ascii_case("revert");
    let fresh = declared.iter().any(|(_, v)| resets(v.trim())).then(|| s.clone());
    let mut outline_color = false;
    let mut inherited_outline = None;
    let mut prop_transform: Option<Vec<Transform>> = None;
    let mut prop_translate: Option<Vec<Transform>> = None;
    let mut prop_scale: Option<Vec<Transform>> = None;
    let mut prop_rotate: Option<Vec<Transform>> = None;

    for (name, value) in declared {
        let physical = physical_property(name, s.direction);
        let name: &str = physical.as_deref().unwrap_or(name);
        let v = value.trim();
        let lower: Cow<'_, str> = if v.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(v.to_ascii_lowercase())
        } else {
            Cow::Borrowed(v)
        };
        let lower_str = lower.as_ref();
        if lower_str == "inherit" {
            apply_inherit(&mut s, parent, name);
            if name == "outline-color" {
                // A parent with no outline has one in its text's color, as every element does.
                inherited_outline = Some(parent.effects.as_deref().map_or(parent.color, |fx| fx.outline.color));
            }
            continue;
        }
        // These inherit, so `initial` differs from where this element started.
        match name {
            "font-variant-numeric" if lower_str == "initial" => s.numeric = NumericVariant::default(),
            "font-feature-settings" if lower_str == "initial" => s.font_features = None,
            "accent-color" if lower_str == "initial" => s.accent_color = None,
            _ => {}
        }
        if resets(lower_str) && let Some(fresh) = &fresh {
            // An earlier alias of the same side (`margin-left` before `margin-inline-start`)
            // may have set it: back to where this element started.
            copy_box_property(&mut s, fresh, name);
            // Text decorations aren't inherited in CSS, so `unset` is their initial value too.
            let initial = lower_str == "initial" || name.starts_with("text-decoration-");
            copy_text_property(&mut s, fresh.text.as_deref().filter(|_| !initial), name);
            if initial && matches!(name, "text-wrap" | "text-wrap-mode") && s.white_space == WhiteSpace::NoWrap {
                s.white_space = WhiteSpace::Normal;
            }
            continue;
        }
        match name {
            "display" => s.display = display(lower_str).unwrap_or(s.display),
            "position" => {
                s.position = match lower.as_ref() {
                    "relative" => Position::Relative,
                    "absolute" => Position::Absolute,
                    "fixed" => Position::Fixed,
                    "sticky" | "-webkit-sticky" => Position::Sticky,
                    _ => Position::Static,
                }
            }
            "top" | "right" | "bottom" | "left" => {
                if let Some(l) = len(v) {
                    match name {
                        "top" => s.inset.top = l,
                        "right" => s.inset.right = l,
                        "bottom" => s.inset.bottom = l,
                        _ => s.inset.left = l,
                    }
                }
            }
            "width" => s.width = len(v).unwrap_or(s.width),
            "height" => s.height = len(v).unwrap_or(s.height),
            "min-width" => s.min_width = len(v).unwrap_or_else(|| s.min_width.clone()),
            "min-height" => s.min_height = len(v).unwrap_or_else(|| s.min_height.clone()),
            "max-width" => s.max_width = if lower == "none" { Length::Auto } else { len(v).unwrap_or_else(|| s.max_width.clone()) },
            "max-height" => s.max_height = if lower == "none" { Length::Auto } else { len(v).unwrap_or_else(|| s.max_height.clone()) },
            "aspect-ratio" => {
                let parts: Vec<&str> = v.split('/').map(str::trim).collect();
                let num = |x: &str| x.split_whitespace().find_map(|w| w.parse::<f32>().ok());
                s.aspect_ratio = match parts.as_slice() {
                    [a, b] => num(a).zip(num(b)).filter(|(_, b)| *b > 0.0).map(|(a, b)| a / b),
                    [a] => num(a),
                    _ => None,
                };
            }
            "margin-top" => s.margin.top = len(v).unwrap_or_else(|| s.margin.top.clone()),
            "margin-right" => s.margin.right = len(v).unwrap_or_else(|| s.margin.right.clone()),
            "margin-bottom" => s.margin.bottom = len(v).unwrap_or_else(|| s.margin.bottom.clone()),
            "margin-left" => s.margin.left = len(v).unwrap_or_else(|| s.margin.left.clone()),
            "padding-top" => s.padding.top = len(v).unwrap_or_else(|| s.padding.top.clone()),
            "padding-right" => s.padding.right = len(v).unwrap_or_else(|| s.padding.right.clone()),
            "padding-bottom" => s.padding.bottom = len(v).unwrap_or_else(|| s.padding.bottom.clone()),
            "padding-left" => s.padding.left = len(v).unwrap_or_else(|| s.padding.left.clone()),
            n if n.starts_with("border-") && (n.ends_with("-width") || n.ends_with("-style") || n.ends_with("-color")) && n.matches('-').count() == 2 => {
                let side = &n[7..n.len() - 6];
                let b = match side {
                    "top" => &mut s.border.top,
                    "right" => &mut s.border.right,
                    "bottom" => &mut s.border.bottom,
                    "left" => &mut s.border.left,
                    _ => continue,
                };
                if n.ends_with("-width") {
                    b.width = border_width(v, &u).unwrap_or(b.width).max(0.0);
                } else if n.ends_with("-style") {
                    b.style = border_style(lower_str);
                } else if let Some(c) = color(v) {
                    b.color = c;
                }
            }
            "border-top-left-radius" | "border-top-right-radius" | "border-bottom-right-radius" | "border-bottom-left-radius" => {
                let i = match name {
                    "border-top-left-radius" => 0,
                    "border-top-right-radius" => 1,
                    "border-bottom-right-radius" => 2,
                    _ => 3,
                };
                let radii = split_ws(v).into_iter().map(|w| len(w).filter(|l| l.is_size() && !crate::length::negative_literal(w))).collect::<Option<Vec<_>>>();
                match radii.as_deref() {
                    Some([r]) => s.radius[i] = [r.clone(), r.clone()],
                    Some([x, y]) => s.radius[i] = [x.clone(), y.clone()],
                    _ => {}
                }
            }
            "box-sizing" => s.box_sizing_border = lower == "border-box",
            "flex-direction" => {
                s.flex_direction = match lower.as_ref() {
                    "row-reverse" => FlexDirection::RowReverse,
                    "column" => FlexDirection::Column,
                    "column-reverse" => FlexDirection::ColumnReverse,
                    _ => FlexDirection::Row,
                }
            }
            "flex-wrap" => {
                s.flex_wrap = match lower.as_ref() {
                    "wrap" => Wrap::Wrap,
                    "wrap-reverse" => Wrap::WrapReverse,
                    _ => Wrap::NoWrap,
                }
            }
            "flex-grow" => s.flex_grow = v.parse().unwrap_or(s.flex_grow),
            "flex-shrink" => s.flex_shrink = v.parse().unwrap_or(s.flex_shrink),
            "flex-basis" => s.flex_basis = if lower == "content" { Length::Auto } else { len(v).unwrap_or_else(|| s.flex_basis.clone()) },
            "align-items" => s.align_items = align(v).unwrap_or(s.align_items),
            "align-self" => s.align_self = align(v).unwrap_or(s.align_self),
            "align-content" => s.align_content = align(v).unwrap_or(s.align_content),
            "justify-content" => s.justify_content = align(v).unwrap_or(s.justify_content),
            "justify-items" => s.justify_items = align(v).unwrap_or(s.justify_items),
            "justify-self" => s.justify_self = align(v).unwrap_or(s.justify_self),
            "row-gap" => s.row_gap = if lower == "normal" { Length::ZERO } else { len(v).unwrap_or_else(|| s.row_gap.clone()) },
            "column-gap" => s.column_gap = if lower == "normal" { Length::ZERO } else { len(v).unwrap_or_else(|| s.column_gap.clone()) },
            "order" => s.order = v.parse().unwrap_or(0),
            "unicode-bidi" => {
                s.unicode_bidi = match lower.as_ref() {
                    "embed" => UnicodeBidi::Embed,
                    "isolate" | "-webkit-isolate" => UnicodeBidi::Isolate,
                    "bidi-override" => UnicodeBidi::BidiOverride,
                    "isolate-override" | "-webkit-isolate-override" => UnicodeBidi::IsolateOverride,
                    "plaintext" | "-webkit-plaintext" => UnicodeBidi::Plaintext,
                    _ => UnicodeBidi::Normal,
                }
            }
            "grid-template-columns" => s.grid_mut().columns = track_list(v, &u).unwrap_or(TrackList::None),
            "grid-template-rows" => s.grid_mut().rows = track_list(v, &u).unwrap_or(TrackList::None),
            "grid-auto-rows" => s.grid_mut().auto_rows = split_ws(v).into_iter().filter_map(|t| track(t, &u)).collect(),
            "grid-auto-flow" => s.grid_mut().auto_flow_column = lower.contains("column"),
            "grid-column-start" => {
                let grid = s.grid_mut();
                grid.column.0 = grid_line(v);
                grid.column_set.0 = true;
            }
            "grid-column-end" => {
                let grid = s.grid_mut();
                grid.column.1 = grid_line(v);
                grid.column_set.1 = true;
            }
            "grid-row-start" => {
                let grid = s.grid_mut();
                grid.row.0 = grid_line(v);
                grid.row_set.0 = true;
            }
            "grid-row-end" => {
                let grid = s.grid_mut();
                grid.row.1 = grid_line(v);
                grid.row_set.1 = true;
            }
            "grid-column" => {
                let grid = s.grid_mut();
                let mut pair = grid.column;
                if grid_shorthand(v, &mut pair) {
                    grid.column = pair;
                    grid.column_set = (true, true);
                }
            }
            "grid-row" => {
                let grid = s.grid_mut();
                let mut pair = grid.row;
                if grid_shorthand(v, &mut pair) {
                    grid.row = pair;
                    grid.row_set = (true, true);
                }
            }
            "grid-template-areas" => {
                if let Some(areas) = grid_areas(v) {
                    s.grid_mut().areas = areas;
                }
            }
            "grid-area" => {
                let parts: Vec<&str> = v.split('/').map(str::trim).collect();
                if !parts.is_empty() && parts.len() <= 4 && parts.iter().all(|part| !part.is_empty()) {
                    if parts.len() == 1 && let Some(name) = grid_ident(parts[0]) {
                        let grid = s.grid_mut();
                        grid.area = Some(name);
                        grid.row = (GridLine::Auto, GridLine::Auto);
                        grid.column = (GridLine::Auto, GridLine::Auto);
                        grid.row_set = (false, false);
                        grid.column_set = (false, false);
                    } else {
                        let at = |index: usize| parts.get(index).map_or(GridLine::Auto, |part| grid_line(part));
                        let grid = s.grid_mut();
                        grid.area = None;
                        grid.row = (at(0), at(2));
                        grid.column = (at(1), at(3));
                        grid.row_set = (true, true);
                        grid.column_set = (true, true);
                    }
                }
            }
            "overflow-x" | "overflow-y" => {
                let o = match lower.as_ref() {
                    "hidden" | "clip" => Overflow::Hidden,
                    "scroll" | "auto" | "overlay" => Overflow::Scroll,
                    _ => Overflow::Visible,
                };
                if name == "overflow-x" { s.overflow_x = o } else { s.overflow_y = o }
            }
            "z-index" => s.z_index = v.parse().ok(),
            "opacity" => {
                s.opacity = v
                    .strip_suffix('%')
                    .and_then(|p| p.parse::<f32>().ok().map(|x| x / 100.0))
                    .or_else(|| v.parse().ok())
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0)
            }
            "visibility" => s.visible = lower == "visible",
            "accent-color" => s.accent_color = if lower == "auto" { None } else { color(v).or(s.accent_color) },
            "appearance" | "-webkit-appearance" => s.appearance_none = lower == "none",
            "background-color" => s.background_color = color(v).unwrap_or(s.background_color),
            "background-image" => {
                let (layers, imgs): (Vec<_>, Vec<_>) = parse_image_layers(v, &u).into_iter().unzip();
                let count = crate::tokens::split_top(v, ',').len().max(1);
                if !imgs.is_empty() || count > 1 || s.effects.is_some() {
                    let effects = s.effects_mut();
                    effects.background_images = imgs;
                    effects.background_layers = layers;
                    effects.background_layer_count = count;
                }
            }
            "background-size" | "mask-size" => {
                let sizes = crate::tokens::split_top(v, ',').into_iter().map(|size| TileSize::parse(size, &u)).collect::<Option<Vec<_>>>();
                // The initial value, which a plain `background` sets, adds no effects to a box without any.
                if let Some(sizes) = sizes.filter(|sizes| s.effects.is_some() || sizes.iter().any(|size| *size != TileSize::AUTO)) {
                    let fx = s.effects_mut();
                    if name == "background-size" { fx.background_size = sizes } else { fx.mask_size = sizes }
                }
            }
            "background-repeat" | "mask-repeat" => {
                let repeats = crate::tokens::split_top(&lower, ',').into_iter().map(BackgroundRepeat::parse).collect::<Option<Vec<_>>>();
                // A plain `background` sets the initial value, which adds no effects to a box without any.
                if let Some(repeats) = repeats.filter(|r| !r.is_empty() && (s.effects.is_some() || lower != "repeat")) {
                    let fx = s.effects_mut();
                    if name == "background-repeat" { fx.background_repeat = repeats } else { fx.mask_repeat = repeats }
                }
            }
            "background-origin" => {
                let areas = crate::tokens::split_top(&lower, ',').into_iter().map(BoxArea::parse).collect::<Option<Vec<_>>>();
                if let Some(areas) = areas.filter(|areas| s.effects.is_some() || areas.iter().any(|area| *area != BoxArea::Padding)) {
                    s.effects_mut().background_origin = areas;
                }
            }
            "background-position" | "mask-position" => {
                // The initial value, which a plain `background` sets, adds no effects to a box without any.
                if s.effects.is_none() && lower_str == "0% 0%" {
                    continue;
                }
                let layers = crate::tokens::split_top(v, ',');
                let fx = s.effects_mut();
                let positions = layers.into_iter().map(|l| parse_position(l, &u)).collect();
                if name == "background-position" { fx.background_position = positions } else { fx.mask_position = positions }
            }
            "mask-image" => {
                let (layers, images): (Vec<_>, Vec<_>) = parse_image_layers(v, &u).into_iter().unzip();
                if !images.is_empty() || s.effects.is_some() {
                    let fx = s.effects_mut();
                    fx.mask_images = images;
                    fx.mask_layers = layers;
                }
            }
            "clip-path" | "-webkit-clip-path" => {
                let clip = parse_clip(v, &u);
                if clip.is_some() || s.effects.is_some() {
                    s.effects_mut().clip = clip;
                }
            }
            "background-blend-mode" => {
                let mut blends: Vec<Blend> = crate::tokens::split_top(v, ',').into_iter().map(parse_blend).collect();
                if blends.iter().all(|b| *b == Blend::Normal) {
                    blends.clear();
                }
                if !blends.is_empty() || s.effects.is_some() {
                    s.effects_mut().background_blend = blends;
                }
            }
            "mix-blend-mode" => {
                let blend = parse_blend(v);
                if blend != Blend::Normal || s.effects.is_some() {
                    s.effects_mut().blend = blend;
                }
            }
            "outline-width" | "outline-style" | "outline-color" | "outline-offset" => {
                outline_color |= name == "outline-color";
                let fx = s.effects_mut();
                match name {
                    "outline-width" => fx.outline.width = border_width(v, &u).unwrap_or(fx.outline.width),
                    "outline-style" => fx.outline.style = border_style(lower_str),
                    "outline-color" => fx.outline.color = color(v).unwrap_or(current),
                    _ => fx.outline_offset = len(v).and_then(|l| l.fixed()).unwrap_or(0.0),
                }
            }
            "box-shadow" => {
                let sh = parse_shadows(v, &u);
                if !sh.is_empty() || s.effects.is_some() {
                    s.effects_mut().shadows = sh;
                }
            }
            "text-shadow" => {
                let sh: Vec<Shadow> = crate::tokens::split_top(v, ',').into_iter()
                    .filter_map(|layer| crate::paint::parse_drop_shadow(layer, &u)).collect();
                if !sh.is_empty() || s.effects.is_some() {
                    s.effects_mut().text_shadows = sh;
                }
            }
            "transform" => {
                prop_transform = Some(parse_transforms(v, &u));
            }
            "translate" => {
                let tr = parse_transforms(&format!("translate({})", split_ws(v).join(",")), &u);
                if !tr.is_empty() {
                    prop_translate = Some(tr);
                }
            }
            "scale" => {
                let tr = parse_transforms(&format!("scale({})", split_ws(v).join(",")), &u);
                if !tr.is_empty() {
                    prop_scale = Some(tr);
                }
            }
            "rotate" => {
                let tr = parse_transforms(&format!("rotate({v})"), &u);
                if !tr.is_empty() {
                    prop_rotate = Some(tr);
                }
            }
            "transform-origin" => {
                // A third value is the depth of the origin, which a flat transform doesn't use.
                let o = match split_ws(v).as_slice() {
                    [_] | [_, _] => parse_position(v, &u),
                    [x, y, z] if len(z).is_some_and(|z| z.fixed().is_some()) => parse_position(&format!("{x} {y}"), &u),
                    _ => continue,
                };
                if o != [Length::pct(50.0), Length::pct(50.0)] || s.effects.is_some() {
                    s.effects_mut().transform_origin = o;
                }
            }
            "filter" => {
                let filter = parse_filter(v, &u);
                if !filter.is_empty() || s.effects.is_some() {
                    s.effects_mut().filter = filter;
                }
            }
            crate::effects::PROPERTY => {
                if let Some(layers) = crate::effects::parse(v) && (!layers.is_empty() || s.effects.is_some()) {
                    s.effects_mut().layers = layers;
                }
            }
            material::PROPERTY => {
                let material = Material::parse(v);
                if material.is_some() || s.effects.is_some() {
                    s.effects_mut().material = material;
                }
            }
            "backdrop-filter" | "-webkit-backdrop-filter" => {
                let mut steps = Vec::new();
                for op in parse_filter(v, &u) {
                    match (steps.last_mut(), op) {
                        (Some(FilterOp::Blur(prev)), FilterOp::Blur(v)) => *prev = prev.hypot(v),
                        (_, FilterOp::DropShadow(_)) => {}
                        _ => steps.push(op),
                    }
                }
                if !steps.is_empty() || s.effects.is_some() {
                    s.effects_mut().backdrop_filter = steps;
                }
            }
            "object-position" if is_position(v, &u) => s.object_position = parse_position(v, &u),
            "object-fit" => {
                s.object_fit = match lower.as_ref() {
                    "contain" => ObjectFit::Contain,
                    "cover" => ObjectFit::Cover,
                    "none" => ObjectFit::None,
                    "scale-down" => ObjectFit::ScaleDown,
                    _ => ObjectFit::Fill,
                }
            }
            "font-weight" => s.font_weight = weight(v, parent.font_weight).unwrap_or(s.font_weight),
            "font-family" => s.font_family = Arc::from(v),
            "font-style" => s.italic = lower == "italic" || lower.starts_with("oblique"),
            "line-height" => {
                s.line_height = if lower == "normal" {
                    LineHeight::Normal
                } else if let Ok(f) = v.parse::<f32>() {
                    LineHeight::Factor(f)
                } else {
                    len(v).and_then(|l| l.resolve(s.font_size)).map_or(s.line_height, LineHeight::Px)
                }
            }
            "letter-spacing" => {
                s.letter_spacing = if lower == "normal" { 0.0 } else { len(v).and_then(|l| l.resolve(s.font_size)).unwrap_or(s.letter_spacing) }
            }
            "font-variant-numeric" => s.numeric = NumericVariant::parse(v).unwrap_or(s.numeric),
            "font-feature-settings" if lower == "normal" => s.font_features = None,
            "font-feature-settings" => {
                if let Some(features) = parse_features(v) {
                    s.font_features = Some(features.into_iter().map(feature_css).collect::<Vec<_>>().join(", ").into());
                }
            }
            "text-align" => {
                s.text_align = match lower.as_ref() {
                    "center" | "-webkit-center" => TextAlign::Center,
                    "end" => TextAlign::End,
                    "left" | "-webkit-left" => TextAlign::Left,
                    "right" | "-webkit-right" => TextAlign::Right,
                    "justify" => TextAlign::Justify,
                    _ => TextAlign::Start,
                }
            }
            "text-transform" => {
                s.text_transform = match lower.as_ref() {
                    "uppercase" => TextTransform::Upper,
                    "lowercase" => TextTransform::Lower,
                    "capitalize" => TextTransform::Capitalize,
                    _ => TextTransform::None,
                }
            }
            "text-indent" => {
                if let Some(to) = len(v).filter(Length::is_size) {
                    s.set_text(|t| t.indent = to);
                }
            }
            "word-spacing" => { let to = px(v); s.set_text(|t| t.word_spacing = to) }
            "-webkit-text-stroke-width" => { let to = border_width(v, &u).unwrap_or(0.0); s.set_text(|t| t.stroke_width = to) }
            "paint-order" => { let to = lower.starts_with("stroke"); s.set_text(|t| t.stroke_under = to) }
            "-webkit-text-stroke-color" => { let to = ink(v); s.set_text(|t| t.stroke_color = to) }
            "word-break" => { let to = matches!(lower.as_ref(), "break-all" | "break-word"); s.set_text(|t| t.break_words = to) }
            "overflow-wrap" | "word-wrap" => {
                let to = match lower.as_ref() {
                    "break-word" => WordBreak::BreakWord,
                    "anywhere" => WordBreak::Anywhere,
                    _ => WordBreak::Normal,
                };
                s.set_text(|t| t.breaks = to);
            }
            "writing-mode" => {
                let to = match lower.as_ref() {
                    "vertical-rl" | "sideways-rl" | "tb-rl" | "tb" => Writing::VerticalRl,
                    "vertical-lr" => Writing::VerticalLr,
                    "sideways-lr" => Writing::SidewaysLr,
                    _ => Writing::Horizontal,
                };
                s.set_text(|t| t.writing = to);
            }
            "text-decoration-style" => {
                let to = match lower.as_ref() {
                    "double" => LineStyle::Double,
                    "dotted" => LineStyle::Dotted,
                    "dashed" => LineStyle::Dashed,
                    "wavy" => LineStyle::Wavy,
                    _ => LineStyle::Solid,
                };
                s.set_text(|t| t.line.style = to);
            }
            "text-decoration-color" => { let to = ink(v); s.set_text(|t| t.line.color = to) }
            "text-decoration-thickness" => { let to = len(v).and_then(|l| l.resolve(s.font_size)); s.set_text(|t| t.line.thickness = to) }
            "text-underline-offset" => { let to = len(v).and_then(|l| l.resolve(s.font_size)); s.set_text(|t| t.line.offset = to) }
            "background-clip" => {
                let clips = crate::tokens::split_top(&lower, ',').into_iter().map(BackgroundClip::parse).collect::<Option<Vec<_>>>();
                if let Some(clips) = clips.filter(|clips| s.effects.is_some() || clips.iter().any(|clip| *clip != BackgroundClip::Box(BoxArea::Border))) {
                    s.effects_mut().background_clip = clips;
                }
            }
            "text-wrap-style" => { let to = lower == "balance"; s.set_text(|t| t.balance = to) }
            "white-space" | "text-wrap" | "text-wrap-mode" => {
                if name == "text-wrap" {
                    let to = lower.contains("balance");
                    s.set_text(|t| t.balance = to);
                }
                s.white_space = match lower.as_ref() {
                    "nowrap" => WhiteSpace::NoWrap,
                    "pre" => WhiteSpace::Pre,
                    "pre-wrap" | "break-spaces" => WhiteSpace::PreWrap,
                    "pre-line" => WhiteSpace::PreLine,
                    "wrap" | "normal" | "balance" | "pretty" => WhiteSpace::Normal,
                    _ => s.white_space,
                }
            }
            "text-decoration-line" => {
                s.underline = lower.contains("underline");
                s.overline = lower.contains("overline");
                s.line_through = lower.contains("line-through");
            }
            "text-overflow" => s.text_overflow_ellipsis = lower == "ellipsis",
            "-webkit-line-clamp" | "line-clamp" => s.line_clamp = v.parse().ok(),
            "cursor" => s.cursor_pointer = lower == "pointer",
            "-webkit-text-fill-color" => text_fill = color(v),
            _ => {}
        }
    }
    if !outline_color && let Some(fx) = s.effects.as_deref_mut() {
        fx.outline.color = inherited_outline.unwrap_or(current);
    }
    if prop_transform.is_some() || prop_translate.is_some() || prop_scale.is_some() || prop_rotate.is_some() {
        // CSS Transforms Level 2: translate, then rotate, then scale, then transform.
        let mut combined = Vec::new();
        if let Some(tr) = prop_translate {
            combined.extend(tr);
        }
        if let Some(tr) = prop_rotate {
            combined.extend(tr);
        }
        if let Some(tr) = prop_scale {
            combined.extend(tr);
        }
        if let Some(tr) = prop_transform {
            combined.extend(tr);
        }
        if !combined.is_empty() || s.effects.is_some() {
            s.effects_mut().transforms = combined;
        }
    }
    if let Some(material) = s.material() {
        s.effects_mut().apply_material(material);
    }
    if let Some(fx) = s.effects.as_deref_mut() { fx.compose_layers(); }
    // The usual way to write a line limit. Browsers lay its text out as in a block.
    let is = |name: &str, value: &str| get(name).is_some_and(|v| v.trim().eq_ignore_ascii_case(value));
    if s.line_clamp.is_some_and(|n| n > 0) && is("display", "-webkit-box") && is("-webkit-box-orient", "vertical") {
        s.display = Display::Block;
    }
    // Clear text only makes sense over its own background: without one it would vanish.
    if let Some(fill) = text_fill
        && (fill.is_visible() || s.clips_to_text())
    {
        s.color = fill;
    }
    // A box as wide as its container but no wider than its content fits its content.
    if matches!(s.max_width, Length::MaxContent | Length::FitContent) && (s.width.is_auto() || s.width == Length::pct(100.0)) {
        s.width = Length::FitContent;
        s.max_width = Length::Auto;
    }
    // Absolute and floated boxes are blockified, as CSS does.
    if matches!(s.position, Position::Absolute | Position::Fixed) {
        s.display = match s.display {
            Display::Inline | Display::InlineBlock => Display::Block,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            d => d,
        };
    }
    s
}

fn apply_inherit(s: &mut ComputedStyle, p: &ComputedStyle, name: &str) {
    match name {
        "appearance" | "-webkit-appearance" => s.appearance_none = p.appearance_none,
        material::PROPERTY => s.effects_mut().material = p.material(),
        crate::effects::PROPERTY => {
            if let Some(from) = p.effects.as_deref() && !from.layers.is_empty() {
                s.effects_mut().layers.clone_from(&from.layers);
            } else if s.effects.is_some() {
                s.effects_mut().layers.clear();
            }
        }
        "backdrop-filter" | "-webkit-backdrop-filter" => {
            if let Some(from) = p.effects.as_deref() {
                s.effects_mut().backdrop_filter = from.authored_backdrop_filter().to_vec();
            } else if s.effects.is_some() {
                s.effects_mut().backdrop_filter.clear();
            }
        }
        "background-color" => s.background_color = p.background_color,
        "object-fit" => s.object_fit = p.object_fit,
        "object-position" => s.object_position.clone_from(&p.object_position),
        "background-repeat" => {
            let repeats = p.effects.as_deref().map(|e| e.background_repeat.clone()).unwrap_or_default();
            if !repeats.is_empty() || s.effects.is_some() {
                s.effects_mut().background_repeat = repeats;
            }
        }
        "background-image" | "background-size" | "background-position" | "background-origin" | "background-clip" | "background-blend-mode" | "mix-blend-mode" | "filter"
        | "clip-path" | "-webkit-clip-path" | "outline-width" | "outline-style" | "outline-color" | "outline-offset" | "mask-image" | "mask-size" | "mask-position" | "mask-repeat"
            if s.effects.is_some() || p.effects.is_some() =>
        {
            let from = p.effects.clone().unwrap_or_default();
            let fx = s.effects_mut();
            match name.trim_start_matches("-webkit-") {
                "background-image" => {
                    fx.background_images = from.background_images.clone();
                    fx.background_layers = from.background_layers.clone();
                    fx.background_layer_count = from.background_layer_count;
                }
                "background-size" => fx.background_size = from.background_size.clone(),
                "background-position" => fx.background_position = from.background_position.clone(),
                "background-origin" => fx.background_origin = from.background_origin.clone(),
                "background-clip" => fx.background_clip = from.background_clip.clone(),
                "background-blend-mode" => fx.background_blend = from.background_blend.clone(),
                "filter" => fx.filter = from.authored_filter().to_vec(),
                "mix-blend-mode" => fx.blend = from.blend,
                "clip-path" => fx.clip = from.clip.clone(),
                "outline-width" => fx.outline.width = from.outline.width,
                "outline-style" => fx.outline.style = from.outline.style,
                "outline-color" => fx.outline.color = from.outline.color,
                "outline-offset" => fx.outline_offset = from.outline_offset,
                "mask-image" => {
                    fx.mask_images = from.mask_images.clone();
                    fx.mask_layers = from.mask_layers.clone();
                }
                "mask-size" => fx.mask_size = from.mask_size.clone(),
                "mask-position" => fx.mask_position = from.mask_position.clone(),
                _ => fx.mask_repeat = from.mask_repeat.clone(),
            }
        }
        "display" => s.display = p.display,
        "row-gap" => s.row_gap.clone_from(&p.row_gap),
        "column-gap" => s.column_gap.clone_from(&p.column_gap),
        "align-items" => s.align_items = p.align_items,
        "justify-content" => s.justify_content = p.justify_content,
        "opacity" => s.opacity = p.opacity,
        "unicode-bidi" => s.unicode_bidi = p.unicode_bidi,
        _ => {
            copy_box_property(s, p, name);
            copy_text_property(s, p.text.as_deref(), name);
        }
    }
}

/// Copies one text property from `from`, or sets its initial value.
fn copy_text_property(s: &mut ComputedStyle, from: Option<&TextDetail>, name: &str) {
    let copy: fn(&mut TextDetail, &TextDetail) = match name {
        "text-indent" => |t, f| t.indent.clone_from(&f.indent),
        "word-spacing" => |t, f| t.word_spacing = f.word_spacing,
        "-webkit-text-stroke-width" => |t, f| t.stroke_width = f.stroke_width,
        "-webkit-text-stroke-color" => |t, f| t.stroke_color = f.stroke_color,
        "paint-order" => |t, f| t.stroke_under = f.stroke_under,
        "text-wrap" | "text-wrap-style" => |t, f| t.balance = f.balance,
        "word-break" => |t, f| t.break_words = f.break_words,
        "overflow-wrap" | "word-wrap" => |t, f| t.breaks = f.breaks,
        "writing-mode" => |t, f| t.writing = f.writing,
        "text-decoration-style" => |t, f| t.line.style = f.line.style,
        "text-decoration-color" => |t, f| t.line.color = f.line.color,
        "text-decoration-thickness" => |t, f| t.line.thickness = f.line.thickness,
        "text-underline-offset" => |t, f| t.line.offset = f.line.offset,
        _ => return,
    };
    let initial = TextDetail::default();
    s.set_text(|t| copy(t, from.unwrap_or(&initial)));
}

/// Copies one sized or sided property (the ones flow-relative names resolve to) from `from`.
fn copy_box_property(s: &mut ComputedStyle, from: &ComputedStyle, name: &str) {
    fn side<T: Clone>(e: &mut Edges<T>, f: &Edges<T>, side: &str) {
        match side {
            "top" => e.top = f.top.clone(),
            "right" => e.right = f.right.clone(),
            "bottom" => e.bottom = f.bottom.clone(),
            "left" => e.left = f.left.clone(),
            _ => {}
        }
    }
    match name {
        "width" => s.width = from.width.clone(),
        "height" => s.height = from.height.clone(),
        "min-width" => s.min_width = from.min_width.clone(),
        "min-height" => s.min_height = from.min_height.clone(),
        "max-width" => s.max_width = from.max_width.clone(),
        "max-height" => s.max_height = from.max_height.clone(),
        "top" | "right" | "bottom" | "left" => side(&mut s.inset, &from.inset, name),
        "appearance" | "-webkit-appearance" => s.appearance_none = from.appearance_none,
        "border-top-left-radius" => s.radius[0] = from.radius[0].clone(),
        "border-top-right-radius" => s.radius[1] = from.radius[1].clone(),
        "border-bottom-right-radius" => s.radius[2] = from.radius[2].clone(),
        "border-bottom-left-radius" => s.radius[3] = from.radius[3].clone(),
        n => {
            if let Some(rest) = n.strip_prefix("margin-") {
                side(&mut s.margin, &from.margin, rest);
            } else if let Some(rest) = n.strip_prefix("padding-") {
                side(&mut s.padding, &from.padding, rest);
            } else if let Some(rest) = n.strip_prefix("border-")
                && let Some((edge, part)) = rest.split_once('-')
            {
                let (target, source) = match edge {
                    "top" => (&mut s.border.top, from.border.top),
                    "right" => (&mut s.border.right, from.border.right),
                    "bottom" => (&mut s.border.bottom, from.border.bottom),
                    "left" => (&mut s.border.left, from.border.left),
                    _ => return,
                };
                match part {
                    "width" => target.width = source.width,
                    "style" => target.style = source.style,
                    "color" => target.color = source.color,
                    _ => {}
                }
            }
        }
    }
}
