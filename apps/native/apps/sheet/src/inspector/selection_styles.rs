use super::{App, Editor, Theme, field, ghost, icon, label, section, solid_sheet, ty};
use crate::editor::StyleGroup;
use rune::{Align, El, ScrollSpec, Side, col, el, row};

fn swatch(t: &Theme, code: &str) -> Option<El> {
    let color = sheet_css::color::parse_color(code)?.resolve(sheet_css::Rgba::BLACK);
    Some(el().size(15.0, 15.0).radius(4.0).fill(sheet_render::color(color)).border(1.0, t.edge))
}

fn item(t: &Theme, group: &StyleGroup, index: usize, colors: bool) -> El {
    let title = crate::i18n::text(group.title);
    let key = if colors { format!("selection/color/{index}") } else { format!("selection/style/{}", group.title.to_lowercase().replace(' ', "-")) };
    let value = group.value.as_deref().unwrap_or(tr!("Mixed"));
    let detail = group.variable.as_deref().unwrap_or(value);
    let color = group.variable.is_some();
    let caption = match &group.mode {
        Some(mode) if color => format!("{detail} · {mode}"),
        _ => detail.to_owned(),
    };
    let count = group.targets.len();
    let name = tr!("{{0}} · {{1}} · {{2}} uses", title, caption, count);
    row().key(key.clone()).w_full().h(30.0).px(7.0).gap(6.0).radius(6.0).items_center().fill(t.field).hover(t.hover)
        .focusable(true).label(name.clone()).help(name)
        .children((!colors).then(|| label(title, ty::SM, t.muted_fg).w(72.0)))
        .children(swatch(t, value))
        .child(label(caption, ty::SM, if color { t.component } else { t.ink }).min_w(0.0).grow(1.0).truncate())
        .children(colors.then(|| label(count.to_string(), ty::MONO_XS, t.muted_fg)))
        .child(icon("chevron-right", 11.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() { e.inspect_group(colors, index, &key); }
        })
}

pub(super) fn common(t: &Theme, ed: &Editor) -> El {
    let mut fields = col().w_full().gap(5.0);
    if ed.common_styles.is_empty() {
        fields = fields.child(label(tr!("Select visible, unlocked elements outside fixed component parts to edit them together."), ty::SM, t.muted_fg).wrap().w_full());
    }
    for (index, group) in ed.common_styles.iter().enumerate() {
        fields = fields.child(item(t, group, index, false));
    }
    section(t, tr!("Shared properties"), true, None, Some(fields))
}

pub(super) fn colors(t: &Theme, ed: &Editor) -> El {
    let open = ed.selection_colors.is_some();
    let toggle = super::glyph(t, "selection/colors".into(), if open { "chevron-down" } else { "chevron-right" },
        false, tr!("Inspect colour usage")).label(tr!("Inspect colour usage"))
        .on_press(|s: &mut App| { if let Some(ed) = s.editor_mut() { ed.toggle_selection_colors(); } });
    let list = ed.selection_colors.as_ref().map(|groups| {
        let mut fields = col().w_full().gap(5.0).child(label(tr!("Text and fills on visible, editable layers"), ty::XS, t.muted_fg));
        if groups.is_empty() { fields = fields.child(label(tr!("No editable colours"), ty::SM, t.muted_fg)); }
        for (i, group) in groups.iter().enumerate() {
            fields = fields.child(item(t, group, i, true));
        }
        fields
    });
    section(t, tr!("Selection colours"), open, Some(toggle), list)
}

pub(super) fn binding_picker(t: &Theme, ed: &Editor) -> Option<El> {
    let panel = ed.property_editor.as_ref()?;
    let (search, variables) = panel.variables.as_ref()?;
    let mode = panel.group.as_ref().and_then(|g| g.mode.as_deref()).or_else(|| ed.selected.as_deref().and_then(|id| ed.active_mode(id)));
    let title = mode.map_or_else(|| tr!("Bind variable").into(), |mode| tr!("Bind variable · {{0}}", mode));
    let mut choices = col().w_full().gap(2.0);
    let mut count = 0;
    for v in variables.iter().filter(|v| v.matches(&search.text)) {
        let name = v.name.clone();
        let value = v.display();
        let hint = tr!("Bind --{{0}} · {{1}}", name, value);
        count += 1;
        choices = choices.child(row().key(format!("source/variable/{name}")).w_full().h(30.0).px(6.0).items_center().gap(6.0)
            .hover(t.hover).radius(6.0).focusable(true).label(hint.clone()).help(hint)
            .children(v.color.map(|c| el().size(15.0, 15.0).radius(4.0).fill(sheet_render::color(c)).border(1.0, t.edge)))
            .child(label(format!("--{name}"), ty::SM, t.ink).grow(1.0).min_w(0.0).truncate())
            .child(label(value, ty::MONO_XS, t.muted_fg).max_w(98.0).truncate())
            .on_press(move |s: &mut App| { if let Some(e) = s.editor_mut() { e.choose_binding(&name); } }));
    }
    if count == 0 {
        let hint = if variables.is_empty() { tr!("No compatible variables. Add one in Variables.") } else { tr!("No matching variables.") };
        choices = choices.child(label(hint, ty::SM, t.muted_fg).wrap().w_full());
    }
    let body = col().key("binding-picker").w(300.0).padding(12.0).gap(8.0)
        .role("dialog").label(tr!("Bind variable"))
        .child(label(title, ty::MEDIUM, t.ink).truncate())
        .child(field(t, "source/search", tr!("Search variables"), search, ty::SM, |s| {
            s.editor_edit(|e| e.property_editor.as_mut()?.variables.as_mut().map(|(search, _)| search))
        }))
        .child(col().key("source/options").w_full().max_h(214.0).scroll(ScrollSpec::default()).child(choices))
        .child(ghost(t, "source/back", tr!("Back")).on_press(|s: &mut App| {
            if let Some(p) = s.editor_mut().and_then(|ed| ed.property_editor.as_mut()) { p.variables = None; }
        }));
    Some(solid_sheet(t, body, 14.0).focus_return(panel.anchor.clone())
        .anchored_fit(panel.anchor.clone(), Side::Left, Align::Start, 8.0).modal(true, |s: &mut App| {
            if let Some(e) = s.editor_mut() { e.property_editor = None; }
        }))
}
