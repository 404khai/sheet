use super::{App, Editor, Item, Menu, Prefix, Theme, add_remove, ghost, glyph, icon, inspect_button, label, quick, section, source_line, styles, ty};
use crate::spacing::distributed;
use rune::{El, Key, KeyEvent, Tx, col, el, row};
use sheet_css::style::{Align, FlexDirection, Position, Wrap};
use sheet_css::{ComputedStyle, Length};

pub(super) fn placement(t: &Theme, ed: &Editor, target: &str) -> Option<El> {
    let s = ed.target_style()?;
    let b = &ed.layout.boxes[*ed.layout.by_node.get(target)?];
    let parent = ed.doc.element(target)?.parent_id.as_ref().and_then(|p| ed.styled.by_id.get(p)).map(|&i| &ed.styled.nodes[i].style);
    let mode = match s.position {
        Position::Absolute | Position::Fixed => tr!("Free"),
        _ if parent.is_some_and(|p| p.display.is_grid()) => tr!("X/Y in grid flow"),
        _ if parent.is_some_and(|p| p.display.is_flex()) => tr!("X/Y in flex flow"),
        _ => tr!("X/Y in normal flow"),
    };
    let fit = |v: &Length| matches!(v, Length::FitContent | Length::MaxContent);
    let axes = match (fit(&s.width), fit(&s.height)) {
        (true, true) => tr!(" · Fit width and height"),
        (true, false) => tr!(" · Fit width"),
        (false, true) => tr!(" · Fit height"),
        _ if matches!(s.position, Position::Absolute | Position::Fixed) => return None,
        _ => "",
    };
    let caption = format!("{mode}{axes} · {} × {}", b.rect[2], b.rect[3]);
    Some(label(caption.clone(), ty::XS, t.muted_fg).key("layout/placement").help(caption).truncate())
}

pub(super) fn section_view(t: &Theme, ed: &Editor, keys: &crate::shortcuts::Bindings) -> El {
    let Some(style) = ed.target_style().filter(|s| s.display.is_flex() || s.display.is_grid()) else {
        let mut add = styles(&[("display", "flex")]);
        if !ed.inspection.declared.contains_key("flex-direction") { add.extend(styles(&[("flex-direction", "column")])); }
        if !["row-gap", "column-gap"].iter().any(|key| ed.inspection.declared.contains_key(*key)) {
            add.extend(styles(&[("gap", "8px")]));
        }
        let toggle = add_remove(t, "flex", false, add, &[], "Auto layout").label(tr!("Apply auto layout to contents")).help(tr!("Lay out children in this layer"));
        let wrap = ed.selected.as_ref().filter(|id| ed.can_move(id) && !ed.in_instance.contains(*id))
            .map(|_| crate::editor::wrap_button(t, keys).w_full());
        return section(t, tr!("Auto layout"), false, Some(toggle), wrap);
    };
    let grid = style.display.is_grid();
    let title = if grid { tr!("Grid layout") } else { tr!("Auto layout") };
    let toggle = inspect_button(t, "flex/toggle", "display", &tr!("Inspect {{0}}", title.to_lowercase()));
    let mut body = col().w_full().gap(6.0);
    if grid {
        let flow = if style.grid.as_ref().is_some_and(|g| g.auto_flow_column) { tr!("Grid · column flow") } else { tr!("Grid · row flow") };
        body = body.child(source_line(t, ed, "layout/source", "display", flow));
    } else {
        body = body.child(flex_controls(t, ed, style).key("layout/flex-controls"));
    }
    let main = distributed(style.justify_content);
    let cross = (grid || style.flex_wrap != Wrap::NoWrap) && distributed(style.align_content);
    let (min_row, min_col) = if !grid && ed.main_gap() == "row-gap" { (main, cross) } else { (cross, main) };
    let field = |name, title, key| {
        let mut cell = col().grow(1.0).min_w(0.0).gap(2.0)
            .child(row().w_full().child(quick(t, ed, name, Prefix::Letter(title), "0")));
        if ed.inspection.sources.get(name).is_some_and(|s| !s.variables.is_empty()) {
            cell = cell.child(source_line(t, ed, key, name, ""));
        }
        cell
    };
    let pair = |a: El, b: El, key: &'static str| row().key(key).w_full().gap(6.0).child(a).child(b);
    body = body
        .child(label(if min_row || min_col { tr!("Gaps · distributed space adds to the minimum") } else { tr!("Gaps") }, ty::XS, t.muted_fg).key("layout/gaps-label").w_full().wrap())
        .child(pair(
            field("row-gap", if min_row { tr!("Min row") } else { tr!("Row") }, "spacing/row"),
            field("column-gap", if min_col { tr!("Min col") } else { tr!("Column") }, "spacing/column"),
            "layout/gaps-row",
        ));
    if !grid && main {
        body = body.child(ghost(t, "flex/fixed", tr!("Preview fixed spacing…")).w_full()
            .on_press(|s: &mut App| s.with_editor(|e, db| e.align_layout(db, "flex-start", None))));
    }
    body = body
        .child(label(tr!("Padding"), ty::XS, t.muted_fg).key("layout/padding-label"))
        .child(pair(field("padding-top", tr!("Top"), "spacing/top"), field("padding-bottom", tr!("Bottom"), "spacing/bottom"), "layout/padding/top-bottom"))
        .child(pair(field("padding-left", tr!("Left"), "spacing/left"), field("padding-right", tr!("Right"), "spacing/right"), "layout/padding/left-right"));
    section(t, title, true, Some(toggle), Some(body.key("layout/body")))
}

fn flex_controls(t: &Theme, ed: &Editor, s: &ComputedStyle) -> El {
    let column = matches!(s.flex_direction, FlexDirection::Column | FlexDirection::ColumnReverse);
    let wrap = s.flex_wrap != Wrap::NoWrap;
    let dir = |d: &'static str| move |app: &mut App| app.with_editor(|e, db| e.set_style(db, "flex-direction", Some(d.to_owned())));
    let direction = row().gap(2.0).padding(2.0).radius(8.0).fill(t.well)
        .child(glyph(t, "flex/col".into(), "arrow-down", column, tr!("Vertical")).a11y_selected(column).on_press(dir("column")))
        .child(glyph(t, "flex/row".into(), "arrow-right", !column, tr!("Horizontal")).a11y_selected(!column).on_press(dir("row")))
        .child(glyph(t, "flex/wrap".into(), "corner-down-left", wrap, tr!("Wrap lines")).role("switch").checked(wrap).on_press(move |s: &mut App| {
            s.with_editor(|e, db| e.set_style(db, "flex-wrap", Some(if wrap { "nowrap" } else { "wrap" }.into())));
        }));
    let flow = match s.flex_direction {
        FlexDirection::Row => tr!("Row"),
        FlexDirection::RowReverse => tr!("Row reverse"),
        FlexDirection::Column => tr!("Column"),
        FlexDirection::ColumnReverse => tr!("Column reverse"),
    };
    let gap = ed.main_gap();
    let property = if ed.inspection.sources.contains_key(gap) { gap } else { "display" };
    let right = col().grow(1.0).min_w(0.0).gap(6.0)
        .child(direction)
        .child(spacing_mode(t, s.justify_content))
        .child(source_line(t, ed, "layout/source", property, flow));
    row().w_full().gap(8.0).child(alignment_grid(t, s, column)).child(right)
}

fn spacing_mode(t: &Theme, justify: Option<Align>) -> El {
    const MODES: [(&str, &str); 4] = [
        ("flex-start", "Fixed gap"), ("space-between", "Space between"),
        ("space-around", "Space around"), ("space-evenly", "Space evenly"),
    ];
    let selected = match justify {
        Some(Align::SpaceBetween) => 1,
        Some(Align::SpaceAround) => 2,
        Some(Align::SpaceEvenly) => 3,
        _ => 0,
    };
    let name = crate::i18n::text(MODES[selected].1);
    row().key("flex/spacing-mode").w_full().h(28.0).px(8.0).gap(6.0).radius(7.0)
        .items_center().fill(t.field).border(1.0, t.field_edge).hover(t.hover).focusable(true)
        .label(tr!("Spacing: {{0}}", name)).help(tr!("Choose fixed or distributed spacing"))
        .child(label(name, ty::SM, t.ink).grow(1.0).min_w(0.0).truncate())
        .child(icon("chevron-down", 10.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let mut menu = Menu::new("flex/spacing-mode", move |app, picked, _| {
                if picked != MODES[selected].0 { app.with_editor(|e, db| e.align_layout(db, picked, None)); }
            });
            for (i, (id, name)) in MODES.into_iter().enumerate() {
                let title = if i == 0 && selected != 0 { tr!("Preview fixed gap…") } else { crate::i18n::text(name) };
                menu = menu.item(Item::new(id, title).checked(i == selected));
            }
            s.open_menu(menu);
        })
}

const SPOTS: [[&str; 3]; 3] = [
    ["Align top left", "Align top centre", "Align top right"],
    ["Align middle left", "Align middle centre", "Align middle right"],
    ["Align bottom left", "Align bottom centre", "Align bottom right"],
];

fn alignment_grid(t: &Theme, s: &ComputedStyle, column: bool) -> El {
    let reverse = matches!(s.flex_direction, FlexDirection::RowReverse | FlexDirection::ColumnReverse);
    let cross_reverse = s.flex_wrap == Wrap::WrapReverse;
    let mut grid = col().size(89.0, 89.0).padding(4.0).radius(8.0).fill(t.field).border(1.0, t.field_edge)
        .role("radiogroup").label(tr!("Auto layout alignment"));
    let values = [(Align::Start, "flex-start"), (Align::Center, "center"), (Align::End, "flex-end")];
    for (y, names) in SPOTS.into_iter().enumerate() {
        let mut line = row().w_full().grow(1.0);
        for (x, name) in names.map(crate::i18n::text).into_iter().enumerate() {
            let (main, cross) = if column { (y, x) } else { (x, y) };
            let (main, main_css) = values[if reverse { 2 - main } else { main }];
            let (cross, cross_css) = values[if cross_reverse { 2 - cross } else { cross }];
            let on = s.justify_content.unwrap_or(Align::Start) == main && s.align_items == Some(cross);
            let help = if distributed(s.justify_content) { tr!("{{0}} · preview fixed spacing", name) } else { name.to_owned() };
            line = line.child(el().key(format!("flex/spot/{x}{y}")).grow(1.0).h_full().radius(5.0).center().hover(t.hover)
                .role("radio").label(name).help(help).checked(on).focusable(true)
                .child(if on { el().size(12.0, 3.0).radius(2.0).fill(t.selection) } else { el().size(4.0, 4.0).radius(2.0).fill(t.muted_fg.alpha(0.7)) })
                .on_key(move |_: &mut App, ev: &KeyEvent, tx: &mut Tx| {
                    let (x, y) = match ev.key {
                        Key::Left => ((x + 2) % 3, y),
                        Key::Right => ((x + 1) % 3, y),
                        Key::Up => (x, (y + 2) % 3),
                        Key::Down => (x, (y + 1) % 3),
                        _ => return false,
                    };
                    tx.focus(format!("flex/spot/{x}{y}"), true);
                    true
                })
                .on_press(move |app: &mut App| app.with_editor(|e, db| e.align_layout(db, main_css, Some(cross_css)))));
        }
        grid = grid.child(line);
    }
    grid
}
