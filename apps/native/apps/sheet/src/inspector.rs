//! The Design tab of the right panel: what the selected layer is and how it looks, in
//! sections (Layout, Auto layout, Radius, Blending, Fill, Border, Shadow, Text), each a title
//! with its control at the right and its fields under it. Everything here writes styles
//! through the editor as one undo step per change; sliders preview live and save on release.

use std::collections::BTreeMap;

use rune::{Align, Color, Cursor, El, Side, TextStyle, Tx, col, el, row, text_input};
use rune_kit_core::syntax::{Syntax, SyntaxTheme};
use rune_kit_core::{CodeEditor, ColorPicker, Hsv, Kit};
use sheet_model::Node;
use sheet_model::frames::status;
use sheet_model::material::{self, Kind as MaterialKind, Material};
use sheet_render::SvgPaintKind;

use crate::widgets::Felt;
use crate::App;
use crate::editor::{Editor, Gesture};
use crate::icons::{icon, solid};
use crate::menu::{Item, Menu};
use sheet_icons::{Library, Variant};
use crate::motion::Motion;
use crate::props::{Paint, ShadowLayer, dimension, replace_drop_shadow, shadow_parts};
use crate::theme::{Theme, mo, ty};
use crate::variables::Edit as VarEdit;
use crate::widgets::{Seg, Slide, field, field_input, ghost, icon_button, kbd, label, primary, segmented, slider, solid_sheet};

mod auto_layout;
pub(crate) mod effects;
mod motion_rows;
mod responsive;
mod source;
mod selection_styles;
pub(crate) mod shader;
mod text_range;
pub(crate) use source::property_editor;
pub(crate) use text_range::{range_popup_open, text_range_bar};
use source::{inspect_button, source_line};

/// What sits before a field's value: a letter (X, W), an icon, or nothing.
#[derive(Clone, Copy)]
enum Prefix {
    Letter(&'static str),
    Icon(&'static str),
    None,
}

/// What a screen reader says for a quick field: the inspector's words, not the CSS property.
fn quick_label(name: &str) -> String {
    match name {
        status::TIME => tr!("Time"),
        status::BATTERY => tr!("Battery %"),
        status::SIGNAL => tr!("Signal (0–4)"),
        "left" => "X position",
        "top" => "Y position",
        "width" => tr!("Width"),
        "height" => tr!("Height"),
        "rotation" => tr!("Rotation"),
        "border-radius" => tr!("Corner radius"),
        "border-width" => tr!("Border width"),
        "border-color" => tr!("Border colour"),
        "fill" => tr!("Fill colour"),
        "fill-alpha" => tr!("Fill opacity"),
        "font-size" => tr!("Font size"),
        "line-height" => tr!("Line height"),
        "letter-spacing" => tr!("Letter spacing"),
        "gap" => tr!("Gap"),
        "padding" => tr!("Padding"),
        "row-gap" => tr!("Row gap"),
        "column-gap" => tr!("Column gap"),
        "padding-top" => tr!("Top padding"),
        "padding-right" => tr!("Right padding"),
        "padding-bottom" => tr!("Bottom padding"),
        "padding-left" => tr!("Left padding"),
        "box-shadow" | "text-shadow" | "filter" => tr!("Shadow"),
        other => return other.replace('-', " "),
    }
    .to_owned()
}

/// A structured field bound to the editor's `quick` row `name`: commits on Return and when it
/// loses focus. `hint` shows when it is empty (the computed value, Fit, Auto, …).
fn quick(t: &Theme, ed: &Editor, name: &'static str, prefix: Prefix, hint: &str) -> El {
    let Some(k) = ed.quick.iter().position(|f| f.name == name) else { return el() };
    let hint = ed.computed(name).unwrap_or_else(|| hint.to_owned());
    let input = text_input(&ed.quick[k].edit, ty::MONO_SM)
        .single_line()
        .key(format!("prop/q/{name}"))
        .label(quick_label(name))
        .w_full()
        .color(t.ink)
        .placeholder(hint, t.muted_fg.alpha(0.7))
        .on_edit(move |s: &mut App| s.editor_edit(|e| e.quick.get_mut(k).map(|f| &mut f.edit)))
        .on_submit(move |s: &mut App, _| s.with_editor(|e, db| e.commit_quick(db, name)))
        .on_focus_change(move |s: &mut App, focused, _| {
            if !focused {
                s.with_editor(|e, db| e.commit_quick(db, name));
            }
        });
    let mut well = row().key(format!("prop/q/{name}/well")).grow(1.0).min_w(0.0).h(28.0).pr(6.0).gap(6.0).radius(7.0).items_center().fill(t.field).border(1.0, t.field_edge);
    let mark = match prefix {
        Prefix::Letter(l) => Some(label(l, ty::XS, t.muted_fg)),
        Prefix::Icon(i) => Some(icon(i, 13.0, t.muted_fg)),
        Prefix::None => None,
    };
    well = match mark {
        // The prefix is the scrub handle, as in Figma: drag it left or right to change the
        // number, 1 per point, 10 with Shift. It previews live and saves once on release.
        Some(m) if Editor::scrubs(name) => well.child(
            row().key(format!("prop/q/{name}/scrub")).h_full().pl(8.0).pr(2.0).items_center().cursor(Cursor::ResizeEw).label(tr!("Drag to change"))
                .child(m)
                .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
                    let step = if tx.mods().shift { 10.0 } else { 1.0 };
                    s.with_editor(|e, db| match d.phase {
                        rune::Phase::Down => e.begin_scrub(name),
                        rune::Phase::Move => e.scrub_to(d.dx.round() * step),
                        rune::Phase::Up => e.end_scrub(db, d.cancelled()),
                    });
                }),
        ),
        Some(m) => well.pl(8.0).child(m),
        None => well.pl(8.0),
    };
    if name == "border-radius" && let Some(value) = ed.style(name).filter(|value| value.contains("var(")) {
        well = well.help(value.to_owned());
    }
    well = well.child(el().grow(1.0).min_w(0.0).child(input));
    if name != "gap" && !status::attribute(name) && ed.bindable(name) {
        let anchor = format!("bind/{name}");
        let bound = ed.inspection.sources.get(name).is_some_and(|s| !s.variables.is_empty()) || ed.style(name).is_some_and(|s| s.contains("var("));
        let help = tr!("Bind {{0}} to a variable", quick_label(name));
        well = well.hover_group_pointer().child(el().key(anchor.clone()).size(15.0, 22.0).center().focusable(true)
            .label(help.clone()).help(help).group_opacity(if bound { 1.0 } else { 0.5 }, 1.0)
            .child(icon("link", 12.0, if bound { t.component } else { t.muted_fg })).on_press(move |s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    ed.inspect_property(name, &anchor);
                    if !bound { ed.show_bindings(); }
                }
            }));
    }
    well
}

/// A section: a title (muted when the section is empty, as an add-row), a control at the
/// right, and its body.
pub(crate) fn section(t: &Theme, title: &str, active: bool, trailing: Option<El>, body: Option<El>) -> El {
    // Titles are small and firm; an empty section (an add-row) is muted and tight, so the
    // panel reads as a few strong groups rather than a stack of equal boxes. A hairline inset
    // from both edges separates groups.
    let style = rune::TextStyle { size: 12.0, weight: 600.0, ..ty::MEDIUM };
    let mut head = row().w_full().h(26.0).items_center().child(label(title, style, if active { t.ink } else { t.muted_fg }).grow(1.0));
    if let Some(tr) = trailing {
        head = head.child(tr);
    }
    let rule = el().h(1.0).pin(Some(12.0), None, Some(12.0), Some(0.0)).fill(t.line.alpha(0.7));
    let mut c = col().w_full().px(12.0).pt(8.0).pb(if body.is_some() { 14.0 } else { 6.0 }).gap(8.0).child(rule).child(head);
    if let Some(b) = body {
        c = c.child(b);
    }
    c
}

/// A small square icon button, lit when `on`.
fn glyph(t: &Theme, key: String, name: &'static str, on: bool, help: &str) -> El {
    el().key(key).size(26.0, 26.0).radius(6.0).center()
        .fill(if on { t.hover } else { Color::TRANSPARENT })
        .hover(t.hover).press(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .label(help.to_owned())
        .child(icon(name, 14.0, if on { t.ink } else { t.muted_fg }))
}

/// The `+` that adds a section's style, or the `−` that removes it.
fn add_remove(t: &Theme, key: &str, present: bool, add: BTreeMap<String, Option<String>>, remove: &'static [&'static str], label_: &'static str) -> El {
    let (name, help) = if present { ("minus", tr!("Remove")) } else { ("plus", tr!("Add")) };
    // Ink, not muted: the add-row's title is muted already, and its `+` is the action.
    let button = el().key(format!("{key}/toggle")).size(26.0, 26.0).radius(6.0).center()
        .hover(t.hover).press(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .label(help.to_owned())
        .child(icon(name, 14.0, t.ink.alpha(0.8)));
    button.on_press(move |s: &mut App| {
        let styles = if present { remove.iter().map(|k| ((*k).to_owned(), None)).collect() } else { add.clone() };
        s.with_editor(|e, db| e.set_styles(db, styles, label_));
    })
}

/// Export presets for the selected layer: each row is a scale and a format, and one press
/// writes every row's file into a folder.
fn export_section(t: &Theme, ed: &Editor, id: &str) -> El {
    use sheet_model::export_presets::{ExportPreset, Scale};
    if ed.doc.element(id).is_none() || ed.scene_selection() {
        return el();
    }
    let presets = match ed.export_presets() {
        Ok(p) => p,
        Err(e) => return section(t, tr!("Export"), true, None, Some(label(e, ty::XS, t.muted_fg).wrap().w_full())),
    };
    let last = presets.last().cloned();
    let add = icon_button(t, "export-layer/add", "plus", tr!("Add export preset")).on_press(move |s: &mut App| {
        let next = ExportPreset::after(last.as_ref());
        s.with_editor(|e, db| e.edit_export_preset(db, None, "Add export preset", |p, _| p.push(next)));
    });
    if presets.is_empty() {
        return section(t, tr!("Export"), false, Some(add), None);
    }
    let open = icon_button(t, "export-layer/open", "arrow-up-right", tr!("Show export options"))
        .label(tr!("Show export options")).on_press(|s: &mut App| {
            if let Some(ed) = s.editor_mut() { ed.export_selection = true; }
            crate::editor_view::open_right(s, crate::editor::RightTab::Export);
        });
    let actions = row().items_center().gap(2.).child(open).child(add);
    // A suffix still at its default follows the scale; one typed by hand would be kept.
    let default_suffix = |s: Scale| if s.get() == 1 { String::new() } else { format!("@{}x", s.get()) };
    let chip = |key: String, text: String, help: &str| row().key(key).h(26.).px(7.).gap(4.).radius(7.).items_center()
        .hover(t.hover).focusable(true).felt().press_scale(mo::PRESS)
        .help(help.to_owned()).label(help.to_owned())
        .child(label(text, ty::LABEL, t.ink))
        .child(icon("rotate", 10., t.muted_fg));
    let base = ed.layer_file_base(id);
    let mut body = col().w_full().gap(6.0);
    for (i, p) in presets.iter().enumerate() {
        let scale = chip(format!("export-layer/{i}/scale"), format!("{}×", p.scale.get()), tr!("Export scale"))
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.edit_export_preset(db, Some(i), "Change export scale", |p, i| {
                if let Some(p) = i.and_then(|i| p.get_mut(i)) {
                    let follows = p.suffix == default_suffix(p.scale);
                    p.scale = p.scale.next();
                    if follows { p.suffix = default_suffix(p.scale); }
                }
            })));
        let format = chip(format!("export-layer/{i}/format"), p.format.ext().to_uppercase(), tr!("Export format"))
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.edit_export_preset(db, Some(i), "Change export format", |p, i| {
                if let Some(p) = i.and_then(|i| p.get_mut(i)) { p.format = p.format.next(); }
            })));
        let remove = icon_button(t, &format!("export-layer/{i}/remove"), "minus", tr!("Remove export preset"))
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.edit_export_preset(db, Some(i), "Remove export preset", |p, i| {
                if let Some(i) = i.filter(|i| *i < p.len()) { p.remove(i); }
            })));
        let filename = p.file_name(&base);
        body = body.child(row().key(format!("export-layer/{i}/row")).w_full().gap(4.).items_center()
            .child(label(filename.clone(), ty::SM, t.ink).truncate().grow(1.).min_w(0.).help_when_truncated(&filename))
            .child(row().radius(8.).padding(2.).items_center().fill(t.field)
                .child(scale).child(el().w(1.).h(12.).fill(t.edge)).child(format))
            .child(remove));
    }
    let dupes = sheet_model::export_presets::duplicate_names(&presets, &base);
    if !dupes.is_empty() {
        body = body.child(label(tr!("Two presets write {{0}}; the second would overwrite the first.", dupes.join(", ")), ty::XS, t.destructive).wrap().w_full());
    }
    let n = presets.len();
    let export = crate::panels::save_button(t, "export-layer/save", if n == 1 { tr!("Export layer…").to_owned() } else { tr!("Export {{0}} files…", n) })
        .h(34.).on_press(App::save_presets);
    section(t, tr!("Export"), true, Some(actions), Some(body.children(crate::panels::export_check(t, ed, Some(id), false)).child(export)))
}

fn styles(pairs: &[(&str, &str)]) -> BTreeMap<String, Option<String>> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), Some((*v).to_owned()))).collect()
}

pub fn view(t: &Theme, ed: &Editor, keys: &crate::shortcuts::Bindings) -> El {
    if !ed.additional_selection.is_empty() {
        let title = tr!("{{0}} layers selected", ed.selection().count());
        let actions = col().w_full().gap(8.0)
            .child(label(tr!("Shift-click a sibling to add or remove it."), ty::SM, t.muted_fg).wrap().w_full())
            .child(row().items_center().gap(8.0)
                .child(primary(t, "selection/group", tr!("Group")).help(keys.hint(crate::Command::Group, tr!("Group"))).on_press(|s: &mut App| s.with_editor(|ed, db| ed.group(db))))
                .child(ghost(t, "selection/frame", tr!("Frame selection")).on_press(|s: &mut App| s.with_editor(|ed, db| ed.frame_selection(db)))))
            .child(crate::editor::wrap_button(t, keys));
        return col().w_full()
            .child(section(t, &title, true, None, Some(actions)).key("selection/multi"))
            .child(selection_styles::common(t, ed).key("selection/shared"))
            .child(selection_styles::colors(t, ed).key("selection/colors"));
    }
    match ed.selected.clone() {
        Some(id) => col().key("selection-settings").w_full().child(selection(t, ed, id, keys).key("selection/body"))
            .children((!ed.is_text() && !ed.is_svg()).then(|| selection_styles::colors(t, ed).key("selection/colors")))
            .child(variables(t, ed).key("selection/variables")),
        None => col().key("page-settings").w_full().child(page(t, ed).key("page/body")).child(variables(t, ed).key("selection/variables")),
    }
}

/// A one-line field for the panels' inline edits, focused when it appears.
fn inline_field(t: &Theme, key: &str, edit: &rune::TextEdit, mono: bool, placeholder: &str, access: fn(&mut Editor) -> Option<&mut rune::TextEdit>, submit: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    field_input(t, inline_input(t, edit, key, mono, placeholder, access).on_submit(submit), key)
}

/// One line that never wraps, so a long value scrolls inside the field instead of spilling
/// over the panel.
fn inline_input(t: &Theme, edit: &rune::TextEdit, key: &str, mono: bool, placeholder: &str, access: fn(&mut Editor) -> Option<&mut rune::TextEdit>) -> El {
    text_input(edit, if mono { ty::MONO_SM } else { ty::SM })
        .single_line()
        .key(key.to_owned())
        .label(if placeholder.is_empty() { if mono { tr!("Value") } else { tr!("Name") } } else { placeholder }.to_owned())
        .autofocus()
        .w_full()
        .color(t.ink)
        .placeholder(placeholder.to_owned(), t.muted_fg)
        .on_edit(move |s: &mut App| s.editor_edit(access))
}

/// An inline edit of an existing variable: Return saves, and so does clicking away, so a
/// field never stays open over the list.
fn variable_field(t: &Theme, key: &str, edit: &rune::TextEdit, mono: bool, access: fn(&mut Editor) -> Option<&mut rune::TextEdit>) -> El {
    let save = |s: &mut App, _tx: &mut Tx| s.with_editor(|e, db| e.commit_variable(db));
    field_input(t, inline_input(t, edit, key, mono, "", access).on_submit(save).on_focus_lost(save), key)
}

fn var_value(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    match e.var_edit.as_mut() {
        Some(VarEdit::Value { field, .. }) => Some(field),
        _ => None,
    }
}
fn var_name(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    match e.var_edit.as_mut() {
        Some(VarEdit::Name { field, .. }) => Some(field),
        _ => None,
    }
}
fn var_new_name(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    match e.var_edit.as_mut() {
        Some(VarEdit::New { name, .. }) => Some(name),
        _ => None,
    }
}
fn var_new_value(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    match e.var_edit.as_mut() {
        Some(VarEdit::New { value, .. }) => Some(value),
        _ => None,
    }
}
fn var_search(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    e.var_search.as_mut()
}

/// The installed font families for a font variable. Picking one replaces the stack's first
/// family and keeps its fallbacks; every `var()` user restyles on the canvas at once.
fn font_variable_menu(name: &str, value: &str) -> Menu {
    let (name, value) = (name.to_owned(), value.to_owned());
    let current = value.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).to_owned();
    let m = Menu::new(format!("var/show/{name}").as_str(), move |s: &mut App, family: &str, _: &mut Tx| {
        let rest: Vec<&str> = value.split(',').skip(1).map(str::trim).filter(|f| !f.is_empty()).collect();
        let fallback = if rest.is_empty() {
            vec![family_fallback(family)]
        } else {
            rest
        };
        let css = std::iter::once(format!("\"{family}\"")).chain(fallback.into_iter().map(str::to_owned)).collect::<Vec<_>>().join(", ");
        let name = name.clone();
        s.with_editor(move |e, db| e.set_variable(db, &name, &css));
    });
    font_choices(m, &current)
}

/// The weight stops for a font-weight variable.
fn weight_variable_menu(name: &str, value: &str) -> Menu {
    let (name, current) = (name.to_owned(), value.trim().to_owned());
    let mut m = Menu::new(format!("var/show/{name}").as_str(), move |s: &mut App, picked: &str, _: &mut Tx| {
        let (name, picked) = (name.clone(), picked.to_owned());
        s.with_editor(move |e, db| e.set_variable(db, &name, &picked));
    });
    for (w, label) in WEIGHTS {
        m = m.item(Item::new(w, format!("{w}  {}", crate::i18n::text(label))).checked(current == w));
    }
    m
}

/// A variable's right-click menu: edit, rename, copy its `var()`, delete.
fn variable_menu(name: &str, value: &str, resettable: bool, at: rune::PointerPress) -> Menu {
    let (name, value) = (name.to_owned(), value.to_owned());
    let m = Menu::new(at, move |s: &mut App, picked, tx: &mut Tx| match picked {
        "reset" => s.with_editor(|e, db| e.reset_variable(db, &name)),
        "edit" => {
            if let Some(e) = s.editor_mut() {
                e.var_edit = Some(VarEdit::Value { name: name.clone(), field: rune::TextEdit::new(value.clone()) });
            }
            tx.focus(&format!("var/value/{name}"), false);
        }
        "rename" => {
            if let Some(e) = s.editor_mut() {
                e.var_edit = Some(VarEdit::Name { name: name.clone(), field: rune::TextEdit::new(name.clone()) });
            }
            tx.focus(&format!("var/name/{name}"), false);
        }
        "copy" => {
            s.cancel_pending_copy();
            tx.copy_rich(rune::ClipboardContent::new(format!("var(--{name})")));
        }
        "delete" => s.with_editor(|e, db| e.delete_variable(db, &name)),
        _ => {}
    });
    let m = if resettable { m.item(Item::new("reset", tr!("Reset to default")).icon(&solid::ROTATE_CCW)) } else { m };
    m.item(Item::new("edit", tr!("Edit value")).icon(&solid::PEN_LINE))
    .item(Item::new("rename", tr!("Rename")).icon(&solid::PENCIL))
    .item(Item::new("copy", tr!("Copy var()")).icon(&solid::COPY))
    .separator()
    .item(Item::new("delete", tr!("Delete variable")).icon(&solid::TRASH).destructive())
}

fn mode_name(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    e.mode_edit.as_mut()
}

/// The modes row of the Variables panel: Default and each mode as chips (the panel shows and
/// edits the lit one), + to name a new mode, and with a layer selected, a button that shows
/// it in the lit mode.
fn variable_modes(t: &Theme, ed: &Editor) -> El {
    let mut modes = ed.doc.modes();
    if let Some(m) = &ed.var_mode
        && !modes.contains(m)
    {
        modes.push(m.clone());
    }
    // Default and each mode on one segmented control: press one, or hold and drag across.
    // Default's id is empty, which no mode can be named.
    let mut segs = vec![Seg { id: String::new(), icon: None, label: tr!("Default").into(), help: None }];
    segs.extend(modes.iter().map(|m| Seg { id: m.clone(), icon: None, label: m.clone(), help: None }));
    let chosen = ed.var_mode.clone().unwrap_or_default();
    let picker = segmented(t, "var-modes", segs, &chosen, |s: &mut App, id, _| {
        if let Some(e) = s.editor_mut() {
            e.var_mode = (!id.is_empty()).then(|| id.to_owned());
            e.var_edit = None;
        }
    });
    let mut chips = row().w_full().gap(4.0).items_center().child(el().grow(1.0).min_w(0.0).child(picker));
    if ed.mode_edit.is_none() {
        chips = chips.child(icon_button(t, "var/mode/add", "plus", tr!("Add a mode, such as dark")).on_press(|s: &mut App, tx: &mut Tx| {
            if let Some(e) = s.editor_mut() {
                e.mode_edit = Some(rune::TextEdit::new(""));
            }
            tx.focus("var/mode/name", false);
        }));
    }
    let mut c = col().w_full().gap(4.0).pb(4.0).child(chips);
    if let Some(field) = &ed.mode_edit {
        c = c.child(inline_field(t, "var/mode/name", field, false, tr!("Mode name, e.g. dark"), mode_name, |s: &mut App, _tx: &mut Tx| {
            if let Some(e) = s.editor_mut() {
                e.commit_mode();
            }
        }));
    }
    let mut actions = row().w_full().gap(6.0).items_center();
    if let Some(m) = &ed.var_mode {
        let note = if ed.doc.mode_variables(m).is_empty() { tr!("Change a value to start {{0}}", m) } else { tr!("Editing {{0}}", m) };
        actions = actions.child(label(note, ty::XS, t.muted_fg).truncate().grow(1.0).min_w(0.0))
            .child(icon_button(t, "var/mode/delete", "trash", tr!("Delete this mode and its values")).on_press(|s: &mut App| s.with_editor(|e, db| e.delete_mode(db))));
    } else {
        actions = actions.child(el().grow(1.0));
    }
    if let Some(sel) = &ed.selected
        && ed.selection_mode() != ed.var_mode
    {
        let text = match &ed.var_mode {
            Some(m) => tr!("Show {{0}} in {{1}}", ed.doc.layer_name(sel), m),
            None => tr!("Show {{0}} in default", ed.doc.layer_name(sel)),
        };
        actions = actions.child(ghost(t, "var/mode/apply", &text).on_press(|s: &mut App| s.with_editor(|e, db| e.apply_mode_to_selection(db))));
    }
    c.child(actions)
}

/// The design's variables (CSS custom properties), grouped as Colors, Dimensions, Font family,
/// Font weight and Other. Click a value to edit it, double-click a name to rename it (every
/// `var()` follows), right-click for more; search filters, + adds one.
fn variables(t: &Theme, ed: &Editor) -> El {
    let open = ed.variables_open;
    let search = glyph(t, "var/search-toggle".into(), "search", ed.var_search.is_some(), tr!("Search variables")).on_press(|s: &mut App, tx: &mut Tx| {
        if let Some(e) = s.editor_mut() {
            e.variables_open = true;
            e.var_search = if e.var_search.is_some() { None } else { Some(rune::TextEdit::new("")) };
        }
        tx.focus("var/search", false);
    });
    let add = glyph(t, "var/add".into(), "plus", false, tr!("Add a variable")).on_press(|s: &mut App, tx: &mut Tx| {
        if let Some(e) = s.editor_mut() {
            e.variables_open = true;
            e.var_edit = Some(VarEdit::New { name: rune::TextEdit::new(""), value: rune::TextEdit::new("") });
        }
        tx.focus("var/new/name", false);
        tx.scroll_into_view_in("inspector", "var/new/form");
    });
    // With a layer selected, the panel lists what that layer (and what is inside it) uses.
    let scoped = ed.selection_vars.as_ref().filter(|_| !ed.vars_all);
    let pool: &[crate::variables::Variable] = scoped.map_or(ed.variables.as_slice(), |v| v.as_slice());
    // In a mode, rows show that mode's values; `overridden` marks the ones it changes.
    let mode = ed.var_mode.as_deref();
    let overridden = mode.map(|m| ed.doc.mode_variables(m)).unwrap_or_default();
    let in_mode: Vec<crate::variables::Variable> = match mode {
        Some(m) => {
            let names: std::collections::HashSet<&str> = pool.iter().map(|v| v.name.as_str()).collect();
            crate::variables::Variable::collect_in(&ed.doc, Some(m)).into_iter().filter(|v| names.contains(v.name.as_str())).collect()
        }
        None => Vec::new(),
    };
    let pool: &[crate::variables::Variable] = if mode.is_some() { &in_mode } else { pool };
    let title = if ed.selected.is_some() { tr!("Variables") } else { tr!("Theme variables") };
    let fold = row().key("variables/fold").h(28.).grow(1.).min_w(0.).gap(7.).items_center()
        .label(title).expanded(open).focusable(true).felt().hover_group_pointer()
        .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.muted_fg).group_color(t.ink))
        .child(label(title, TextStyle { weight: 500., ..ty::SM }, t.ink))
        .children((!pool.is_empty()).then(|| label(pool.len().to_string(), ty::XS, t.muted_fg)))
        .on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() { e.variables_open = !e.variables_open; }
        });
    let head = row().w_full().items_center().gap(3.).child(fold)
        .children((!ed.variables.is_empty() || ed.var_search.is_some()).then_some(search)).child(add);
    let mut c = col().w_full().px(14.).pt(6.).pb(if open { 14. } else { 7. }).gap(3.).child(head);
    if !open {
        return c;
    }
    if let (Some(sel), Some(used)) = (&ed.selected, &ed.selection_vars) {
        let (text, toggle) = if ed.vars_all {
            (tr!("All {{0}} in the design", ed.variables.len()), tr!("Selection"))
        } else {
            (tr!("Used by {{0}} · {{1}} of {{2}}", ed.doc.layer_name(sel), used.len(), ed.variables.len()), tr!("Show all"))
        };
        c = c.child(
            row().w_full().h(24.0).gap(6.0).items_center()
                .child(label(text, ty::XS, t.muted_fg).truncate().grow(1.0).min_w(0.0))
                .child(row().key("var/scope").h(22.0).px(6.0).radius(5.0).items_center().hover(t.hover).focusable(true)
                    .child(label(toggle, ty::XS, t.ink))
                    .on_press(|s: &mut App| {
                        if let Some(e) = s.editor_mut() {
                            e.vars_all = !e.vars_all;
                        }
                    })),
        );
    }
    if !ed.variables.is_empty() {
        c = c.child(variable_modes(t, ed));
    }
    if let Some(q) = &ed.var_search {
        c = c.child(el().w_full().pb(4.0).child(inline_field(t, "var/search", q, false, tr!("Search by name or value"), var_search, |_s: &mut App, _tx: &mut Tx| {})));
    }
    if let Some(VarEdit::New { name, value }) = &ed.var_edit {
        c = c.child(
            col().key("var/new/form").w_full().gap(6.0).py(4.0)
                .child(inline_field(t, "var/new/name", name, false, tr!("Name, e.g. brand"), var_new_name, |_s: &mut App, tx: &mut Tx| tx.focus("var/new/value", false)))
                .child(inline_field(t, "var/new/value", value, true, tr!("Value, e.g. #2563eb or 16px"), var_new_value, |s: &mut App, _tx: &mut Tx| s.with_editor(|e, db| e.commit_variable(db))))
                .child(row().gap(6.0)
                    .child(ghost(t, "var/new/save", tr!("Add")).on_press(|s: &mut App| s.with_editor(|e, db| e.commit_variable(db))))
                    .child(ghost(t, "var/new/cancel", tr!("Cancel")).on_press(|s: &mut App| {
                        if let Some(e) = s.editor_mut() {
                            e.var_edit = None;
                        }
                    }))),
        );
    }
    let query = ed.var_search.as_ref().map(|q| q.text.clone()).unwrap_or_default();
    let shown: Vec<&crate::variables::Variable> = pool.iter().filter(|v| v.matches(&query)).collect();
    if shown.is_empty() && ed.var_edit.is_none() {
        let note = if ed.variables.is_empty() {
            tr!("Add a colour, size or font to reuse across this design.")
        } else if !query.trim().is_empty() {
            tr!("No variable matches the search.")
        } else {
            tr!("This layer uses no variables. Its values are written in directly.")
        };
        c = c.child(label(note, ty::XS, t.muted_fg).wrap().w_full().py(4.0));
    }
    let mut group = None;
    for v in shown {
        if group != Some(v.kind) {
            group = Some(v.kind);
            c = c.child(row().w_full().h(24.0).pt(6.0).items_center().child(label(v.kind.title(), ty::LABEL, t.muted_fg)));
        }
        let mark = match (v.kind, v.color) {
            (crate::variables::Kind::Color, Some(rgba)) => swatch(t, format!("var/swatch/{}", v.name), Paint::from_rgba(rgba), tr!("Pick variable colour"), PaintTarget::Variable(v.name.clone()))
                .size(14.0, 14.0).radius(7.0).clip_rounded(7.0),
            (crate::variables::Kind::Dimension, _) => icon("corners", 14.0, t.muted_fg),
            (crate::variables::Kind::FontFamily, _) => icon("type", 14.0, t.muted_fg),
            (crate::variables::Kind::FontWeight, _) => label("AG", ty::MONO_XS, t.muted_fg),
            _ => icon("sliders", 14.0, t.muted_fg),
        };
        let mark = if let Some((start, unit)) = dimension(&v.value) {
            let (name, unit) = (v.name.clone(), unit.to_owned());
            el().key(format!("var/scrub/{name}")).size(20.0, 24.0).center()
                .cursor(Cursor::ResizeEw).label(tr!("Drag to change {{0}}", v.name)).child(mark)
                .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
                    let step = if tx.mods().shift { 10.0 } else { 1.0 };
                    s.with_editor(|e, db| match d.phase {
                        rune::Phase::Down => {}
                        rune::Phase::Move => {
                            let value = start + d.dx.round() * step;
                            if value != start || matches!(e.gesture, Gesture::Variable { .. }) {
                                e.preview_variable(&name, format!("{value}{unit}"));
                            }
                        }
                        rune::Phase::Up => e.finish_variable_preview(db, d.cancelled()),
                    });
                })
        } else {
            el().size(20.0, 24.0).center().child(mark)
        };
        let display = match &ed.gesture {
            Gesture::Variable { name, value, .. } if *name == v.name => value.clone(),
            _ => v.display(),
        };
        let name_cell = match &ed.var_edit {
            Some(VarEdit::Name { name, field }) if *name == v.name => {
                el().grow(1.0).min_w(0.0).child(variable_field(t, &format!("var/name/{}", v.name), field, false, var_name))
            }
            _ => {
                let (n, n2) = (v.name.clone(), v.name.clone());
                label(v.name.clone(), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0).on_double_press(move |s: &mut App, tx: &mut Tx| {
                    if let Some(e) = s.editor_mut() {
                        e.var_edit = Some(VarEdit::Name { name: n.clone(), field: rune::TextEdit::new(n.clone()) });
                    }
                    tx.focus(&format!("var/name/{n2}"), false);
                })
            }
        };
        let value_cell = match &ed.var_edit {
            Some(VarEdit::Value { name, field }) if *name == v.name => el().w(150.0).child(variable_field(t, &format!("var/value/{}", v.name), field, true, var_value)),
            _ => {
                let (n, raw, kind) = (v.name.clone(), v.value.clone(), v.kind);
                let ink = if overridden.contains_key(&v.name) { t.ink } else { t.muted_fg };
                let cell = row().key(format!("var/show/{}", v.name)).h(24.0).px(4.0).gap(4.0).radius(4.0).items_center().hover(t.hover).focusable(true)
                    .child(label(display, ty::MONO_XS, ink).truncate().max_w(140.0));
                match kind {
                    // Fonts pick from the installed families; weights from the named stops.
                    crate::variables::Kind::FontFamily => cell.child(icon("chevron-down", 10.0, t.muted_fg)).on_press(move |s: &mut App| s.open_menu(font_variable_menu(&n, &raw))),
                    crate::variables::Kind::FontWeight => cell.child(icon("chevron-down", 10.0, t.muted_fg)).on_press(move |s: &mut App| s.open_menu(weight_variable_menu(&n, &raw))),
                    _ => cell.cursor(Cursor::Text).on_press(move |s: &mut App, tx: &mut Tx| {
                        if let Some(e) = s.editor_mut() {
                            e.var_edit = Some(VarEdit::Value { name: n.clone(), field: rune::TextEdit::new(raw.clone()) });
                        }
                        tx.focus(&format!("var/value/{n}"), false);
                    }),
                }
            }
        };
        let (menu_name, menu_value) = (v.name.clone(), v.value.clone());
        let resettable = overridden.contains_key(&v.name);
        let help = match mode {
            Some(m) if resettable => tr!("var(--{{0}}): {{1}} in {{2}}", v.name, v.value, m),
            Some(m) => tr!("var(--{{0}}): {{1}} (default; {{2}} does not change it)", v.name, v.value, m),
            None => tr!("var(--{{0}}): {{1}}", v.name, v.value),
        };
        c = c.child(
            row().key(format!("variables/{}", v.name)).w_full().h(26.0).gap(6.0).items_center()
                .help(help)
                .child(mark)
                .child(name_cell)
                .child(value_cell)
                .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut Tx| s.open_menu(variable_menu(&menu_name, &menu_value, resettable, p))),
        );
    }
    c
}

fn svg_code(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    e.svg_draft.as_mut().map(|d| &mut d.code)
}
fn svg_icon_name(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    e.svg_draft.as_mut().map(|d| &mut d.name)
}

/// The "New icon from SVG" dialog: the markup in a code editor (line numbers, highlighting,
/// indenting) beside a live preview, and the icon's name in the editor's tab. Create parses
/// the markup and places the icon, or says what in it was refused.
pub(crate) fn svg_dialog(t: &Theme, d: &crate::editor::SvgDraft) -> El {
    let text = d.code.text.trim();
    let parsed = (!text.is_empty()).then(|| sheet_icons::svg::parse(text).map(|root| sheet_icons::svg::markup_preview(&root)));
    let ok = matches!(parsed, Some(Ok(_)));

    let head = row().w_full().pl(20.0).pr(14.0).pt(18.0).pb(16.0).gap(12.0).items_center()
        .child(crate::widgets::accent_shell(t, el().size(36.0, 36.0).radius(10.0).continuous_corners().center()).child(icon("pen-tool", 18.0, t.accent_fg)))
        .child(col().grow(1.0).min_w(0.0).gap(2.0)
            .child(label(tr!("New icon from SVG"), ty::TITLE, t.ink))
            .child(label(tr!("Paste or write markup. Shapes, groups and gradients become an editable icon."), ty::SM, t.muted_fg).truncate()))
        .child(icon_button(t, "svg/close", "close", tr!("Close")).on_press(close_svg_dialog));

    // The editor's tab: the icon's name as a file name, and what the markup reads as.
    let name = text_input(&d.name, ty::MONO_SM)
        .single_line()
        .key("svg/name")
        .label(tr!("Icon name"))
        .color(t.ink)
        .placeholder("untitled", t.muted_fg)
        .on_edit(|s: &mut App| s.editor_edit(svg_icon_name))
        .on_submit(|_: &mut App, tx: &mut Tx| tx.focus("svg/code", false));
    let (dot, status) = match &parsed {
        None => (t.muted_fg.alpha(0.5), tr!("Empty").to_owned()),
        Some(Ok((shapes, _))) => (t.success, format!("{} shape{}", shapes.len(), if shapes.len() == 1 { "" } else { "s" })),
        Some(Err(e)) => (t.destructive, e.to_string().split(". ").next().unwrap_or(tr!("Not valid SVG")).to_owned()),
    };
    let lines = d.code.text.split('\n').count();
    // The name hugs its text (12pt mono is 7.2pt a glyph), so ".svg" reads as its extension.
    let name_w = (if d.name.text.is_empty() { 8 } else { d.name.text.chars().count() } as f32 * 7.2).min(180.0);
    let tab = row().w_full().h(36.0).px(12.0).gap(8.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(row().h(24.0).pl(8.0).pr(10.0).gap(6.0).radius(7.0).continuous_corners().items_center().fill(t.surface).border(1.0, t.line)
            .child(icon("file", 12.0, t.muted_fg))
            .child(row().items_center().child(el().w(name_w).cursor(Cursor::Text).child(name)).child(label(".svg", ty::MONO_SM, t.muted_fg))))
        .child(el().grow(1.0))
        .child(row().gap(6.0).items_center().min_w(0.0).shrink()
            .child(el().size(6.0, 6.0).radius(3.0).fill(dot))
            .child(label(status, ty::XS, if matches!(parsed, Some(Err(_))) { t.destructive } else { t.muted_fg }).truncate()))
        .child(el().w(1.0).h(14.0).fill(t.line))
        .child(label(tr!("{{0}} line{{1}}", lines, if lines == 1 { "" } else { "s" }), ty::XS, t.muted_fg));

    // The gutter wears the code area's own well, split from it by a hairline.
    let mut kit = Kit::neutral(t.dark);
    kit.c.layer_01 = t.field;
    kit.c.border_muted = t.line;
    let syntax = svg_syntax(t, &kit);
    let code = el().key("svg/code").w_full().child(
        CodeEditor::new(&d.code)
            .language("xml")
            .syntax_theme(syntax)
            .style(ty::MONO_SM)
            .plain()
            .wrap_anywhere(true)
            .tab_width(2)
            .auto_close_pairs(true)
            .height(318.0)
            .placeholder("<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\">\n  <path d=\"M4 12h16\" />\n</svg>")
            .on_edit(|s: &mut App| s.editor_edit(svg_code))
            .on_submit(|s: &mut App, tx: &mut Tx| create_svg(s, tx))
            .build(&kit),
    );
    let editor = col().key("svg/editor").grow(1.0).min_w(0.0).radius(12.0).continuous_corners().clip_rounded(12.0)
        .fill(t.field).border(1.0, t.line)
        .child(tab)
        .child(code);

    // The preview: the icon on a dot grid, large and at the size it lands at.
    let (big, small, size) = match &parsed {
        Some(Ok((shapes, vb))) => (
            sheet_render::icon_el_in(shapes, *vb, 88.0, 1.5, t.ink),
            sheet_render::icon_el_in(shapes, *vb, 24.0, 1.5, t.ink),
            format!("{} × {}", fmt_dim(vb.0), fmt_dim(vb.1)),
        ),
        _ => (icon("image", 28.0, t.muted_fg.alpha(0.5)), el().size(24.0, 24.0), "—".to_owned()),
    };
    let stage = el().w_full().grow(1.0).center().fill(t.canvas).border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(el().size(120.0, 120.0).radius(16.0).continuous_corners().center().fill(t.surface).border(1.0, t.line)
            .box_shadow(rune::Shadow { x: 0.0, y: 6.0, blur: 18.0, spread: -6.0, color: Color::BLACK.alpha(if t.dark { 0.5 } else { 0.12 }), inset: false })
            .child(big));
    let facts = col().w_full().px(14.0).py(12.0).gap(8.0)
        .child(row().w_full().items_center().child(label(tr!("Actual size"), ty::XS, t.muted_fg).grow(1.0)).child(small))
        .child(row().w_full().items_center().child(label(tr!("View box"), ty::XS, t.muted_fg).grow(1.0)).child(label(size, ty::MONO_XS, t.ink)));
    let preview = col().key("svg/preview").w(208.0).radius(12.0).continuous_corners().clip_rounded(12.0).fill(t.field).border(1.0, t.line)
        .child(row().w_full().h(36.0).px(14.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(label(tr!("Preview"), ty::LABEL, t.muted_fg)))
        .child(stage)
        .child(facts);

    let body = row().w_full().h(356.0).px(20.0).gap(12.0).child(editor).child(preview);

    let create = crate::widgets::primary_icon(t, "svg/create", "plus", tr!("Create icon")).on_press(create_svg);
    let foot = row().w_full().px(20.0).pt(16.0).pb(18.0).gap(8.0).items_center()
        .child(row().gap(6.0).items_center()
            .child(kbd(t, "⌘ Return"))
            .child(label("create", ty::XS, t.muted_fg))
            .child(el().w(6.0))
            .child(kbd(t, "Esc"))
            .child(label("close", ty::XS, t.muted_fg)))
        .child(el().grow(1.0))
        .child(ghost(t, "svg/cancel", tr!("Cancel")).on_press(close_svg_dialog))
        .child(if ok { create } else { create.opacity(0.5) });

    col().w(720.0).child(head).child(body).child(foot)
}

fn close_svg_dialog(s: &mut App) {
    if let Some(e) = s.editor_mut() {
        e.svg_draft = None;
    }
}

fn create_svg(s: &mut App, tx: &mut Tx) {
    crate::widgets::bump(tx);
    s.with_editor(|e, db| e.create_svg_icon(db));
}

/// A view box side without trailing zeros: `24`, `12.5`.
fn fmt_dim(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Markup colours in the spirit of Xcode's: tags, attributes and values kept apart, brackets
/// quiet.
fn svg_syntax(t: &Theme, kit: &Kit) -> SyntaxTheme {
    let c = |s: &str| rune::color::hex(s).unwrap_or(t.ink);
    let (tag, attr, string, number, comment) = if t.dark {
        (c("#FF7AB2"), c("#9EF1DD"), c("#FC6A5D"), c("#D0BF69"), c("#6C7986"))
    } else {
        (c("#AD3DA4"), c("#3E8087"), c("#C41A16"), c("#1C00CF"), c("#8A99A6"))
    };
    SyntaxTheme::from_kit(kit)
        .with(Syntax::Keyword, tag)
        .with(Syntax::Type, tag)
        .with(Syntax::Attribute, attr)
        .with(Syntax::Property, attr)
        .with(Syntax::String, string)
        .with(Syntax::Number, number)
        .with(Syntax::Comment, comment)
        .with(Syntax::Punctuation, t.muted_fg)
        .with(Syntax::Operator, t.muted_fg)
}

pub(crate) fn open_svg(s: &mut App, tx: &mut Tx) {
    if let Some(e) = s.editor_mut() {
        e.svg_draft = Some(crate::editor::SvgDraft { name: rune::TextEdit::new(""), code: rune::TextEdit::new("") });
    }
    tx.focus("svg/code", false);
}

/// The Icons tab's SVG filter: a button that opens the "New icon from SVG" dialog, then the
/// icons this design has made from SVG (filtered by the tab's search). Press one to place
/// another copy, as library icons place; right-click to find where it is used.
pub(crate) fn svg_icons(t: &Theme, ed: &Editor) -> El {
    let mut c = col().w_full().gap(8.0).px(12.0).pb(12.0);
    c = c.child(crate::widgets::secondary(t, "svg/new", tr!("Create from SVG code")).w_full().on_press(open_svg));
    let query = ed.icon_query.text.trim().to_ascii_lowercase();
    let icons_used = ed.icons_used();
    let mine: Vec<&crate::editor::UsedIcon> = icons_used.iter().filter(|u| u.source == crate::editor::IconSource::Custom).collect();
    let shown: Vec<&&crate::editor::UsedIcon> = mine.iter().filter(|u| query.is_empty() || u.name.to_ascii_lowercase().contains(&query)).collect();
    if shown.is_empty() {
        let note = if mine.is_empty() {
            tr!("No SVG icons in this design yet. Paste SVG code above, type it into a text box on the canvas and press Return, or ask an agent to insertSvg.")
        } else {
            tr!("No SVG icon matches the search.")
        };
        return c.child(label(note, ty::XS, t.muted_fg).wrap().w_full());
    }
    c = c.child(label(tr!("In this design"), ty::XS, t.muted_fg));
    let mut grid = row().w_full().flex_wrap().gap(2.0);
    for used in shown {
        let Some(first) = used.ids.first().cloned() else { continue };
        let (shapes, view_box) = sheet_icons::svg::preview(&ed.doc, &first);
        let (place, ids) = (first.clone(), used.ids.clone());
        grid = grid.child(
            el().key(format!("icon/svg/{}", used.name)).size(36.0, 36.0).radius(8.0).center().hover(t.hover).press(t.hover).focusable(true)
                .help(tr!("{{0}} · SVG · used {{1}}× · click to place a copy, right-click to find it", used.name, used.ids.len()))
                .child(sheet_render::icon_el_in(&shapes, view_box, 20.0, 1.5, t.ink))
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_icon_copy(db, &place)))
                .on_secondary_press(move |s: &mut App, _p: rune::PointerPress, _tx: &mut Tx| {
                    if let Some(e) = s.editor_mut() {
                        // Step through the uses: the one after the selected one, else the first.
                        let at = e.selected.as_ref().and_then(|cur| ids.iter().position(|i| i == cur)).map_or(0, |i| (i + 1) % ids.len());
                        if let Some(id) = ids.get(at).cloned() {
                            e.reveal(&id);
                        }
                    }
                }),
        );
    }
    c.child(grid)
}

fn status_bar(t: &Theme, ed: &Editor, bar: status::Bar<'_>, safe_area: String) -> El {
    let wifi = bar.wifi;
    let wifi_label = if wifi { tr!("Wi-Fi on") } else { tr!("Wi-Fi off") };
    let toggle = row().key("status/wifi").h(24.).px(8.).radius(6.).items_center()
        .fill(t.field).hover(t.hover).felt().focusable(true).label(wifi_label)
        .child(label(wifi_label, ty::SM, if wifi { t.ink } else { t.muted_fg }))
        .on_press(move |s: &mut App| s.with_editor(|e, db| e.edit_status_bar(db, status::WIFI, if wifi { "off" } else { "on" })));
    let fields = [status::TIME, status::BATTERY, status::SIGNAL].map(|key| {
        col().w(0.).grow(1.).min_w(0.).gap(4.)
            .child(label(quick_label(key), ty::XS, t.muted_fg).truncate())
            .child(quick(t, ed, key, Prefix::None, ""))
    });
    let options = [("auto", tr!("Auto")), ("light", tr!("Light")), ("dark", tr!("Dark"))]
        .into_iter().map(|(id, name)| Seg { id: id.into(), label: name.into(), icon: None, help: None }).collect();
    let tone = crate::widgets::segmented_commit(t, "status/tone", options, bar.tone,
        |s, tone, _| s.with_editor(|e, db| e.edit_status_bar(db, status::TONE, tone)));
    let body = col().w_full().gap(8.)
        .child(tone.label(tr!("Status bar icon colour")))
        .child(row().w_full().gap(6.).children(fields))
        .child(label(safe_area, ty::XS, t.muted_fg).key("device-safe-area-info"));
    section(t, tr!("Status bar"), true, Some(toggle), Some(body)).key("selection/status-bar")
}

fn selection(t: &Theme, ed: &Editor, id: String, keys: &crate::shortcuts::Bindings) -> El {
    let Some(target) = ed.style_target() else { return col().w_full() };
    let text = ed.is_text();
    let svg = ed.is_svg();
    let tag = match ed.doc.nodes.get(&id) {
        Some(Node::Element(e)) => e.tag.clone(),
        Some(Node::Text(_)) => "text".into(),
        None => String::new(),
    };
    let name = ed.doc.layer_name(&id);
    let name = if svg && name == tag {
        ed.doc.element(&id).and_then(|el| el.attributes.get("data-icon-name")).cloned().unwrap_or(name)
    } else {
        name
    };
    let glyph_name = if text { "type" } else { ed.doc.nodes.get(&id).map(|n| crate::editor_view::layer_glyph(n, 1)).unwrap_or("app-window") };
    let mut body = col().w_full().children(crate::editor_view::navigation::trail(t, ed, &id)).children((!ed.instance_roots.contains(&id)).then(||
        row().key("selection/name").w_full().px(12.0).py(10.0).gap(8.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(icon(glyph_name, 16.0, t.ink))
            .child(label(name.replace(['\r', '\n'], " "), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0).help(name))
        .child(row().h(20.0).px(6.0).radius(6.0).items_center().fill(t.well).child(label(if text { tr!("Text").into() } else { tag }, ty::MONO_XS, t.muted_fg)))
    ));
    if let Some(actions) = crate::editor_view::navigation::restricted(t, ed, &id) { return body.child(actions.key("selection/restricted")); }
    if let Some(device) = ed.doc.nodes.get(&id).and_then(sheet_model::frames::DeviceFrame::of)
        && let Some(frame) = ed.doc.element(&id)
        && (device.safe_top > 0. || device.safe_bottom > 0.)
        && let Some(i) = ed.layout.by_node.get(&id)
    {
        let [_, _, w, h] = ed.layout.boxes[*i].rect;
        let scale = device.scale(w.into(), h.into());
        let safe_area = tr!("Safe area · {{0}}px top, {{1}}px bottom", format_args!("{:.0}", f64::from(device.safe_top) * scale), format_args!("{:.0}", f64::from(device.safe_bottom) * scale));
        body = body.child(if device.is_phone() {
            status_bar(t, ed, device.status_bar(&frame.attributes), safe_area)
        } else {
            label(safe_area, ty::XS, t.muted_fg).key("device-safe-area-info").px(12.0).pt(8.0)
        });
    }
    if let Some(c) = component(t, ed, &id) {
        body = body.child(c.key("selection/component"));
    }
    if let Some(selection) = text_range::selection(t, ed, &id) {
        return body.child(selection.key("selection/text-range"));
    }
    if let Some(style) = icon_style(t, ed, &id) {
        body = body.child(style.key("selection/icon-style"));
    }
    let shader = !text && !svg && sheet_shaders::is_shader(ed.doc.nodes.get(&id));
    if shader { body = body.child(fill(t, ed, false).key("selection/fill")); }
    body = body.child(layout(t, ed, &target, text, svg).key("selection/layout"));
    if !svg && (!text || ed.target_style().is_some_and(|s| s.display.is_flex() || s.display.is_grid())) {
        body = body.child(auto_layout::section_view(t, ed, keys).key("selection/auto-layout"));
    }
    if let Some(grids) = crate::frame_grids::controls(t, ed, &id) {
        body = body.child(grids.key("selection/design-grids"));
    }
    if !text && !svg { body = body.child(radius(t, ed).key("selection/radius")); }
    body = body.child(blending(t, ed).key("selection/opacity"));
    if svg {
        let (fill, colors) = svg_fill(t, ed);
        body = body.child(fill.key("selection/fill"));
        if let Some(colors) = colors { body = body.child(colors.key("selection/svg-colours")); }
    } else if !shader {
        body = body.child(fill(t, ed, text).key("selection/fill"));
    }
    if text {
        body = body.child(type_section(t, ed).key("selection/text"));
    }
    if !text && !svg {
        body = body.child(border(t, ed).key("selection/border"));
    }
    body = body.child(shadow(t, ed, text, svg).key("selection/shadow")).child(effects(t, ed).key("selection/effects"));
    body = body.child(motion(t, ed).key("selection/motion")).child(export_section(t, ed, &id).key("selection/export")).child(css(t, ed).key("selection/css"));
    body
}

/// With nothing selected: the page and its stage colour.
fn page(t: &Theme, ed: &Editor) -> El {
    let page_name = ed.lists().pages.iter().find(|p| p.id == ed.page).map(|p| p.name.clone()).unwrap_or_default();
    // A page with no authored colour starts from the current canvas tint.
    let [r, g, b] = Hsv::from_color(t.canvas).to_srgb8();
    let fallback = sheet_css::Rgba::rgb8(r, g, b);
    let stage = ed.stage_rgba();
    let color = stage.unwrap_or(fallback);
    let visible = color.is_visible();
    let picker = swatch(t, "page/stage-swatch".into(), Paint::from_rgba(color), tr!("Pick page colour"), PaintTarget::Stage(ed.page.clone()))
        .size(20., 20.).radius(6.).clip_rounded(6.);
    let hex = text_input(&ed.stage_edit, ty::MONO_SM)
        .single_line()
        .key("page/stage")
        .label(tr!("Page background color"))
        .w_full()
        .color(t.ink)
        .placeholder(tr!("Default"), t.muted_fg)
        .help(tr!("Enter a CSS colour or clear to use the default canvas"))
        .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.stage_edit)))
        .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_stage(db)));
    let alpha = text_input(&ed.stage_alpha_edit, ty::MONO_SM)
        .single_line()
        .key("page/stage-alpha")
        .label(tr!("Page background opacity"))
        .w(26.0).align(Align::End)
        .color(t.ink)
        .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.stage_alpha_edit)))
        .on_submit(move |s: &mut App, _| s.with_editor(|e, db| e.commit_stage_alpha(db, fallback)));
    let scrub = row().key("page/stage-alpha/scrub").w_full().h(18.).items_center().cursor(Cursor::ResizeEw)
        .label(tr!("Drag to change page opacity")).help(tr!("Drag left or right to change opacity. Hold Shift for 10% steps."))
        .child(label(tr!("Opacity"), ty::LABEL, t.muted_fg))
        .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            let step = if tx.mods().shift { 10.0 } else { 1.0 };
            s.with_editor(|e, db| match d.phase {
                rune::Phase::Down => d.data = (color.a * 100.0).round(),
                rune::Phase::Move => {
                    let pct = (d.data + d.dx.round() * step).clamp(0.0, 100.0);
                    if pct == d.data {
                        e.finish_stage_preview(db, true, "Page colour opacity");
                    } else {
                        e.preview_stage(color.with_alpha(pct / 100.0));
                    }
                }
                rune::Phase::Up => e.finish_stage_preview(db, d.cancelled(), "Page colour opacity"),
            });
        });
    let well = || row().w_full().h(32.).radius(9.).continuous_corners().items_center().fill(t.field);
    let background = well().key("page/stage/well").pl(6.).pr(8.).gap(8.)
        .child(picker).child(el().min_w(0.).grow(1.).child(hex));
    let opacity = well().justify_center().gap(3.).child(alpha).child(label("%", ty::SM, t.muted_fg));
    let visibility = stage.map(|_| {
        let (icon, help) = if visible { ("eye", tr!("Hide page colour")) } else { ("eye-off", tr!("Show page colour")) };
        glyph(t, "page/stage-eye".into(), icon, false, help).help(help)
            .on_press(|s: &mut App| s.with_editor(|e, db| e.toggle_stage_visible(db)))
    });
    col().w_full().px(14.).pt(12.).gap(10.)
        .child(row().w_full().h(26.).items_center().gap(7.)
            .child(icon("file", 14., t.muted_fg))
            .child(label(page_name, ty::MEDIUM, t.ink).truncate().grow(1.).min_w(0.))
            .children(visibility))
        .child(row().w_full().gap(8.)
            .child(col().grow(1.).min_w(0.).gap(5.)
                .child(row().h(18.).items_center().child(label(tr!("Background"), ty::LABEL, t.muted_fg))).child(background))
            .child(col().w(68.).gap(5.).child(scrub).child(opacity)))
        .child(el().w_full().mt(5.).h(1.).fill(t.edge))
}

/// A small "+ name" chip that adds a component property.
fn add_chip(t: &Theme, key: &str, text: &str) -> El {
    crate::widgets::chip_shell(t, row().key(key.to_owned()).h(24.0).pl(6.0).pr(9.0).gap(4.0).radius(7.0).continuous_corners().items_center(), 7.0)
        .child(icon("plus", 11.0, t.muted_fg))
        .child(label(text.to_owned(), ty::XS, t.ink))
}

fn component_request_menu(instance: String, linked: bool, usage: bool, nested: bool) -> Menu {
    let mut menu = Menu::new("instance/sync", move |s, action, tx| {
        let Some(ed) = s.editor_mut() else { return };
        match ed.component_request(&instance, action) {
            Ok(request) => {
                ed.copy_now(tx, rune::ClipboardContent::new(request));
                ed.status = Some("Request copied. Paste it into your coding agent to review the changes.".into());
            }
            Err(reason) => ed.status = Some(reason),
        }
    }).heading(tr!("Copy agent request"));
    if !linked {
        return menu.item(Item::new("connect", tr!("Link source file")).icon(&solid::LINK));
    }
    menu = if usage {
        menu.item(Item::new("instance", tr!("This usage only")).icon(&solid::CODE_XML))
    } else if !nested {
        menu.item(Item::new("link", tr!("Link this usage")).icon(&solid::LINK))
    } else {
        menu
    };
    menu.item(Item::new("component", tr!("Shared component")).icon(&solid::COMPONENT))
        .item(Item::new("variant", tr!("New variant")).icon(&solid::COPY_PLUS).enabled(usage))
}

fn component(t: &Theme, ed: &Editor, id: &str) -> Option<El> {
    let (inst, name) = ed.selected_instance()?;
    let reset = ed.override_reset();
    let is_root = inst.root_id == id;
    let mut actions = row().gap(0.0).items_center();
    if let Some((label, _)) = &reset {
        actions = actions.child(icon_button(t, "instance/clear", "undo", label).on_press(|s: &mut App| s.with_editor(|e, db| e.clear_override(db))));
    }
    if is_root && ed.can_move(id) {
        actions = actions.child(icon_button(t, "instance/delete", "trash", tr!("Delete instance")).on_press(|s: &mut App| s.with_editor(|e, db| e.delete_selected(db))));
    }
    if ed.can_move(&inst.root_id) {
        actions = actions.child(icon_button(t, "instance/detach", "instance-detach", tr!("Detach this instance, keeping nested instances linked")).on_press(|s: &mut App| s.with_editor(|e, db| e.detach_instance(db))));
    }
    let shared = ed.shared_style_instance.as_deref() == Some(&inst.id);
    let note = if shared {
        tr!("Styles update every instance. Each keeps its size and position.")
    } else if ed.editing_shared_props {
        tr!("Adding or removing props changes every instance.")
    } else if ed.slots.contains(id) {
        tr!("Paste or drop layers here. This slot belongs to this instance.")
    } else if is_root {
        tr!("Edits apply to this instance only.")
    } else {
        tr!("Linked layer. Edit its text or style here without changing other instances.")
    };
    let mut body = col().w_full().gap(6.0)
        .child(row().w_full().h(28.0).gap(8.0).items_center()
            .child(el().size(22.0, 22.0).radius(6.0).continuous_corners().center().fill(t.component.alpha(0.12)).child(icon("component", 12.0, t.component)))
            .child(label(name.to_string(), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0))
            .child(actions))
        .child(label(note, ty::XS, t.muted_fg).wrap().w_full());
    if !ed.is_svg() {
        let choices = [("local", tr!("This instance")), ("shared", tr!("All instances"))].map(|(key, name)| {
            Seg { id: key.into(), icon: None, label: name.into(), help: None }
        });
        let scope = segmented(t, "instance/style-scope", choices.into(), if shared { "shared" } else { "local" }, |app, choice, _| {
            if let Some(ed) = app.editor_mut() {
                ed.shared_style_instance = ed.selected_instance().filter(|_| choice == "shared").map(|(i, _)| i.id.clone());
                ed.selection_colors = None;
                ed.property_editor = None;
            }
        }).w_full().label(tr!("Where to apply style edits"));
        body = body.child(scope);
    }
    let source = ed.doc.components.get(&inst.component_id).and_then(|c| c.source());
    let linked = source.is_some();
    let has_usage = inst.source.is_some();
    let nested = ed.doc.parent_instance(inst).is_some();
    let instance = inst.id.clone();
    let mut reference = col().gap(2.0).grow(1.0).min_w(0.0);
    if let Some(source) = source {
        let file = source.path.rsplit('/').next().unwrap_or(&source.path);
        reference = reference.child(label(file.to_owned(), ty::MONO_XS, t.component).truncate().help(format!("{} · {}", source.symbol, source.path)));
        if let Some(usage) = &inst.source {
            reference = reference.child(label(tr!("In {{0}}", usage.owner), ty::XS, t.muted_fg).truncate().help(tr!("Used by {{0}} in {{1}}", usage.owner, usage.path)));
        } else {
            reference = reference.child(label(if nested { tr!("Nested part") } else { tr!("No linked usage") }, ty::XS, t.muted_fg));
        }
    } else {
        reference = reference.child(label(tr!("Canvas only"), ty::XS, t.muted_fg));
    }
    body = body.child(row().key("instance/source").py(3.0).w_full().gap(6.0).items_center()
        .child(icon("code-xml", 14.0, if linked { t.component } else { t.muted_fg }))
        .child(reference)
        .child(ghost(t, "instance/sync", if linked { tr!("Copy sync request") } else { tr!("Connect to code") })
            .help(tr!("Choose a request to copy to your coding agent. Sheet won't write any files."))
            .on_press(move |s: &mut App| s.open_menu(component_request_menu(instance.clone(), linked, has_usage, nested)))));
    if let Some(props) = instance_props(t, ed) {
        body = body.child(props);
    }
    Some(section(t, tr!("Component"), true, None, Some(body)))
}

fn prop_field(e: &mut Editor) -> Option<&mut rune::TextEdit> {
    e.prop_edit.as_mut().map(crate::component_props::PropEdit::field_mut)
}

fn prop_options(t: &Theme, id: &str, name: &str, chosen: &str, options: Vec<sheet_model::PropValue>) -> El {
    let key = format!("prop/{name}/options");
    let (id, name) = (id.to_owned(), name.to_owned());
    let values: Vec<_> = options.iter().map(sheet_model::PropValue::display).collect();
    let pick = move |s: &mut App, choice: &str, _tx: &mut Tx| {
        if let Some(value) = options.iter().find(|v| v.display() == choice) {
            s.with_editor(|e, db| e.set_prop(db, &id, &name, Some(value.clone())));
        }
    };
    let longest = values.iter().map(|v| rune::text::measure(v, &[], ty::SM, None).0).fold(0.0, f32::max);
    if (longest + 18.0) * values.len() as f32 <= 250.0 {
        let segs = values.into_iter().map(|id| Seg { label: id.clone(), id, icon: None, help: None }).collect();
        return crate::widgets::segmented_commit(t, &key, segs, chosen, pick);
    }
    let chosen = chosen.to_owned();
    row().key(key.clone()).w_full().h(28.0).px(8.0).radius(8.0).items_center().fill(t.surface).border(1.0, t.line).hover(t.hover).focusable(true)
        .child(label(chosen.clone(), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
        .child(icon("chevron-down", 12.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let mut menu = Menu::new(key.as_str(), pick.clone());
            for value in &values {
                menu = menu.item(Item::new(value.clone(), value.clone()).checked(value == &chosen));
            }
            s.open_menu(menu);
        })
}

/// The selected instance's props, each with its control, and the ways to add props.
fn instance_props(t: &Theme, ed: &Editor) -> Option<El> {
    use crate::component_props::PropEdit;
    use sheet_model::{PropKind, PropValue};
    let b = ed.bound_selection()?;
    let (inst, c) = (&b.instance, &b.component);
    let at_root = ed.selected.as_deref() == Some(inst.root_id.as_str());
    let overrides: Vec<_> = ed.doc.text_bindings(inst).filter(|b| b.overridden).collect();
    let mut list = col().w_full().gap(8.0).pt(4.0).children(responsive::controls(t, ed, &b));
    for p in &c.props {
        let (iid, name) = (inst.id.clone(), p.name.clone());
        let title = row().w_full().h(20.0).items_center().gap(6.0)
            .child(label(p.name.clone(), ty::MONO_XS, t.muted_fg).truncate().min_w(0.0).grow(1.0))
            .children((inst.props.contains_key(&p.name) && (matches!(&p.kind, PropKind::Boolean { .. } | PropKind::Variant { .. })
                || matches!(&p.kind, PropKind::Number { options, .. } if !options.is_empty()))).then(|| {
                let (iid, name) = (iid.clone(), name.clone());
                el().key(format!("prop/{name}/reset")).size(20.0, 20.0).center().radius(5.0).hover(t.hover).focusable(true)
                    .help(tr!("Reset this value")).child(icon("reset", 12.0, t.muted_fg))
                    .on_press(move |s: &mut App| s.with_editor(|e, db| e.set_prop(db, &iid, &name, None)))
            }))
            .children(ed.editing_shared_props.then(|| {
                let (cid, name) = (c.id.clone(), p.name.clone());
                el().key(format!("prop/{}/remove", p.name)).size(20.0, 20.0).radius(5.0).center().hover(t.hover).focusable(true)
                    .help(tr!("Remove this prop from every instance"))
                    .child(icon("close", 12.0, t.muted_fg))
                    .on_press(move |s: &mut App| s.with_editor(|e, db| e.remove_prop(db, &cid, &name)))
            }));
        let control = match &p.kind {
            PropKind::Variant { options, .. } => {
                let chosen = match ed.prop_value(inst, c, &p.name) {
                    PropValue::Text(v) => v,
                    _ => String::new(),
                };
                let options = prop_options(t, &iid, &name, &chosen, options.iter().cloned().map(PropValue::Text).collect());
                let mut r = col().w_full().gap(6.0).child(options);
                if at_root && ed.editing_shared_props {
                    let name = name.clone();
                    r = r.child(ghost(t, &format!("prop/{name}/save"), tr!("Save look")).help(tr!("Move this instance's style changes into the component, for the chosen option")).on_press(move |s: &mut App| {
                        s.with_editor(|e, db| e.save_variant_style(db, &name))
                    }));
                }
                r
            }
            PropKind::Boolean { .. } => {
                let on = ed.prop_value(inst, c, &p.name) == PropValue::Bool(true);
                checkbox(t, &format!("prop/{name}/toggle"), if on { tr!("On") } else { tr!("Off") }, on, move |s: &mut App, v: bool| {
                    s.with_editor(|e, db| e.set_prop(db, &iid, &name, Some(PropValue::Bool(v))))
                })
            }
            PropKind::Number { options, .. } if !options.is_empty() => {
                let chosen = ed.prop_value(inst, c, &p.name).display();
                prop_options(t, &iid, &name, &chosen, options.iter().cloned().map(PropValue::Number).collect())
            }
            PropKind::Text { .. } | PropKind::Attribute { .. } | PropKind::String { .. } | PropKind::Number { .. } => match &ed.prop_edit {
                Some(PropEdit::Value { instance, prop, field, .. }) if *instance == inst.id && *prop == p.name => {
                    let key = format!("prop/{name}/value");
                    let save = |s: &mut App, _tx: &mut Tx| s.with_editor(|e, db| e.commit_prop_edit(db));
                    row().w_full().h(28.0).child(field_input(t, inline_input(t, field, &key, false, "", prop_field).on_submit(save).on_focus_lost(save), &key))
                }
                _ => {
                    let shown = match ed.prop_value(inst, c, &p.name) {
                        PropValue::Text(s) if s.is_empty() => tr!("Empty").to_owned(),
                        value => value.display(),
                    };
                    let set = inst.props.contains_key(&p.name);
                    let reset = set.then(|| {
                        let (iid, name) = (iid.clone(), name.clone());
                        el().key(format!("prop/{name}/reset")).size(24.0, 24.0).radius(6.0).center().hover(t.hover).focusable(true)
                            .help(tr!("Back to the component's value"))
                            .child(icon("rotate", 12.0, t.muted_fg))
                            .on_press(move |s: &mut App| s.with_editor(|e, db| e.set_prop(db, &iid, &name, None)))
                    });
                    let mut r = row().w_full().gap(4.0).items_center().child(
                        row().key(format!("prop/{name}/show")).grow(1.0).min_w(0.0).h(28.0).px(8.0).radius(8.0).items_center().fill(t.surface).border(1.0, t.line).hover(t.hover).focusable(true)
                            .child(label(shown, ty::SM, if set { t.ink } else { t.muted_fg }).truncate())
                            .on_press(move |s: &mut App, tx: &mut Tx| {
                                if let Some(e) = s.editor_mut() {
                                    e.start_prop_value(&iid, &name);
                                    tx.focus(&format!("prop/{name}/value"), false);
                                }
                            }),
                    );
                    if let Some(reset) = reset {
                        r = r.child(reset);
                    }
                    r
                }
            },
            PropKind::Slot { target } => {
                let Some((slot, _)) = inst.bindings.iter().find(|(_, t)| *t == target) else { continue };
                let n = ed.index.children(slot).len();
                let shown = if n == 0 { tr!("Empty slot").to_owned() } else { tr!("Slot · {{0}} layer{{1}}", n, if n == 1 { "" } else { "s" }) };
                let (select, paste) = (slot.clone(), slot.clone());
                row().w_full().gap(4.0).items_center()
                    .child(row().key(format!("prop/{name}/slot")).h(28.0).px(8.0).gap(6.0).items_center().radius(7.0)
                        .grow(1.0).min_w(0.0).fill(t.component.alpha(0.08)).hover(t.component.alpha(0.14)).focusable(true)
                        .help(tr!("Select this slot to add, paste or drop layers"))
                        .child(icon("viewfinder", 13.0, t.component))
                        .child(label(shown, ty::SM, t.component).truncate())
                        .on_press(move |s: &mut App| {
                            if let Some(ed) = s.editor_mut() {
                                ed.select(Some(select.clone()));
                                ed.expand_to(&select);
                            }
                        }))
                    .child(icon_button(t, &format!("prop/{name}/paste"), "paste", tr!("Paste into this slot"))
                        .on_press(move |s: &mut App, tx: &mut Tx| {
                            if let Some(ed) = s.editor_mut() {
                                ed.select(Some(paste.clone()));
                                ed.expand_to(&paste);
                            }
                            s.paste_layers(tx);
                        }))
                    .child(icon_button(t, &format!("prop/{name}/reset"), "reset", tr!("Restore this slot’s default layers"))
                        .on_press(move |s: &mut App| s.with_editor(|e, _| e.preview_reset(&iid, Some(&name)))))
            }
        };
        let mut field = col().key(format!("prop/{}/row", p.name)).w_full().gap(4.0).child(title).child(control);
        let mut count = 0;
        for binding in overrides.iter().filter(|b| b.prop == p.name) {
            count += 1;
            let id = binding.node_id.to_owned();
            let (jump, instance) = (id.clone(), inst.id.clone());
            let visible = tr!("Showing “{{0}}”", binding.visible_text);
            let source = tr!("Overridden on {{0}}", binding.layer);
            field = field.child(row().w_full().items_center().gap(4.0)
                .child(col().key(format!("override/{id}/reveal")).grow(1.0).min_w(0.0).gap(3.0).padding(6.0)
                    .fill(t.component.alpha(0.06)).hover(t.component.alpha(0.12)).radius(7.0).focusable(true)
                    .label(format!("{source} · {visible}")).help(tr!("Select the text layer with this override"))
                    .child(label(visible.clone(), ty::SM, t.ink).w_full().truncate().help(visible))
                    .child(label(source, ty::XS, t.component).w_full().truncate())
                    .on_press(move |s: &mut App, tx: &mut Tx| {
                        if let Some(e) = s.editor_mut() { crate::editor_view::navigation::navigate(e, &jump, tx); }
                    }))
                .child(ghost(t, &format!("override/{id}/clear"), tr!("Clear"))
                    .help(tr!("Clear only this text override and show the prop value"))
                    .on_press(move |s: &mut App| s.with_editor(|e, db| e.clear_text_override(db, instance.clone(), id.clone())))));
        }
        if count > 0 {
            let message = if count == 1 { tr!("Changing {{0}} clears this override.", p.name) } else { tr!("Changing {{0}} clears these {{1}} overrides.", p.name, count) };
            field = field.child(label(message, ty::XS, t.muted_fg).w_full().wrap());
        }
        list = list.child(field);
    }
    let iid = inst.id.clone();
    let shared = ed.editing_shared_props;
    list = list.child(row().key("instance/actions").w_full().items_center().gap(8.0)
        .children(at_root.then(|| ghost(t, "instance/reset", tr!("Reset instance"))
            .help(tr!("Restore props, slots and overrides without moving this instance"))
            .on_press(move |s: &mut App| s.with_editor(|e, _| e.preview_reset(&iid, None)))))
        .child(row().key("instance/shared").h(26.0).px(6.0).radius(6.0).items_center().focusable(true).hover(t.hover)
            .child(label(if shared { tr!("Done") } else { tr!("Edit shared props") }, ty::XS, t.muted_fg))
            .on_press(move |s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    ed.editing_shared_props = !shared;
                    ed.prop_edit = None;
                }
            })));
    if !shared { return Some(list); }
    // New props from the selection.
    let mut add = row().key("instance/add-props").w_full().gap(4.0).flex_wrap();
    if ed.can_expose_text() {
        add = add.child(add_chip(t, "prop/add/text", tr!("Text")).help(tr!("Let each instance set this text")).on_press(|s: &mut App| s.with_editor(|e, db| e.expose_text(db))));
    }
    if matches!(ed.doc.nodes.get(&b.template), Some(Node::Element(_))) && !c.slot_targets().any(|s| s == b.template) {
        add = add.child(add_chip(t, "prop/add/slot", tr!("Slot")).help(tr!("Each instance puts its own layers in here")).on_press(|s: &mut App| s.with_editor(|e, db| e.make_slot(db))));
    }
    if !at_root && matches!(ed.doc.nodes.get(&b.template), Some(Node::Element(_))) {
        add = add.child(add_chip(t, "prop/add/visible", tr!("Show/hide")).help(tr!("A boolean prop that shows or hides this part")).on_press(|s: &mut App| s.with_editor(|e, db| e.add_visibility(db))));
    }
    match &ed.prop_edit {
        Some(PropEdit::NewVariant { component, field }) if *component == c.id => {
            let key = "prop/add/variant-field".to_owned();
            let save = |s: &mut App, _tx: &mut Tx| s.with_editor(|e, db| e.commit_prop_edit(db));
            list = list.child(field_input(t, inline_input(t, field, &key, true, "size: sm, md, lg", prop_field).on_submit(save), &key));
        }
        _ if at_root => {
            let cid = c.id.clone();
            add = add.child(add_chip(t, "prop/add/variant", tr!("Variant")).help(tr!("Options such as size: sm, md, lg; each can have its own look")).on_press(move |s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.start_new_variant(&cid);
                }
            }));
        }
        _ => {}
    }
    Some(list.child(add))
}

fn layout(t: &Theme, ed: &Editor, target: &str, text: bool, svg: bool) -> El {
    let free = ed.movable(target).is_some();
    // Align inside the parent: left, centre, right, then top, middle, bottom.
    let trailing = ed.align_boxes().map(|_| {
        let mut r = row().gap(0.0);
        for (k, (name, horizontal, at, help)) in [
            ("align-l", true, 0.0, tr!("Align left")),
            ("align-ch", true, 0.5, tr!("Align horizontal centres")),
            ("align-r", true, 1.0, tr!("Align right")),
            ("align-t", false, 0.0, tr!("Align top")),
            ("align-cv", false, 0.5, tr!("Align vertical centres")),
            ("align-b", false, 1.0, tr!("Align bottom")),
        ]
        .into_iter()
        .enumerate()
        {
            r = r.child(glyph(t, format!("align/{k}"), name, false, help).on_press(move |s: &mut App| s.with_editor(|e, db| e.align_in_parent(db, horizontal, at))));
        }
        r
    });
    let fit = if text { tr!("Fit") } else { tr!("Auto") };
    let mut fields = col().w_full().gap(6.0);
    if let Some(summary) = auto_layout::placement(t, ed, target) {
        fields = fields.child(summary);
    }
    if free {
        fields = fields.child(row().key("layout/position-row").w_full().gap(6.0)
            .child(quick(t, ed, "left", Prefix::Letter("X"), "0"))
            .child(quick(t, ed, "top", Prefix::Letter("Y"), "0"))
            .child(quick(t, ed, "rotation", Prefix::Icon("rotate"), "0°")));
    }
    fields = fields.child(row().key("layout/size-row").w_full().gap(6.0)
        .child(quick(t, ed, "width", Prefix::Letter("W"), fit))
        .child(quick(t, ed, "height", Prefix::Letter("H"), fit)));
    if let (Some(h), Some(v)) = (ed.constraint(crate::constraints::Axis::X), ed.constraint(crate::constraints::Axis::Y)) {
        fields = fields.child(row().key("layout/constraints-row").w_full().gap(6.0)
            .child(constraint_picker(t, crate::constraints::Axis::X, h))
            .child(constraint_picker(t, crate::constraints::Axis::Y, v)));
    }
    if !text && !svg {
        let clipped = ed.style("overflow") == Some("hidden");
        fields = fields.child(checkbox(t, "layout/clip", tr!("Clip content"), clipped, move |s: &mut App, v: bool| {
            s.with_editor(|e, db| e.set_style(db, "overflow", v.then(|| "hidden".into())));
        }).key("layout/clip-row"));
    }
    section(t, tr!("Layout"), true, trailing, Some(fields))
}

/// How a free layer keeps its place when its frame resizes, on one axis: a field that opens
/// the five pins.
fn constraint_picker(t: &Theme, axis: crate::constraints::Axis, pin: crate::constraints::Pin) -> El {
    use crate::constraints::{Axis, Pin};
    let (key, mark, help) = match axis {
        Axis::X => ("layout/constraint/x", "arrow-right", tr!("Horizontal constraint")),
        Axis::Y => ("layout/constraint/y", "arrow-down", tr!("Vertical constraint")),
    };
    row().key(key).grow(1.0).min_w(0.0).h(28.0).px(8.0).gap(6.0).radius(7.0).items_center().fill(t.field).border(1.0, t.field_edge)
        .hover(t.hover).focusable(true).label(help.to_owned()).help(help.to_owned())
        .child(icon(mark, 12.0, t.muted_fg))
        .child(label(pin.label(axis), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
        .child(icon("chevron-down", 10.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let mut m = Menu::new(key, move |s: &mut App, picked, _| {
                if let Some(p) = Pin::from_id(picked) {
                    s.with_editor(|e, db| e.set_constraint(db, axis, p));
                }
            });
            for p in Pin::ALL {
                m = m.item(Item::new(p.id(), p.label(axis)).checked(p == pin));
            }
            s.open_menu(m);
        })
}

/// An on/off setting: its name, then a switch you can tap or drag (`widgets::switch`).
pub(crate) fn checkbox(t: &Theme, key: &str, text: &str, on: bool, set: impl Fn(&mut App, bool) + 'static) -> El {
    row().w_full().h(26.0).gap(8.0).items_center()
        .child(label(text.to_owned(), ty::SM, t.ink).grow(1.0).min_w(0.0))
        .child(crate::widgets::switch(t, key, text, on, move |s, on, _| set(s, on)))
}

fn radius(t: &Theme, ed: &Editor) -> El {
    let current: f32 = ed.computed("border-radius").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let max = ed.style_target().and_then(|id| ed.layout.by_node.get(&id).map(|&i| ed.layout.boxes[i].rect)).map(|r| (r[2].min(r[3]) / 2.0).round()).unwrap_or(100.0).max(1.0);
    let s = crate::widgets::slider_track(t, "radius/slider", tr!("Radius"), current / max, 20, move |s: &mut App, v, phase, _| {
        let r = (v * max).round();
        s.with_editor(|e, db| match phase {
            Slide::Moving => e.preview_styles(BTreeMap::from([("border-radius".to_owned(), Some(format!("{r}px")))])),
            Slide::Done { cancelled } => e.end_style_preview(db, cancelled, "Radius"),
        });
    });
    section(t, tr!("Radius"), true, None, Some(row().w_full().gap(6.0).items_center()
        .child(el().grow(1.0).min_w(0.0).child(s))
        .child(el().w(96.0).child(quick(t, ed, "border-radius", Prefix::Icon("corners"), "0")))))
}

fn blending(t: &Theme, ed: &Editor) -> El {
    let opacity = ed.target_style().map_or(1.0, |s| s.opacity).clamp(0.0, 1.0);
    let readout = label(format!("{}%", (opacity * 100.0).round()), ty::MONO_SM, t.muted_fg);
    let s = crate::widgets::slider_track(t, "opacity/slider", tr!("Opacity"), opacity, 20, |s: &mut App, v, phase, _| {
        let pct = (v * 100.0).round();
        s.with_editor(|e, db| match phase {
            Slide::Moving => e.preview_styles(BTreeMap::from([("opacity".to_owned(), Some(format!("{}", pct / 100.0)))])),
            Slide::Done { cancelled } => e.end_style_preview(db, cancelled, "Opacity"),
        });
    });
    section(t, tr!("Opacity"), true, Some(readout), Some(s))
}

/// A field with a small caption above it.
fn captioned(t: &Theme, caption: &str, field: El) -> El {
    col().grow(1.0).min_w(0.0).gap(4.0).child(label(caption.to_owned(), ty::XS, t.muted_fg)).child(field)
}

/// A dropdown well: the current choice and a chevron; pressing it runs `open`, which opens a
/// menu anchored to `key`.
pub(crate) fn dropdown(t: &Theme, key: &str, text: String, help: &str, open: impl Fn(&mut App) + 'static) -> El {
    row().key(key.to_owned()).w_full().h(28.0).px(8.0).gap(6.0).items_center().radius(7.0).fill(t.field).border(1.0, t.field_edge)
        .focusable(true).label(help.to_owned()).cursor(Cursor::Pointer)
        .child(label(text, ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
        .child(icon("chevron-down", 10.0, t.muted_fg))
        .on_press(open)
}

fn icon_variant_name(variant: Variant) -> &'static str {
    match variant {
        Variant::Thin => tr!("Thin"),
        Variant::Light => tr!("Light weight"),
        Variant::Regular => tr!("Regular"),
        Variant::Bold => tr!("Bold"),
        Variant::Fill => tr!("Fill"),
        Variant::Duotone => tr!("Duotone"),
    }
}

/// The icon style control the Icons tab and a selected icon share.
pub(crate) fn icon_variant_menu(t: &Theme, key: &'static str, chosen: Variant, library: Option<Library>, name: String, pick: fn(&mut App, Variant)) -> El {
    dropdown(t, key, icon_variant_name(chosen).to_owned(), tr!("Icon style"), move |s: &mut App| {
        let mut menu = Menu::new(key, move |s, id, _| {
            if let Some(variant) = Variant::parse(id) {
                pick(s, variant);
            }
        });
        let sample = library.unwrap_or(Library::Phosphor);
        for &v in sample.variants() {
            let mut item = Item::new(v.id(), icon_variant_name(v)).checked(v == chosen).library_icon(sample, &name, v);
            if library.is_none() && Library::ALL.into_iter().filter(|l| l.has(v)).count() == 1 {
                item = item.detail(sample.label());
            }
            menu = menu.item(item);
        }
        s.open_menu(menu);
    }).has_popup(rune::HasPopup::Menu)
}

/// The style of a selected library icon, when its library draws more than one.
fn icon_style(t: &Theme, ed: &Editor, id: &str) -> Option<El> {
    let node = ed.doc.nodes.get(id);
    let (library, name) = sheet_icons::info(node)?;
    (library.variants().len() > 1).then(|| {
        row().w_full().px(12.0).py(10.0).gap(8.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(label(tr!("Icon style"), ty::SM, t.muted_fg).grow(1.0))
            .child(col().w(120.0).child(icon_variant_menu(t, "selection/icon-variant", sheet_icons::variant(node), Some(library), name, |s, v| {
                s.with_editor(|e, db| e.set_icon_variant(db, v));
            })))
    })
}

/// Sets part `index` of the selection's `transition` or `animation` as one undo step.
fn set_motion_part(s: &mut App, m: Motion, index: usize, value: &str) {
    s.with_editor(|e, db| e.set_motion(db, m, index, value));
}

/// A part of a motion shorthand picked from `options` (CSS value, title).
fn motion_choice(t: &Theme, ed: &Editor, key: &'static str, m: Motion, part: &str, options: &'static [(&'static str, &'static str)], empty: &'static str) -> El {
    let Some(index) = m.index(part) else { return el() };
    let current = ed.motion_layer(m).and_then(|l| l.parts.get(index).cloned()).unwrap_or_default();
    let text = crate::motion::title_of(options, &current, empty);
    dropdown(t, key, text.clone(), &text, move |s: &mut App| {
        let mut menu = Menu::new(key, move |s, id, _| set_motion_part(s, m, index, id));
        for (css, title) in options {
            menu = menu.item(Item::new(*css, crate::i18n::text(title)).checked(current.trim().eq_ignore_ascii_case(css)));
        }
        s.open_menu(menu);
    })
}

/// The Keyframes menu: Sheet's presets, then the design's own `@keyframes`. A preset writes
/// its keyframes into the design the first time it is used.
fn keyframes_menu(anchor: &'static str, current: &str, own: &[String]) -> Menu {
    let mut menu = Menu::new(anchor, |s, id, _| {
        match crate::motion::PRESETS.iter().find(|p| p.name == id) {
            Some(preset) => s.with_editor(|e, db| e.apply_animation_preset(db, preset)),
            None => set_motion_part(s, Motion::Animation, 0, id),
        }
    }).heading(tr!("Presets"));
    for p in &crate::motion::PRESETS {
        menu = menu.item(Item::new(p.name, crate::i18n::text(p.title)).checked(current == p.name));
    }
    if !own.is_empty() {
        menu = menu.separator().heading(tr!("In this design"));
        for name in own {
            menu = menu.item(Item::new(name.clone(), name.clone()).checked(current == name));
        }
    }
    menu
}

/// The design's own `@keyframes` names that aren't presets.
fn own_keyframes(ed: &Editor) -> Vec<String> {
    crate::playback::keyframe_names(&ed.doc).into_iter().filter(|n| !crate::motion::PRESETS.iter().any(|p| p.name == n)).collect()
}

/// The `+` that adds a transition (`all 200ms ease`), or the `−` that removes a motion,
/// whether inline or from a class.
fn motion_toggle(t: &Theme, key: &str, present: bool, m: Motion) -> El {
    let (name, help) = if present { ("minus", tr!("Remove")) } else { ("plus", tr!("Add")) };
    glyph(t, format!("{key}/toggle"), name, false, help).on_press(move |s: &mut App| {
        s.with_editor(|e, db| if present { e.clear_motion(db, m) } else { e.set_styles(db, styles(&[("transition", "all 200ms ease")]), "Add transition") });
    })
}

/// Transition and animation as pickers and scrub fields, with Play to watch them on the
/// canvas. Each edits its shorthand's first layer; other layers and keywords stay as they were.
fn motion(t: &Theme, ed: &Editor) -> El {
    let transition = ed.motion_layer(Motion::Transition).is_some();
    let animation = ed.motion_layer(Motion::Animation).is_some();
    let local = transition || animation;
    let present = local || !ed.related_motion.transitions.is_empty() || !ed.related_motion.animations.is_empty();
    let playing = ed.playing.is_some();
    let play = local.then(|| {
        glyph(t, "motion/play".into(), if playing { "stop" } else { "play" }, playing, if playing { tr!("Stop") } else { tr!("Play on canvas") })
            .on_press(|s: &mut App, tx: &mut Tx| {
                let clock = tx.clock();
                s.with_editor(|e, _| {
                    if e.playing.is_some() {
                        e.stop_motion();
                    } else {
                        e.play_motion(clock);
                        tx.wake_after(std::time::Duration::ZERO);
                    }
                });
            })
    });
    let pair = |a: El, b: El, key: &'static str| row().key(key).w_full().gap(6.0).child(a).child(b);
    let time = |name: &'static str| quick(t, ed, name, Prefix::Letter("ms"), "0");
    let sub = |title: &str, toggle: El, key: &'static str| row().key(key).w_full().h(24.0).items_center()
        .child(label(title.to_owned(), TextStyle { size: 11.0, weight: 600.0, ..ty::MEDIUM }, t.ink.alpha(0.8)).grow(1.0))
        .child(toggle);

    let mut body = col().w_full().gap(8.0)
        .child(sub(tr!("Transition"), motion_toggle(t, "motion/transition", transition, Motion::Transition), "motion/sub/transition"));
    if transition {
        body = body
            .child(pair(
                captioned(t, tr!("Property"), motion_choice(t, ed, "motion/transition/property", Motion::Transition, "property", &crate::motion::PROPERTIES, tr!("All"))),
                captioned(t, tr!("Easing"), motion_choice(t, ed, "motion/transition/easing", Motion::Transition, "easing", &crate::motion::EASINGS_MENU, tr!("Ease"))),
                "motion/transition/fields",
            ))
            .child(pair(captioned(t, tr!("Duration"), time("transition/duration")), captioned(t, tr!("Delay"), time("transition/delay")), "motion/transition/timing"));
    }
    body = body.children(motion_rows::view(t, ed, Motion::Transition));
    let name = ed.motion_layer(Motion::Animation).map(|l| l.parts[0].clone()).unwrap_or_default();
    let own = own_keyframes(ed);
    // Adding an animation starts from a preset, picked from the Keyframes menu.
    let animation_toggle = if animation {
        motion_toggle(t, "motion/animation", true, Motion::Animation)
    } else {
        let own = own.clone();
        glyph(t, "motion/animation/toggle".into(), "plus", false, tr!("Add animation"))
            .on_press(move |s: &mut App| s.open_menu(keyframes_menu("motion/animation/toggle", "", &own)))
    };
    body = body.child(sub(tr!("Animation"), animation_toggle, "motion/sub/animation").mt(2.0));
    if animation {
        let current = name.clone();
        let title = crate::motion::PRESETS.iter().find(|p| p.name == name).map_or_else(|| if name.is_empty() { tr!("None").to_owned() } else { name.clone() }, |p| crate::i18n::text(p.title).to_owned());
        body = body
            .child(pair(
                captioned(t, tr!("Keyframes"), dropdown(t, "motion/animation/name", title, tr!("Keyframes"), move |s: &mut App| {
                    s.open_menu(keyframes_menu("motion/animation/name", &current, &own));
                })),
                captioned(t, tr!("Repeat"), motion_choice(t, ed, "motion/animation/iterations", Motion::Animation, "iterations", &crate::motion::REPEATS, tr!("Once"))),
                "motion/animation/fields",
            ))
            .child(pair(captioned(t, tr!("Duration"), time("animation/duration")), captioned(t, tr!("Delay"), time("animation/delay")), "motion/animation/timing"))
            .child(pair(captioned(t, tr!("Easing"), motion_choice(t, ed, "motion/animation/easing", Motion::Animation, "easing", &crate::motion::EASINGS_MENU, tr!("Ease"))), el().grow(1.0), "motion/animation/easing-row"));
    }
    body = body.children(motion_rows::view(t, ed, Motion::Animation));
    section(t, tr!("Motion"), present, play, Some(body))
}

/// One effect: a function inside `filter` or `backdrop-filter`, driven by a slider.
struct Effect {
    key: &'static str,
    title: &'static str,
    property: &'static str,
    function: &'static str,
    /// The slider's full scale, in the effect's unit.
    max: f32,
    unit: &'static str,
    /// The value that means "no effect"; the slider there removes the function.
    neutral: f32,
}

const EFFECTS: [Effect; 3] = [
    Effect { key: "blur", title: "Layer blur", property: "filter", function: "blur", max: 40.0, unit: "px", neutral: 0.0 },
    Effect { key: "backdrop", title: "Background blur", property: "backdrop-filter", function: "blur", max: 40.0, unit: "px", neutral: 0.0 },
    Effect { key: "brightness", title: "Brightness", property: "filter", function: "brightness", max: 200.0, unit: "%", neutral: 100.0 },
];

/// The effect's current amount in its unit (`brightness(1.2)` reads as 120%).
fn effect_amount(value: &str, fx: &Effect) -> f32 {
    let Some(arg) = crate::props::filter_arg(value, fx.function) else { return fx.neutral };
    let arg = arg.trim();
    let n = arg.trim_end_matches(fx.unit).trim().parse::<f32>().ok();
    match n {
        Some(n) if fx.unit == "%" && !arg.ends_with('%') => n * 100.0,
        Some(n) => n,
        None => fx.neutral,
    }
}

fn material_name(kind: MaterialKind) -> &'static str {
    match kind {
        MaterialKind::LiquidGlass => tr!("Liquid Glass"),
        MaterialKind::ClearGlass => tr!("Liquid Glass · Clear"),
        MaterialKind::Window => tr!("Vibrancy · Window"),
        MaterialKind::Sidebar => tr!("Vibrancy · Sidebar"),
        MaterialKind::Popover => tr!("Vibrancy · Popover"),
    }
}

fn material_picker(t: &Theme, ed: &Editor, current: Option<Material>) -> El {
    const KEY: &str = "effects/material";
    let local = ed.has_local(material::PROPERTY);
    let selected = current.map(|m| m.kind);
    let dark = current.is_some_and(|m| m.dark);
    let name = selected.map_or(tr!("None"), material_name);
    let picker = dropdown(t, KEY, name.into(), tr!("Material"), move |s: &mut App| {
        let mut menu = Menu::new(KEY, move |s, id, _| s.with_editor(|e, db| {
            if id == "reset" {
                e.reset_local(db, material::PROPERTY);
            } else if id == "none" && selected.is_some() {
                // This also turns off a material supplied by a rule or template.
                e.set_style(db, material::PROPERTY, Some("none".into()));
            } else if let Some(kind) = MaterialKind::ALL.into_iter().find(|k| k.name() == id && Some(*k) != selected) {
                e.set_style(db, material::PROPERTY, Some(Material { kind, dark }.css()));
            }
        })).item(Item::new("none", tr!("None")).checked(selected.is_none()));
        for kind in MaterialKind::ALL {
            if matches!(kind, MaterialKind::LiquidGlass | MaterialKind::Window) { menu = menu.separator(); }
            menu = menu.item(Item::new(kind.name(), material_name(kind)).checked(Some(kind) == selected));
        }
        if local { menu = menu.separator().item(Item::new("reset", tr!("Clear override"))); }
        s.open_menu(menu);
    }).has_popup(rune::HasPopup::Menu);
    let mut group = col().w_full().gap(6.0).child(captioned(t, tr!("Material"), picker));
    if let Some(kind) = selected {
        let choices = [("light", tr!("Light")), ("dark", tr!("Dark"))].into_iter()
            .map(|(id, name)| Seg { id: id.into(), icon: None, label: name.into(), help: None }).collect();
        group = group.child(crate::widgets::segmented_commit(t, "effects/appearance", choices,
            if dark { "dark" } else { "light" }, move |s, id, _| {
                s.with_editor(|e, db| e.set_style(db, material::PROPERTY, Some(Material { kind, dark: id == "dark" }.css())));
            }));
    }
    group
}

/// Layer blur, background blur and brightness: each edits its own function in `filter` or
/// `backdrop-filter` and keeps the rest (a drop shadow stays). Sliders preview live.
fn effects(t: &Theme, ed: &Editor) -> El {
    let material = ed.target_style().and_then(|s| s.material());
    let add = icon_button(t, "effects/add", "plus", tr!("Add effect")).on_press(effects::menu).has_popup(rune::HasPopup::Menu);
    let list = effects::layers(ed);
    let mut rows = col().w_full().gap(12.0);
    if !list.is_empty() { rows = rows.child(effects::rows(t, ed).key("effects/list")); }
    rows = rows.child(material_picker(t, ed, material));
    let mut active = material.is_some() || !list.is_empty();
    for fx in &EFFECTS {
        let backdrop = fx.property == "backdrop-filter";
        let (value, amount) = if backdrop {
            ed.backdrop_input()
        } else {
            let value = ed.style(fx.property).unwrap_or("");
            (value.to_owned(), effect_amount(value, fx))
        };
        // Keep authored filters editable alongside the independent named layers.
        if fx.function == "blur" && material.is_none() && crate::props::filter_arg(&value, "blur").is_none() {
            continue;
        }
        active |= (amount - fx.neutral).abs() > 0.01;
        let (property, function, unit, max, neutral) = (fx.property, fx.function, fx.unit, fx.max, fx.neutral);
        let s = slider(t, &format!("effects/{}", fx.key), crate::i18n::text(fx.title), format!("{}{}", amount.round(), fx.unit), amount / max, move |s: &mut App, v, phase, _| {
            let n = (v * max).round();
            let arg = ((backdrop && material.is_some()) || (n - neutral).abs() > 0.01).then(|| format!("{n}{unit}"));
            let next = crate::props::with_filter(&value, function, arg.as_deref());
            s.with_editor(|e, db| match phase {
                Slide::Moving => e.preview_styles(BTreeMap::from([(property.to_owned(), next)])),
                Slide::Done { cancelled } => e.end_style_preview(db, cancelled, "Effect"),
            });
        });
        rows = rows.child(el().key(format!("effects/{}/row", fx.key)).w_full().child(s));
    }
    section(t, tr!("Effects"), active, Some(add), Some(rows))
}

#[derive(Clone)]
enum PaintTarget {
    Stage(sheet_model::PageId),
    Fill,
    TextRange,
    Border,
    Shadow(&'static str, ShadowLayer, String),
    Shader(String, Option<usize>, String),
    Effect(usize, bool),
    Svg(SvgPaintKind, Option<sheet_css::Rgba>),
    Variable(String),
}

pub struct PaintPicker {
    anchor: String,
    trigger: String,
    target: PaintTarget,
    design: String,
    selection: Option<String>,
    hsv: Hsv,
    alpha: u8,
    hex: rune::TextEdit,
}

impl PaintPicker {
    fn preview(&self, e: &mut Editor) {
        if e.design.id != self.design || e.selected != self.selection { return; }
        let paint = Paint { hex: self.hsv.hex(), alpha: self.alpha };
        let Some(css) = paint.css() else { return };
        let (property, value) = match &self.target {
            PaintTarget::Stage(page) => {
                if e.page == *page && let Some(color) = paint.rgba() { e.preview_stage(color); }
                return;
            }
            PaintTarget::Fill => (e.fill_property(), Some(css)),
            PaintTarget::TextRange => {
                if let Some(ct) = &mut e.canvas_text { ct.preview_color = paint.rgba(); }
                return;
            }
            PaintTarget::Effect(index, highlight) => {
                if let Some(c) = paint.rgba() {
                    effects::preview(e, *index, |layer| if *highlight { layer.highlight = c; } else { layer.color = c; });
                }
                return;
            }
            PaintTarget::Shader(key, index, _) => {
                shader::colour(e, key, *index, css);
                return;
            }
            PaintTarget::Border => ("border-color", Some(css)),
            PaintTarget::Shadow(property, shadow, raw) => {
                let mut shadow = shadow.clone();
                shadow.color = Some(css);
                (*property, shadow.replace(property, raw))
            }
            PaintTarget::Svg(kind, old) => {
                e.preview_svg_paint(*kind, *old, &css);
                return;
            }
            PaintTarget::Variable(name) => {
                e.preview_variable(name, css);
                return;
            }
        };
        e.preview_styles(BTreeMap::from([(property.to_owned(), value)]));
    }
}

fn preview_picker(s: &mut App, edit: impl FnOnce(&mut PaintPicker)) {
    let Some(mut picker) = s.paint_picker.take() else { return };
    edit(&mut picker);
    if let Some(e) = s.editor_mut() { picker.preview(e); }
    s.paint_picker = Some(picker);
}

pub fn close_paint_picker(s: &mut App, apply: bool) {
    let Some(picker) = s.paint_picker.take() else { return };
    s.with_editor(|e, db| {
        if e.design.id != picker.design || e.selected != picker.selection { return; }
        match picker.target {
            PaintTarget::Stage(page) => e.finish_stage_preview(db, !apply || page != e.page, "Page colour"),
            PaintTarget::TextRange => {
                if let Some(ct) = &mut e.canvas_text { ct.preview_color = None; }
                let paint = Paint { hex: picker.hsv.hex(), alpha: picker.alpha };
                if apply && let Some(color) = paint.rgba() { e.format_selection(db, "color", &color.to_hex()); }
            }
            PaintTarget::Shader(key, index, original) => {
                if !apply { shader::colour(e, &key, index, original); }
            }
            PaintTarget::Variable(_) => e.finish_variable_preview(db, !apply),
            _ => e.end_style_preview(db, !apply, "Edit colour"),
        }
    });
}

fn swatch(t: &Theme, key: String, paint: Paint, help: &str, target: PaintTarget) -> El {
    let tint = paint.rgba().map(sheet_render::color).unwrap_or(Color::TRANSPARENT);
    el().key(key.clone()).size(28.0, 28.0).radius(7.0).clip_rounded(7.0).fill(t.well).border(1.0, t.border)
        .child(el().w_full().h_full().radius(7.0).fill(tint).border(1.0, t.edge))
        .cursor(Cursor::Pointer).focusable(true).label(help.to_owned()).help(help.to_owned())
        .on_press(move |s: &mut App| {
            let Some(e) = s.editor() else { return };
            let hsv = Hsv::from_hex(&paint.hex).unwrap_or_default();
            s.paint_picker = Some(PaintPicker {
                anchor: if matches!(target, PaintTarget::Svg(_, Some(_))) { "svg/colour-list".into() } else { key.clone() },
                trigger: if matches!(target, PaintTarget::TextRange) { "canvas-text".into() } else { key.clone() },
                target: target.clone(),
                design: e.design.id.clone(),
                selection: e.selected.clone(),
                hsv,
                alpha: paint.alpha,
                hex: rune::TextEdit::new(hsv.hex()),
            });
        })
}

pub fn paint_picker(t: &Theme, picker: &PaintPicker) -> El {
    let kit = Kit::neutral(t.dark);
    let color = ColorPicker::new(picker.hsv).size(216.0, 150.0)
        .on_change(|s: &mut App, hsv, _| {
            preview_picker(s, |picker| picker.hsv = hsv);
        })
        .hex_field(&picker.hex, |s: &mut App| {
            s.paint_picker.as_mut().map_or(&mut s.scratch, |picker| &mut picker.hex)
        })
        .build(&kit);
    let alpha = slider(t, "paint-picker/opacity", tr!("Opacity"), format!("{}%", picker.alpha), f32::from(picker.alpha) / 100.0, |s, value, phase, _| {
        if matches!(phase, Slide::Moving) {
            preview_picker(s, |picker| picker.alpha = (value * 100.0).round() as u8);
        }
    });
    solid_sheet(t, col().key("paint-picker").w(240.0).padding(12.0).gap(10.0), 14.0)
        .label(tr!("Colour picker"))
        .child(color)
        .child(alpha)
        .children(matches!(picker.target, PaintTarget::Fill).then(|| {
            ghost(t, "paint-picker/bind", tr!("Bind colour variable")).label(tr!("Bind colour variable")).on_press(|s: &mut App| {
                close_paint_picker(s, false);
                if let Some(ed) = s.editor_mut() {
                    ed.inspect_property(ed.fill_property(), "fill/swatch");
                    ed.show_bindings();
                }
            })
        }))
        .child(row().w_full().gap(6.0)
            .child(el().grow(1.0))
            .child(ghost(t, "paint-picker/cancel", tr!("Cancel")).on_press(|s: &mut App| close_paint_picker(s, false)))
            .child(primary(t, "paint-picker/apply", tr!("Apply")).on_press(|s: &mut App| {
                close_paint_picker(s, true);
            })))
        .focus_return(picker.trigger.clone())
        .anchored_fit(picker.anchor.clone(), Side::Left, Align::Start, 8.0)
        .modal(true, |s: &mut App| close_paint_picker(s, false))
}

fn fill_fields(t: &Theme, ed: &Editor, paint: Paint, target: PaintTarget) -> El {
    row().w_full().gap(6.0).items_center()
        .child(swatch(t, "fill/swatch".into(), paint, tr!("Pick fill colour"), target))
        .child(quick(t, ed, "fill", Prefix::Letter("#"), "FFFFFF"))
        .child(el().w(64.0).child(quick(t, ed, "fill-alpha", Prefix::Letter("%"), "100")))
}

fn fill(t: &Theme, ed: &Editor, text: bool) -> El {
    if !text && let Some(fill) = shader::fill(t, ed) { return fill; }
    let actions = |control: El| if text || ed.style_target().and_then(|id| ed.doc.element(&id)).is_none_or(|e| matches!(e.tag.as_str(), "img" | "video" | "canvas") || e.attributes.contains_key(sheet_model::three::ATTRIBUTE)) {
        control
    } else {
        row().items_center().gap(4.).child(shader::add_button(t)).child(control)
    };
    let prop = if ed.layered_fill() { "background-image" } else { ed.fill_property() };
    let mut body = col().w_full().gap(5.0);
    if ed.layered_fill() {
        let image = ed.inspection.declared.get(prop).cloned().unwrap_or_default();
        let name = if image.contains("gradient(") { tr!("Gradient") } else { tr!("Image or custom fill") };
        body = body.child(label(name, ty::SM, t.ink).help(image));
    } else if let Some(paint) = ed.fill_paint() {
        body = body.child(fill_fields(t, ed, paint, PaintTarget::Fill));
    } else {
        let add = styles(&[(prop, if text { "#1c1c1c" } else { "#d9d9d9" })]);
        return section(t, tr!("Fill"), false, Some(actions(add_remove(t, "fill", false, add, &[], "Fill"))), None);
    }
    body = body.child(source_line(t, ed, "fill/source", prop, ""));
    let mut title = tr!("Fill");
    if text && let Some(runs) = text_range::runs(t, ed) {
        title = tr!("Base fill");
        body = body.child(runs);
    }
    section(t, title, true, Some(actions(inspect_button(t, "fill/toggle", prop, tr!("Inspect fill")))), Some(body))
}

fn svg_fill(t: &Theme, ed: &Editor) -> (El, Option<El>) {
    let paints = ed.svg_paints();
    let fill_kind = ed.svg_fill_kind(&paints);
    let mut colors = Vec::new();
    for (_, kind, color) in &paints {
        if let Some(color) = color && !colors.contains(&(*kind, *color)) {
            colors.push((*kind, *color));
        }
    }
    let fills: Vec<_> = colors.iter().filter(|(kind, _)| *kind == fill_kind).collect();
    let has_fill = !fills.is_empty();
    let can_fill = paints.iter().any(|(_, kind, _)| *kind == fill_kind);
    let control = can_fill.then(|| icon_button(t, "svg/fill/toggle", if has_fill { "minus" } else { "plus" },
        if has_fill { tr!("Remove SVG paint") } else { tr!("Add SVG paint") }).on_press(move |s: &mut App| {
            s.with_editor(|e, db| e.set_svg_paint(db, fill_kind, None, if has_fill { "none" } else { "#d9d9d9" }));
        }));
    let title = if fill_kind == SvgPaintKind::Stroke { tr!("Stroke") } else { tr!("Fill") };
    let body = match fills.as_slice() {
        [(_, color)] => Some(fill_fields(t, ed, Paint::from_rgba(*color), PaintTarget::Svg(fill_kind, None))),
        [] => None,
        _ => Some(row().w_full().gap(6.0).items_center()
            .child(swatch(t, "fill/swatch".into(), Paint::from_rgba(fills[0].1), tr!("Set a single SVG paint colour"), PaintTarget::Svg(fill_kind, None)))
            .child(quick(t, ed, "fill", Prefix::Letter("#"), tr!("Mixed")))),
    };
    let mut list = col().key("svg/colour-list").w_full().gap(5.0);
    let has_colors = !colors.is_empty();
    for (i, (kind, color)) in colors.into_iter().enumerate() {
        let paint = Paint::from_rgba(color);
        list = list.child(row().w_full().gap(8.0).items_center()
            .child(swatch(t, format!("svg/colour/{i}"), paint.clone(), tr!("Edit SVG colour"), PaintTarget::Svg(kind, Some(color))))
            .child(label(if kind == SvgPaintKind::Fill { tr!("Fill") } else { tr!("Stroke") }, ty::XS, t.muted_fg).grow(1.0))
            .child(label(format!("#{}", paint.hex), ty::MONO_SM, t.ink)));
    }
    (section(t, title, has_fill, control, body), has_colors.then(|| section(t, tr!("SVG colours"), true, None, Some(list))))
}

fn border(t: &Theme, ed: &Editor) -> El {
    use sheet_css::style::BorderStyle;
    let current = ed.style_target().and_then(|id| ed.styled.by_id.get(&id)).map(|&i| ed.styled.nodes[i].style.border.top);
    let present = ed.style("border-width").is_some() || ed.style("border").is_some() || current.is_some_and(|border| border.style != BorderStyle::None);
    let add = styles(&[("border-width", "1px"), ("border-style", "solid"), ("border-color", "#1c1c1c")]);
    let toggle = add_remove(t, "border", present, add, &["border", "border-width", "border-style", "border-color"], "Border");
    if !present {
        return section(t, tr!("Border"), false, Some(toggle), None);
    }
    let paint = current.map(|b| Paint::from_rgba(b.color)).unwrap_or_else(|| Paint { hex: "1C1C1C".into(), alpha: 100 });
    let selected = match current.map(|b| b.style) {
        Some(BorderStyle::Dashed) => "Dashed",
        Some(BorderStyle::Dotted) => "Dotted",
        Some(BorderStyle::Double) => "Double",
        _ => "Solid",
    };
    let style = row().key("border/style").h(26.0).px(8.0).gap(6.0).items_center().radius(7.0).fill(t.field).border(1.0, t.field_edge)
        .focusable(true).label(tr!("Border style"))
        .child(label(crate::i18n::text(selected), ty::SM, t.ink).grow(1.0))
        .child(icon("chevron-down", 10.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let mut menu = Menu::new("border/style", |s, id, _| s.with_editor(|e, db| e.set_style(db, "border-style", Some(id.to_owned()))));
            for item in ["Solid", "Dashed", "Dotted"] {
                menu = menu.item(Item::new(item.to_ascii_lowercase(), crate::i18n::text(item)).checked(selected == item));
            }
            s.open_menu(menu);
        });
    let color_hint = format!("#{}", paint.hex);
    section(t, tr!("Border"), true, Some(toggle), Some(col().w_full().gap(6.0)
        .child(row().w_full().gap(6.0).items_center()
            .child(el().w(62.0).child(quick(t, ed, "border-width", Prefix::Letter("W"), "1")))
            .child(swatch(t, "border/swatch".into(), paint, tr!("Pick border colour"), PaintTarget::Border))
            .child(quick(t, ed, "border-color", Prefix::None, &color_hint)))
        .child(style)))
}

fn shadow(t: &Theme, ed: &Editor, text: bool, svg: bool) -> El {
    let (prop, default): (&'static str, &str) = if svg {
        ("filter", "drop-shadow(0 4px 12px rgba(0, 0, 0, 0.25))")
    } else if text {
        ("text-shadow", "0 1px 2px rgba(0, 0, 0, 0.25)")
    } else {
        ("box-shadow", "0 4px 12px rgba(0, 0, 0, 0.15)")
    };
    let raw = ed.style(prop).unwrap_or("");
    let parts = shadow_parts(prop, raw);
    let present = if svg {
        parts.iter().any(|part| sheet_css::tokens::function(part).is_some_and(|(name, _)| name == "drop-shadow"))
    } else {
        !parts.is_empty()
    };
    let toggle = icon_button(t, "shadow/toggle", if present { "minus" } else { "plus" },
        if present { tr!("Remove shadow") } else { tr!("Add shadow") })
        .on_press(move |s: &mut App| s.with_editor(|e, db| {
            let value = if svg {
                replace_drop_shadow(e.style(prop).unwrap_or(""), (!present).then_some(default))
            } else {
                (!present).then(|| default.to_owned())
            };
            e.set_style(db, prop, value);
        }));
    if !present {
        return section(t, tr!("Shadow"), false, Some(toggle), None);
    }
    let mut body = col().w_full().gap(6.0);
    for (i, part) in parts.into_iter().enumerate() {
        if let Some(layer) = ShadowLayer::parse(prop, i, part) {
            let current = ed.style_target().and_then(|id| ed.styled.by_id.get(&id)).map(|&i| ed.styled.nodes[i].style.color);
            let paint = layer.color.as_deref().and_then(Paint::parse)
                .unwrap_or_else(|| Paint::from_rgba(current.unwrap_or(sheet_css::Rgba::BLACK)));
            let mut fields = row().w_full().gap(4.0).items_center()
                .child(swatch(t, format!("shadow/{i}/colour"), paint, tr!("Pick shadow colour"), PaintTarget::Shadow(prop, layer.clone(), raw.to_owned())));
            for (axis, (short, title)) in [("X", tr!("Horizontal offset")), ("Y", tr!("Vertical offset")), ("B", tr!("Blur")), ("S", tr!("Spread"))]
                .into_iter().take(if prop == "box-shadow" { 4 } else { 3 }).enumerate()
            {
                let (layer, raw) = (layer.clone(), raw.to_owned());
                fields = fields.child(row().key(format!("shadow/{i}/{axis}")).min_w(0.0).grow(1.0).h(28.0).px(4.0).gap(3.0).items_center()
                    .radius(6.0).fill(t.field).border(1.0, t.field_edge).cursor(Cursor::ResizeEw).help(title).label(title)
                    .child(label(short, ty::MONO_XS, t.muted_fg))
                    .child(label(format!("{}", layer.lengths[axis]), ty::MONO_XS, t.ink).truncate())
                    .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
                        let step = if tx.mods().shift { 10.0 } else { 1.0 };
                        s.with_editor(|e, db| match d.phase {
                            rune::Phase::Down => d.data = layer.lengths[axis],
                            rune::Phase::Move => {
                                let mut layer = layer.clone();
                                let v = d.data + d.dx.round() * step;
                                layer.lengths[axis] = if axis == 2 { v.max(0.0) } else { v };
                                e.preview_styles(BTreeMap::from([(prop.to_owned(), layer.replace(prop, &raw))]));
                            }
                            rune::Phase::Up => e.end_style_preview(db, d.cancelled(), "Edit shadow"),
                        });
                    }));
            }
            body = body.child(fields);
        }
    }
    section(t, tr!("Shadow"), true, Some(toggle), Some(body.child(quick(t, ed, prop, Prefix::None, default))))
}

const WEIGHTS: [(&str, &str); 9] = [
    ("100", "Thin"),
    ("200", "Extra light"),
    ("300", "Light weight"),
    ("400", "Regular"),
    ("500", "Medium"),
    ("600", "Semibold"),
    ("700", "Bold"),
    ("800", "Extra bold"),
    ("900", "Black"),
];

fn weight_name(w: &str) -> String {
    WEIGHTS.iter().find(|(k, _)| *k == w).map_or_else(|| tr!("Custom {{0}}", w), |(_, n)| format!("{} {w}", crate::i18n::text(n)))
}

/// The first family a CSS `font-family` list names, without quotes.
fn first_family(css: &str) -> &str {
    css.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).trim()
}

fn family_fallback(family: &str) -> &'static str {
    if family.ends_with(" Mono") || family == "Fira Code" || rune::text::installed_families().iter().any(|f| f.name() == family && f.monospace()) {
        "monospace"
    } else if matches!(family, "Lora" | "Playfair Display") {
        "serif"
    } else {
        "sans-serif"
    }
}

fn font_choices(mut menu: Menu, current: &str) -> Menu {
    let bundled = sheet_render::fonts::bundled();
    for f in bundled {
        menu = menu.item(Item::new(&f.name, &f.name).checked(f.name.eq_ignore_ascii_case(current)).detail(f.weight_label()));
    }
    let mut first = true;
    for f in rune::text::installed_families() {
        if bundled.iter().any(|b| b.name.eq_ignore_ascii_case(f.name())) { continue; }
        if first { menu = menu.separator(); first = false; }
        let mut item = Item::new(f.name(), f.name()).checked(f.name().eq_ignore_ascii_case(current));
        if let [min, .., max] = f.weights() { item = item.detail(format!("{min}–{max}")); }
        if let [w] = f.weights() { item = item.detail(w.to_string()); }
        menu = menu.item(item);
    }
    menu
}

/// The font: a menu of the fonts installed on this machine. The list is read once per process,
/// on a worker thread the first time a text layer is shown, so the menu opens without a wait.
fn font_picker(t: &Theme, ed: &Editor) -> El {
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| {
        let _ = std::thread::Builder::new().name("sheet-fonts".into()).spawn(|| rune::text::installed_families().len());
    });
    let name = ed.effective("font-family").map(first_family).filter(|n| !n.is_empty()).unwrap_or("Default").to_owned();
    row().key("type/font").w_full().h(28.0).pl(8.0).pr(6.0).gap(6.0).radius(7.0).items_center().fill(t.field).border(1.0, t.field_edge)
        .hover(t.hover).focusable(true).motion(mo::HOVER).label(tr!("Font"))
        .child(label(name.clone(), ty::SM, t.ink).grow(1.0).min_w(0.0).truncate())
        .child(icon("chevron-down", 12.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let m = Menu::new("type/font", |s: &mut App, family, _: &mut Tx| {
                let generic = family_fallback(family);
                let css = format!("\"{family}\", {generic}");
                s.with_editor(|e, db| e.set_style(db, "font-family", Some(css)));
            });
            s.open_menu(font_choices(m, &name));
        })
}

/// Type: the words, font, weight, size, line height, tracking, alignment and underline.
fn type_section(t: &Theme, ed: &Editor) -> El {
    let mut c = col().w_full().gap(6.0);
    if let Some(id) = ed.selected.as_ref().filter(|id| ed.text_target(id).is_none()) {
        let id = id.clone();
        c = c.child(ghost(t, "type/edit-runs", tr!("Edit formatted text")).on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(e) = s.editor_mut() && (e.canvas_text.is_some() || e.begin_canvas_text(&id)) { tx.focus("canvas-text", false); }
        }));
    } else if let Some(edit) = &ed.text_edit {
        // Rune doesn't elide editable text. Keep the full value and caret in a
        // one-line viewport, with an ellipsized preview until the field has focus.
        let input = text_input(edit, ty::SM)
            .key("prop/text")
            .label(tr!("Text content"))
            .help(edit.text.clone())
            .w_full().min_w(0.)
            .color(if ed.text_field_focused { t.ink } else { Color::TRANSPARENT })
            .on_focus_change(|s: &mut App, focused, _| {
                if let Some(ed) = s.editor_mut() { ed.text_field_focused = focused; }
            })
            .on_edit(|s: &mut App| s.editor_edit(|e| e.text_edit.as_mut()))
            .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_text(db)));
        let field = rune::auto_grow(input, 1, 1).min_w(0.);
        c = c.child(field_input(t, field, "prop/text").min_w(0.).clip_rounded(6.)
            .children((!ed.text_field_focused).then(|| {
                label(edit.text.replace(['\r', '\n'], " "), ty::SM, t.ink)
                    .key("prop/text/preview").a11y_hidden().truncate().min_w(0.)
                    .pin(Some(8.), Some((28. - ty::SM.line_px()) / 2.), Some(8.), None)
            })));
    }
    let current = ed.effective("font-weight").unwrap_or("400").to_owned();
    let family = ed.effective("font-family").and_then(|css| sheet_render::fonts::family_info(first_family(css)));
    let availability = family.as_ref().map(|family| {
        let mut details = vec![if family.bundled { tr!("Bundled").to_owned() } else { tr!("System").to_owned() }, family.styles.join(", ")];
        if !family.axes.contains_key("wght") { details.push(family.weight_label()); }
        details.extend(family.axes.iter().map(|(name, [min, max])| format!("{name} {min}–{max}")));
        details.join(" · ")
    });
    let weight = row().key("type/weight").grow(1.0).min_w(0.0).h(28.0).pl(8.0).pr(6.0).gap(6.0).radius(7.0).items_center().fill(t.field).border(1.0, t.field_edge)
        .hover(t.hover).focusable(true).motion(mo::HOVER).label(tr!("Weight"))
        .child(label(weight_name(&current), ty::SM, t.ink).grow(1.0).truncate())
        .child(icon("chevron-down", 12.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let mut m = Menu::new("type/weight", |s: &mut App, w, _: &mut Tx| {
                s.with_editor(|e, db| e.set_style(db, "font-weight", Some(w.to_owned())));
            });
            for (k, n) in WEIGHTS {
                let substitute = family.as_ref().is_some_and(|f| k.parse().is_ok_and(|w| !f.has_weight(w)));
                let detail = if substitute { tr!("{{0}} · fallback", k) } else { k.to_owned() };
                m = m.item(Item::new(k, crate::i18n::text(n)).detail(detail).checked(current == k));
            }
            s.open_menu(m);
        });
    let align = ed.effective("text-align").unwrap_or("left");
    let aligns = segmented(
        t,
        "type/align",
        vec![
            Seg { id: "left".into(), icon: Some("text-left"), label: String::new(), help: Some(tr!("Align text left").into()) },
            Seg { id: "center".into(), icon: Some("text-center"), label: String::new(), help: Some(tr!("Center text").into()) },
            Seg { id: "right".into(), icon: Some("text-right"), label: String::new(), help: Some(tr!("Align text right").into()) },
        ],
        match align {
            "center" => "center",
            "right" | "end" => "right",
            _ => "left",
        },
        |s: &mut App, id, _| s.with_editor(|e, db| e.set_style(db, "text-align", Some(id.to_owned()))),
    );
    let underlined = ed.target_style().is_some_and(|s| s.underline);
    let substitutions = ed.rendered_fonts.iter().filter(|f| f.substituted).map(|f| format!("{} {}", f.family, f.weight)).collect::<Vec<_>>();
    c = c
        .child(font_picker(t, ed))
        .children(availability.map(|info| label(info.clone(), ty::XS, t.muted_fg).key("type/available").w_full().truncate().help(info)))
        .child(source_line(t, ed, "type/family-source", "font-family", tr!("Family")))
        .child(row().w_full().gap(6.0).child(weight).child(el().w(84.0).child(quick(t, ed, "font-size", Prefix::Letter("Sz"), "16"))))
        .child(source_line(t, ed, "type/weight-source", "font-weight", tr!("Weight")))
        .children((!substitutions.is_empty()).then(|| {
            label(tr!("Rendered as {{0}}", substitutions.join(", ")), ty::XS, t.muted_fg).key("type/substitution").w_full().wrap()
        }))
        .child(row().w_full().gap(6.0)
            .child(quick(t, ed, "line-height", Prefix::Letter("Lh"), tr!("Auto")))
            .child(quick(t, ed, "letter-spacing", Prefix::Letter("Ls"), "0")))
        .child(aligns)
        .child(checkbox(t, "type/underline", tr!("Underline"), underlined, move |s: &mut App, v: bool| {
            s.with_editor(|e, db| e.set_style(db, "text-decoration-line", Some(if v { "underline" } else { "none" }.into())));
        }));
    section(t, tr!("Text"), true, None, Some(c))
}

/// Everything else the layer sets, as authored CSS, folded by default.
fn css(t: &Theme, ed: &Editor) -> El {
    let open = ed.css_open;
    let toggle = glyph(t, "css/toggle".into(), if open { "chevron-down" } else { "chevron-right" }, false, if open { tr!("Hide CSS") } else { tr!("Show CSS") })
        .on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.css_open = !e.css_open;
            }
        });
    let rest = ed.fields.len() + ed.rules.len();
    let title = if rest > 0 { tr!("CSS  {{0}}", rest) } else { "CSS".to_owned() };
    if !open {
        return section(t, &title, false, Some(toggle), None);
    }
    let mut all = col().w_full().gap(4.0);
    for (k, f) in ed.fields.iter().enumerate() {
        let name = f.name.clone();
        let target = ed.selected.clone();
        let save = move |s: &mut App, _: &mut Tx| s.with_editor(|e, db| {
            if e.selected == target {
                e.commit_field(db, &name);
            }
        });
        let input = text_input(&f.edit, ty::MONO_SM)
            .key(format!("prop/{}", f.name))
            .label(f.name.clone())
            .w_full()
            .color(t.ink)
            .on_edit(move |s: &mut App| s.editor_edit(|e| e.fields.get_mut(k).map(|f| &mut f.edit)))
            .on_submit(save.clone())
            .on_focus_lost(save);
        all = all.child(
            row().w_full().gap(8.0).items_center()
                .child(label(f.name.clone(), ty::MONO_XS, t.muted_fg).w(96.0).truncate())
                .child(el().grow(1.0).min_w(0.0).child(field_input(t, input, &format!("prop/{}", f.name)))),
        );
    }
    let style: TextStyle = ty::MONO_SM;
    all = all.child(field(t, "prop/new", tr!("New CSS declaration"), &ed.new_prop, style, |s: &mut App| s.editor_edit(|e| Some(&mut e.new_prop))).on_key(|s: &mut App, k, _| {
        if k.key == rune::Key::Enter {
            s.with_editor(|e, db| e.commit_new_prop(db));
            true
        } else {
            false
        }
    }));
    all = all.child(label(tr!("Add a property as name: value, then Return."), ty::XS, t.muted_fg));
    if !ed.rules.is_empty() {
        all = all.child(label(tr!("From stylesheets"), TextStyle { size: 11.0, weight: 600.0, ..ty::MEDIUM }, t.ink.alpha(0.8)).mt(8.0));
        for (i, rule) in ed.rules.iter().enumerate() {
            all = all.child(matched_rule(t, i, rule));
        }
    }
    section(t, &title, true, Some(toggle), Some(all))
}

/// A stylesheet rule that styles the selection, read-only: where it applies and what it sets.
/// Agents' class CSS, Tailwind variants, `:hover` looks and keyframes show here.
fn matched_rule(t: &Theme, i: usize, rule: &sheet_css::rules::Matched) -> El {
    let mut head = row().w_full().gap(6.0).items_center()
        .child(label(rule.selector.clone(), ty::MONO_XS, t.ink).truncate().grow(1.0).min_w(0.0));
    if rule.state == sheet_css::rules::State::Hover {
        head = head.child(label("hover", ty::MONO_XS, t.muted_fg).px(5.0).h(16.0).radius(5.0).fill(t.field));
    }
    let mut card = col().key(format!("css/rule/{i}")).w_full().gap(3.0).px(8.0).py(8.0).radius(8.0).border(1.0, t.line.alpha(0.7));
    for c in &rule.conditions {
        card = card.child(label(c.clone(), ty::MONO_XS, t.muted_fg).truncate());
    }
    card = card.child(head);
    for (k, v) in &rule.declarations {
        card = card.child(
            row().w_full().gap(8.0)
                .child(label(k.to_string(), ty::MONO_XS, t.muted_fg).w(96.0).truncate())
                .child(label(v.clone(), ty::MONO_XS, t.ink).wrap_anywhere().grow(1.0).min_w(0.0)),
        );
    }
    card
}

#[cfg(test)]
#[test]
fn inspector_text_preview_truncates_without_changing_the_edit() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let copy = "A long paragraph that needs more than one line in the inspector.\nSecond line.";
    app.with_editor(|ed, db| ed.drop_text(db, [0., 0.], copy));
    let mut rt = rune::Runtime::new(app, |app: &App, cx| {
        type_section(&app.theme(cx), app.editor().expect("editor"))
    }, (240., 420.), rune::Env::default());
    rt.frame(0.);
    let preview = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("prop/text/preview")).expect("preview");
    assert!(preview.text_cut && !preview.wrap);
    let input = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("prop/text")).expect("input");
    assert_eq!(input.help.as_deref(), Some(copy));
    rt.click("prop/text/well");
    rt.frame(0.016);
    assert!(rt.find("prop/text/preview").is_none());
    assert_eq!(rt.state.editor().expect("editor").text_edit.as_ref().expect("edit").text, copy);
    rt.key(rune::KeyEvent { key: rune::Key::Command('a'), mods: rune::Mods { cmd: true, ..Default::default() } });
    rt.key(rune::KeyEvent { key: rune::Key::Text("Replacement".into()), mods: Default::default() });
    rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: Default::default() });
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.doc.inline_text(ed.selected.as_ref().expect("text")).expect("content").text, "Replacement");
    rt.update(|_, tx| tx.blur());
    rt.frame(0.016);
    let preview = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("prop/text/preview")).expect("restored preview");
    assert_eq!(preview.text.as_deref(), Some("Replacement"));
    assert!(!preview.text_cut);
}

#[cfg(test)]
#[test]
fn raw_css_value_is_saved_when_a_click_leaves_the_field() {
    let mut app = App::init_at(":memory:".into(), true);
    let design = app.db.as_ref().unwrap().create("CSS edit").unwrap().id;
    app.open(&design);
    app.with_editor(|ed, db| {
        ed.add_frame(db, 100.0, 100.0, "Frame");
        ed.set_style(db, "outline-offset", Some("2px".into()));
        ed.css_open = true;
    });
    let id = app.editor().unwrap().selected.clone().unwrap();
    let mut rt = rune::Runtime::new(app, |app: &App, cx| {
        col().w_full()
            .child(el().key("outside").h(24.0).w_full().hit())
            .child(css(&app.theme(cx), app.editor().unwrap()))
    }, (500.0, 400.0), rune::Env::default());
    rt.frame(0.0);
    rt.update(|_, tx| tx.focus("prop/outline-offset", false));
    rt.frame(0.1);
    rt.key(rune::KeyEvent { key: rune::Key::Command('a'), mods: rune::Mods { cmd: true, ..Default::default() } });
    rt.key(rune::KeyEvent { key: rune::Key::Text("8px".into()), mods: rune::Mods::default() });
    rt.frame(0.2);
    assert_eq!(rt.state.editor().unwrap().doc.element(&id).unwrap().styles["outline-offset"], "2px");
    let (x, y) = rt.find("outside").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.3);
    assert_eq!(rt.state.editor().unwrap().doc.element(&id).unwrap().styles["outline-offset"], "8px");
}
