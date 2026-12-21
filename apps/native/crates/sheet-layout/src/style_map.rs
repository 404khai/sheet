//! Computed CSS → Taffy styles.
//!
//! `calc()` values that mix px and % lay out in two passes (see `build.rs`): the first pass
//! uses the percentage alone, the second resolves the sum against the parent the first pass
//! measured.

use sheet_css::length::Length;
use sheet_css::style::{self as css, Align, ComputedStyle, Display, GridLine, Overflow, Track, TrackList};
use taffy::geometry::Point;
use taffy::prelude::*;
use taffy::style::{
    AlignContent, AlignItems, BoxSizing, GridAutoFlow, GridPlacement, MaxTrackSizingFunction, MinTrackSizingFunction,
    Overflow as TOverflow, Position as TPosition, RepetitionCount,
};

/// A `calc()` that pass two fixes against the parent's measured size.
#[derive(Clone, Copy, Debug)]
pub enum CalcField {
    Width,
    Height,
    MinWidth,
    MaxWidth,
    MinHeight,
    MaxHeight,
    Left,
    Right,
    Top,
    Bottom,
}

pub struct Mapped {
    pub style: Style,
    pub calcs: Vec<(CalcField, f32, f32)>,
}

fn dim(l: Length, field: CalcField, calcs: &mut Vec<(CalcField, f32, f32)>) -> Dimension {
    match l {
        Length::Auto => Dimension::auto(),
        Length::Calc { px, pct } if pct == 0.0 => Dimension::length(px),
        Length::Calc { px, pct } if px == 0.0 => Dimension::percent(pct / 100.0),
        Length::Calc { px, pct } => {
            calcs.push((field, px, pct));
            Dimension::percent(pct / 100.0)
        }
        Length::MinContent => Dimension::min_content(),
        Length::MaxContent => Dimension::max_content(),
        Length::FitContent => Dimension::fit_content(),
    }
}

fn lpa(l: Length, field: Option<CalcField>, calcs: &mut Vec<(CalcField, f32, f32)>) -> LengthPercentageAuto {
    match l {
        Length::Calc { px, pct } if pct == 0.0 => LengthPercentageAuto::length(px),
        Length::Calc { px, pct } if px == 0.0 => LengthPercentageAuto::percent(pct / 100.0),
        Length::Calc { px, pct } => {
            if let Some(f) = field {
                calcs.push((f, px, pct));
            }
            LengthPercentageAuto::percent(pct / 100.0)
        }
        _ => LengthPercentageAuto::auto(),
    }
}

fn lp(l: Length) -> LengthPercentage {
    match l {
        Length::Calc { px, pct } if pct == 0.0 => LengthPercentage::length(px),
        // Padding and gaps with calc() keep their px part; percentages of them are rare.
        Length::Calc { px, pct } if px == 0.0 => LengthPercentage::percent(pct / 100.0),
        Length::Calc { px, .. } => LengthPercentage::length(px),
        _ => LengthPercentage::length(0.0),
    }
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

fn track_fn(t: &Track) -> TrackSizingFunction {
    match t {
        Track::Fixed(l) => match *l {
            Length::Calc { px, pct } if pct == 0.0 => length(px),
            Length::Calc { pct, .. } => percent(pct / 100.0),
            _ => auto(),
        },
        Track::Fr(f) => fr(*f),
        Track::Auto => auto(),
        Track::MinContent => min_content(),
        Track::MaxContent => max_content(),
        Track::MinMax(a, b) => minmax(min_track(a), max_track(b)),
    }
}

fn min_track(t: &Track) -> MinTrackSizingFunction {
    match t {
        Track::Fixed(Length::Calc { px, pct }) if *pct == 0.0 => length(*px),
        Track::Fixed(Length::Calc { pct, .. }) => percent(*pct / 100.0),
        Track::MinContent => min_content(),
        Track::MaxContent => max_content(),
        _ => auto(),
    }
}

fn max_track(t: &Track) -> MaxTrackSizingFunction {
    match t {
        Track::Fixed(Length::Calc { px, pct }) if *pct == 0.0 => length(*px),
        Track::Fixed(Length::Calc { pct, .. }) => percent(*pct / 100.0),
        Track::Fr(f) => fr(*f),
        Track::MinContent => min_content(),
        Track::MaxContent => max_content(),
        _ => auto(),
    }
}

fn template(list: &TrackList) -> Vec<GridTemplateComponent<String>> {
    match list {
        TrackList::None => Vec::new(),
        TrackList::Tracks(ts) => ts.iter().map(|t| GridTemplateComponent::Single(track_fn(t))).collect(),
        TrackList::AutoRepeat { fit, track } => vec![repeat(if *fit { RepetitionCount::AutoFit } else { RepetitionCount::AutoFill }, vec![track_fn(track)])],
    }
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

pub fn map(s: &ComputedStyle, outer: Outer, parent_is_flex_or_grid: bool) -> Mapped {
    let mut calcs = Vec::new();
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
        size: Size { width: dim(s.width, CalcField::Width, &mut calcs), height: dim(s.height, CalcField::Height, &mut calcs) },
        min_size: Size { width: lpa_min(s.min_width, CalcField::MinWidth, &mut calcs), height: lpa_min(s.min_height, CalcField::MinHeight, &mut calcs) },
        max_size: Size { width: lpa(s.max_width, Some(CalcField::MaxWidth), &mut calcs), height: lpa(s.max_height, Some(CalcField::MaxHeight), &mut calcs) },
        aspect_ratio: s.aspect_ratio,
        margin: Rect {
            left: lpa(s.margin.left, None, &mut calcs),
            right: lpa(s.margin.right, None, &mut calcs),
            top: lpa(s.margin.top, None, &mut calcs),
            bottom: lpa(s.margin.bottom, None, &mut calcs),
        },
        padding: Rect { left: lp(s.padding.left), right: lp(s.padding.right), top: lp(s.padding.top), bottom: lp(s.padding.bottom) },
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
        gap: Size { width: lp(s.column_gap), height: lp(s.row_gap) },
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
        flex_basis: dim(s.flex_basis, CalcField::Width, &mut Vec::new()),
        flex_grow: s.flex_grow,
        flex_shrink: s.flex_shrink,
        grid_template_columns: s.grid.as_deref().map_or_else(Vec::new, |g| template(&g.columns)),
        grid_template_rows: s.grid.as_deref().map_or_else(Vec::new, |g| template(&g.rows)),
        grid_auto_rows: s.grid.as_deref().map_or_else(Vec::new, |g| g.auto_rows.iter().map(track_fn).collect()),
        grid_auto_flow: if s.grid.as_deref().is_some_and(|g| g.auto_flow_column) { GridAutoFlow::Column } else { GridAutoFlow::Row },
        grid_column: s.grid.as_deref().map_or(Line { start: GridPlacement::Auto, end: GridPlacement::Auto }, |g| Line { start: placement(g.column.0), end: placement(g.column.1) }),
        grid_row: s.grid.as_deref().map_or(Line { start: GridPlacement::Auto, end: GridPlacement::Auto }, |g| Line { start: placement(g.row.0), end: placement(g.row.1) }),
        inset: Rect {
            left: lpa(s.inset.left, Some(CalcField::Left), &mut calcs),
            right: lpa(s.inset.right, Some(CalcField::Right), &mut calcs),
            top: lpa(s.inset.top, Some(CalcField::Top), &mut calcs),
            bottom: lpa(s.inset.bottom, Some(CalcField::Bottom), &mut calcs),
        },
        ..Style::default()
    };
    // Relative offsets are applied at paint time; Taffy only shifts absolute boxes.
    if s.position == css::Position::Relative || s.position == css::Position::Sticky || s.position == css::Position::Static {
        style.inset = Rect { left: LengthPercentageAuto::auto(), right: LengthPercentageAuto::auto(), top: LengthPercentageAuto::auto(), bottom: LengthPercentageAuto::auto() };
        calcs.retain(|(f, _, _)| !matches!(f, CalcField::Left | CalcField::Right | CalcField::Top | CalcField::Bottom));
    }
    // An atomic inline in block flow shrinks to fit, as inline-block does.
    if outer == Outer::InlineAtomic && !parent_is_flex_or_grid && s.width.is_auto() {
        style.size.width = Dimension::fit_content();
    }
    Mapped { style, calcs }
}

fn lpa_min(l: Length, field: CalcField, calcs: &mut Vec<(CalcField, f32, f32)>) -> LengthPercentageAuto {
    lpa(l, Some(field), calcs)
}

/// Applies a pass-two resolution: `px + pct% × reference`.
pub fn fix_calc(style: &mut Style, field: CalcField, value: f32) {
    let l = LengthPercentageAuto::length(value);
    match field {
        CalcField::Width => style.size.width = Dimension::length(value),
        CalcField::Height => style.size.height = Dimension::length(value),
        CalcField::MinWidth => style.min_size.width = l,
        CalcField::MaxWidth => style.max_size.width = l,
        CalcField::MinHeight => style.min_size.height = l,
        CalcField::MaxHeight => style.max_size.height = l,
        CalcField::Left => style.inset.left = l,
        CalcField::Right => style.inset.right = l,
        CalcField::Top => style.inset.top = l,
        CalcField::Bottom => style.inset.bottom = l,
    }
}

pub fn is_vertical(field: CalcField) -> bool {
    matches!(field, CalcField::Height | CalcField::MinHeight | CalcField::MaxHeight | CalcField::Top | CalcField::Bottom)
}
