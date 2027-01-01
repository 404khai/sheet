//! Computed CSS → Taffy styles.

use sheet_css::length::Length;
use sheet_css::style::{self as css, Align, ComputedStyle, Display, Edges, GridLine, Overflow, Track, TrackList};
use taffy::geometry::Point;
use taffy::prelude::*;
use taffy::style::{
    AlignContent, AlignItems, BoxSizing, GridAutoFlow, GridPlacement, GridTemplateArea, GridTemplateAreas, MaxTrackSizingFunction, MinTrackSizingFunction,
    Overflow as TOverflow, Position as TPosition, RepetitionCount,
};

use crate::tree::Lengths;

/// A length Taffy can resolve, or `None` for `auto` and the content keywords.
fn resolvable(l: &Length, signed: bool, lengths: &mut Lengths) -> Option<LengthPercentage> {
    let least = |v: f32| if signed { v } else { v.max(0.0) };
    Some(match *l {
        Length::Calc { px, pct: 0.0 } => LengthPercentage::length(least(px)),
        Length::Calc { px: 0.0, pct } => LengthPercentage::percent(least(pct) / 100.0),
        Length::Calc { .. } | Length::Math(_) => LengthPercentage::calc(lengths.handle(l.clone(), signed)),
        Length::Auto | Length::MinContent | Length::MaxContent | Length::FitContent => return None,
    })
}

/// A size, padding, gap or track, which stop at zero.
fn lp(l: &Length, lengths: &mut Lengths) -> Option<LengthPercentage> {
    resolvable(l, false, lengths)
}

/// A margin or an inset, which can be negative.
fn signed(l: &Length, lengths: &mut Lengths) -> LengthPercentageAuto {
    resolvable(l, true, lengths).map_or_else(LengthPercentageAuto::auto, Into::into)
}

fn dim(l: &Length, lengths: &mut Lengths) -> Dimension {
    match l {
        Length::MinContent => Dimension::min_content(),
        Length::MaxContent => Dimension::max_content(),
        Length::FitContent => Dimension::fit_content(),
        l => lp(l, lengths).map_or_else(Dimension::auto, Into::into),
    }
}

/// `min-width` and the like.
fn limit(l: &Length, lengths: &mut Lengths) -> LengthPercentageAuto {
    lp(l, lengths).map_or_else(LengthPercentageAuto::auto, Into::into)
}

/// Padding or a gap, where `auto` is nothing.
fn space(l: &Length, lengths: &mut Lengths) -> LengthPercentage {
    lp(l, lengths).unwrap_or(LengthPercentage::length(0.0))
}

fn align_items(a: Option<Align>) -> Option<AlignItems> {
    a.map(|a| match a {
        Align::Start => AlignItems::FLEX_START,
        Align::End => AlignItems::FLEX_END,
        Align::Center => AlignItems::CENTER,
        Align::Stretch => AlignItems::STRETCH,
        Align::Baseline => AlignItems::BASELINE,
        Align::SpaceBetween | Align::SpaceAround | Align::SpaceEvenly => AlignItems::STRETCH,
    })
}

fn align_content(a: Option<Align>) -> Option<AlignContent> {
    a.map(|a| match a {
        Align::Start | Align::Baseline => AlignContent::FLEX_START,
        Align::End => AlignContent::FLEX_END,
        Align::Center => AlignContent::CENTER,
        Align::Stretch => AlignContent::STRETCH,
        Align::SpaceBetween => AlignContent::SPACE_BETWEEN,
        Align::SpaceAround => AlignContent::SPACE_AROUND,
        Align::SpaceEvenly => AlignContent::SPACE_EVENLY,
    })
}

fn track_fn(t: &Track, lengths: &mut Lengths) -> TrackSizingFunction {
    match t {
        Track::Fixed(l) => lp(l, lengths).map_or_else(auto, Into::into),
        Track::Fr(f) => fr(*f),
        Track::Auto => auto(),
        Track::MinContent => min_content(),
        Track::MaxContent => max_content(),
        Track::MinMax(a, b) => minmax(min_track(a, lengths), max_track(b, lengths)),
    }
}

fn min_track(t: &Track, lengths: &mut Lengths) -> MinTrackSizingFunction {
    match t {
        Track::Fixed(l) => lp(l, lengths).map_or_else(auto, Into::into),
        Track::MinContent => min_content(),
        Track::MaxContent => max_content(),
        _ => auto(),
    }
}

fn max_track(t: &Track, lengths: &mut Lengths) -> MaxTrackSizingFunction {
    match t {
        Track::Fixed(l) => lp(l, lengths).map_or_else(auto, Into::into),
        Track::Fr(f) => fr(*f),
        Track::MinContent => min_content(),
        Track::MaxContent => max_content(),
        _ => auto(),
    }
}

fn template(list: &TrackList, lengths: &mut Lengths) -> Vec<GridTemplateComponent<String>> {
    match list {
        TrackList::None => Vec::new(),
        TrackList::Tracks(ts) => ts.iter().map(|t| GridTemplateComponent::Single(track_fn(t, lengths))).collect(),
        TrackList::AutoRepeat { fit, track } => vec![repeat(if *fit { RepetitionCount::AutoFit } else { RepetitionCount::AutoFill }, vec![track_fn(track, lengths)])],
    }
}

fn template_areas(areas: &[Vec<Option<String>>]) -> Option<GridTemplateAreas<String>> {
    let row_count = u16::try_from(areas.len()).ok()?;
    let column_count = u16::try_from(areas.first()?.len()).ok()?;
    let mut named: Vec<GridTemplateArea<String>> = Vec::new();
    for row in areas {
        for cell in row.iter().flatten() {
            if named.iter().any(|area| area.name == *cell) {
                continue;
            }
            let mut bounds: Option<(usize, usize, usize, usize)> = None;
            for (r, cells) in areas.iter().enumerate() {
                for (c, other) in cells.iter().enumerate() {
                    if other.as_deref() != Some(cell.as_str()) {
                        continue;
                    }
                    bounds = Some(match bounds {
                        None => (r, c, r + 1, c + 1),
                        Some((r0, c0, r1, c1)) => (r0.min(r), c0.min(c), r1.max(r + 1), c1.max(c + 1)),
                    });
                }
            }
            let (r0, c0, r1, c1) = bounds?;
            named.push(GridTemplateArea {
                name: cell.clone(),
                row_start: u16::try_from(r0).ok()?,
                row_end: u16::try_from(r1).ok()?,
                column_start: u16::try_from(c0).ok()?,
                column_end: u16::try_from(c1).ok()?,
            });
        }
    }
    Some(GridTemplateAreas { areas: named, row_count, column_count })
}

fn placement(l: GridLine) -> GridPlacement<String> {
    match l {
        GridLine::Auto => GridPlacement::Auto,
        GridLine::Line(n) => line(n),
        GridLine::Span(n) => span(n),
    }
}

fn overflow(o: Overflow) -> TOverflow {
    match o {
        Overflow::Visible => TOverflow::Visible,
        Overflow::Hidden => TOverflow::Hidden,
        Overflow::Scroll => TOverflow::Hidden,
    }
}

/// How a box takes part in its parent's layout, after blockification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outer {
    Block,
    /// An atomic inline (inline-block, inline-flex, replaced): shrink-to-fit.
    InlineAtomic,
}

/// How far `position: relative` moves a box along an axis, when no percentage is involved: by
/// `start`, or back by `end` when `start` is `auto`.
pub fn fixed_shift(start: &Length, end: &Length) -> Option<f32> {
    if start.is_auto() { end.fixed().map(|v| -v) } else { start.fixed() }
}

pub fn map(s: &ComputedStyle, outer: Outer, parent_is_flex_or_grid: bool, lengths: &mut Lengths) -> Style {
    let display = match s.display {
        Display::Flex | Display::InlineFlex => taffy::style::Display::Flex,
        Display::Grid | Display::InlineGrid => taffy::style::Display::Grid,
        Display::None => taffy::style::Display::None,
        _ => taffy::style::Display::Block,
    };
    let mut style = Style {
        display,
        direction: if s.direction.is_rtl() { taffy::style::Direction::Rtl } else { taffy::style::Direction::Ltr },
        box_sizing: if s.box_sizing_border { BoxSizing::BorderBox } else { BoxSizing::ContentBox },
        position: match s.position {
            css::Position::Absolute | css::Position::Fixed => TPosition::Absolute,
            _ => TPosition::Relative,
        },
        overflow: Point { x: overflow(s.overflow_x), y: overflow(s.overflow_y) },
        scrollbar_width: 0.0,
        size: Size { width: dim(&s.width, lengths), height: dim(&s.height, lengths) },
        min_size: Size { width: limit(&s.min_width, lengths), height: limit(&s.min_height, lengths) },
        max_size: Size { width: limit(&s.max_width, lengths), height: limit(&s.max_height, lengths) },
        aspect_ratio: s.aspect_ratio,
        margin: Rect {
            left: signed(&s.margin.left, lengths),
            right: signed(&s.margin.right, lengths),
            top: signed(&s.margin.top, lengths),
            bottom: signed(&s.margin.bottom, lengths),
        },
        padding: Rect {
            left: space(&s.padding.left, lengths),
            right: space(&s.padding.right, lengths),
            top: space(&s.padding.top, lengths),
            bottom: space(&s.padding.bottom, lengths),
        },
        border: Rect {
            left: LengthPercentage::length(s.border.left.used_width()),
            right: LengthPercentage::length(s.border.right.used_width()),
            top: LengthPercentage::length(s.border.top.used_width()),
            bottom: LengthPercentage::length(s.border.bottom.used_width()),
        },
        align_items: align_items(s.align_items).unwrap_or(AlignItems::NORMAL),
        align_self: align_items(s.align_self),
        justify_items: align_items(s.justify_items).unwrap_or(AlignItems::NORMAL),
        justify_self: align_items(s.justify_self),
        align_content: align_content(s.align_content).unwrap_or(AlignContent::NORMAL),
        justify_content: align_content(s.justify_content).unwrap_or(AlignContent::NORMAL),
        gap: Size { width: space(&s.column_gap, lengths), height: space(&s.row_gap, lengths) },
        flex_direction: match s.flex_direction {
            css::FlexDirection::Row => FlexDirection::Row,
            css::FlexDirection::RowReverse => FlexDirection::RowReverse,
            css::FlexDirection::Column => FlexDirection::Column,
            css::FlexDirection::ColumnReverse => FlexDirection::ColumnReverse,
        },
        flex_wrap: match s.flex_wrap {
            css::Wrap::NoWrap => FlexWrap::NoWrap,
            css::Wrap::Wrap => FlexWrap::Wrap,
            css::Wrap::WrapReverse => FlexWrap::WrapReverse,
        },
        flex_basis: dim(&s.flex_basis, lengths),
        flex_grow: s.flex_grow,
        flex_shrink: s.flex_shrink,
        grid_template_columns: s.grid.as_deref().map_or_else(Vec::new, |g| template(&g.columns, lengths)),
        grid_template_rows: s.grid.as_deref().map_or_else(Vec::new, |g| template(&g.rows, lengths)),
        grid_template_areas: s.grid.as_deref().and_then(|g| template_areas(&g.areas)),
        grid_auto_rows: s.grid.as_deref().map_or_else(Vec::new, |g| g.auto_rows.iter().map(|t| track_fn(t, lengths)).collect()),
        grid_auto_flow: if s.grid.as_deref().is_some_and(|g| g.auto_flow_column) { GridAutoFlow::Column } else { GridAutoFlow::Row },
        grid_column: s.grid.as_deref().map_or(Line { start: GridPlacement::Auto, end: GridPlacement::Auto }, |g| Line { start: placement(g.column.0), end: placement(g.column.1) }),
        grid_row: s.grid.as_deref().map_or(Line { start: GridPlacement::Auto, end: GridPlacement::Auto }, |g| Line { start: placement(g.row.0), end: placement(g.row.1) }),
        ..Style::default()
    };
    // The painter applies a relative box's fixed offsets, which keeps their fractions, and
    // `sticky` has none. The rest need the containing block, which Taffy knows.
    let Edges { top, right, bottom, left } = &s.inset;
    let shifted = |start: &Length, end: &Length| match s.position {
        css::Position::Absolute | css::Position::Fixed => true,
        css::Position::Relative => fixed_shift(start, end).is_none(),
        css::Position::Static | css::Position::Sticky => false,
    };
    if shifted(left, right) {
        (style.inset.left, style.inset.right) = (signed(left, lengths), signed(right, lengths));
    }
    if shifted(top, bottom) {
        (style.inset.top, style.inset.bottom) = (signed(top, lengths), signed(bottom, lengths));
    }
    // An atomic inline in block flow shrinks to fit, as inline-block does.
    if outer == Outer::InlineAtomic && !parent_is_flex_or_grid && s.width.is_auto() {
        style.size.width = Dimension::fit_content();
    }
    style
}
