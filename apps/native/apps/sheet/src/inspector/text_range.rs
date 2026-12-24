use rune::{Align, El, Side, Tx, col, el, row};

use crate::App;
use crate::editor::Editor;
use crate::icons::icon;
use crate::menu::{Anchor, Item, Menu};
use crate::props::Paint;
use crate::theme::{Theme, mo, ty};
use crate::variables::{Kind, Variable};
use crate::widgets::{ghost, label, solid_sheet};
use super::{PaintTarget, WEIGHTS, section, swatch};

pub(crate) fn range_popup_open(app: &App) -> bool {
    matches!(app.menu.as_ref().map(|m| &m.anchor), Some(Anchor::Key(key)) if key.starts_with("text-range/"))
        || app.paint_picker.as_ref().is_some_and(|p| matches!(p.target, PaintTarget::TextRange))
}

fn choice(t: &Theme, key: String, title: &str) -> El {
    row().key(key).h(28.0).px(8.0).gap(6.0).items_center().radius(7.0).hover(t.hover).motion(mo::HOVER)
        .focusable(true).preserve_focus_on_press(true).label(tr!("Selected text: {{0}}", title))
        .child(label(title.to_owned(), ty::SM, t.ink)).child(icon("chevron-down", 12.0, t.muted_fg))
}

fn selected_mode(ed: &Editor) -> Option<&str> {
    let run = ed.canvas_text.as_ref()?.selected_runs().next()?;
    let parent = ed.doc.nodes.get(run)?.parent_id()?;
    let first = ed.styled.by_id.get(parent).copied();
    std::iter::successors(first, |&i| ed.styled.nodes[i].parent)
        .find_map(|i| ed.styled.nodes[i].attributes.get(sheet_model::variables::MODE_ATTRIBUTE).map(String::as_str))
}

fn controls(t: &Theme, ed: &Editor, place: &str) -> Option<El> {
    let style = ed.selected_run_style()?;
    let weight = format!("text-range/{place}/weight");
    let weights = choice(t, weight.clone(), tr!("Weight")).on_press(move |s: &mut App| {
        let current = s.editor().and_then(selected_weight);
        let mut menu = Menu::new(weight.as_str(), |s: &mut App, value, tx| {
            s.with_editor(|ed, db| ed.format_selection(db, "font-weight", value));
            tx.focus("canvas-text", false);
        });
        for (value, name) in WEIGHTS {
            menu = menu.item(Item::new(value, crate::i18n::text(name)).detail(value).checked(current.as_deref() == Some(value)));
        }
        s.open_menu(menu);
    });
    let color = swatch(t, format!("text-range/{place}/color"), Paint::from_rgba(style.color), tr!("Pick selected text colour"), PaintTarget::TextRange)
        .preserve_focus_on_press(true);
    let bind = format!("text-range/{place}/bind");
    let tokens = choice(t, bind.clone(), tr!("Variable")).on_press(move |s: &mut App| {
        let Some(ed) = s.editor() else { return };
        let current = selected_color(ed);
        let mut menu = Menu::new(bind.as_str(), |s: &mut App, value, tx| {
            s.with_editor(|ed, db| ed.format_selection(db, "color", value));
            tx.focus("canvas-text", false);
        });
        let vars = Variable::collect_in(&ed.doc, selected_mode(ed));
        for var in vars.iter().filter(|v| v.kind == Kind::Color) {
            let name = format!("--{}", var.name);
            let item = Item::new(format!("var({name})"), var.name.clone()).detail(var.display());
            menu = menu.item(if current.as_ref() == Some(&name) { item.icon(&crate::icons::solid::CHECK) } else { item });
        }
        if menu.entries.is_empty() {
            menu = menu.item(Item::new("none", tr!("Add a colour in Variables first")).enabled(false));
        }
        s.open_menu(menu);
    });
    Some(row().items_center().gap(4.0).child(weights).child(color).child(tokens))
}

pub(crate) fn text_range_bar(t: &Theme, ed: &Editor) -> Option<El> {
    let controls = controls(t, ed, "canvas")?;
    let owner = &ed.canvas_text.as_ref()?.owner;
    let [_, y, _, h] = ed.displayed_rect(owner)?;
    let side = if ed.pan[1] + (y + h) * ed.zoom + 118.0 <= ed.viewport[3] { Side::Bottom } else { Side::Top };
    Some(solid_sheet(t, controls.key("text-range/bar").padding(5.0).preserve_focus_on_press(true), 12.0)
        .anchored("canvas-text-editor", side, Align::Center, 8.0).anchored_in("canvas-surface"))
}

fn run_color(ed: &Editor, id: &str) -> Option<String> {
    let color = ed.run_style(id)?.color.to_hex().to_ascii_uppercase();
    let parent = ed.doc.element(ed.doc.nodes.get(id)?.parent_id()?)?;
    let token = parent.styles.get("color").and_then(|raw| raw.strip_prefix("var(")?.strip_suffix(')'));
    Some(token.map_or(color, str::to_owned))
}

fn selected_color(ed: &Editor) -> Option<String> {
    let ct = ed.canvas_text.as_ref()?;
    let color = run_color(ed, ct.selected_runs().next()?)?;
    ct.selected_runs().all(|run| run_color(ed, run).as_ref() == Some(&color)).then_some(color)
}

fn selected_weight(ed: &Editor) -> Option<String> {
    let weight = ed.selected_run_style()?.font_weight;
    ed.canvas_text.as_ref()?.selected_runs().all(|run| ed.run_style(run).is_some_and(|s| s.font_weight == weight))
        .then(|| weight.to_string())
}

pub(super) fn selection(t: &Theme, ed: &Editor, id: &str) -> Option<El> {
    let ct = ed.canvas_text.as_ref().filter(|ct| ct.owner == id && ct.has_selection())?;
    let weight = selected_weight(ed).as_deref().map(super::weight_name).unwrap_or_else(|| tr!("Mixed weights").to_owned());
    let detail = format!("{weight} · {}", selected_color(ed).as_deref().unwrap_or(tr!("Mixed colours")));
    let body = col().w_full().gap(8.0)
        .child(label(ct.edit.selected().chars().take(80).collect::<String>(), ty::SM, t.ink).truncate().w_full())
        .child(label(detail, ty::XS, t.muted_fg).truncate().w_full())
        .child(controls(t, ed, "inspector")?)
        .child(ghost(t, "text-range/done", tr!("Done")).preserve_focus_on_press(true)
            .on_press(|s: &mut App| s.with_editor(|ed, db| ed.commit_canvas_text(db))));
    Some(section(t, tr!("Selected text"), true, None, Some(body)))
}

pub(super) fn runs(t: &Theme, ed: &Editor) -> Option<El> {
    let owner = ed.selected.as_deref()?;
    if ed.canvas_text.is_some() || ed.text_target(owner).is_some() { return None; }
    let content = ed.doc.inline_text(owner).ok()?;
    let revision = ed.revision();
    let mut list = col().w_full().gap(2.0).child(label(tr!("Text runs"), ty::LABEL, t.muted_fg));
    for (id, range) in content.runs.iter().filter(|(_, r)| !r.is_empty()).take(6) {
        let style = ed.run_style(id)?;
        let Some(sheet_model::Node::Text(text)) = ed.doc.nodes.get(id) else { continue };
        let value = run_color(ed, id)?;
        let (owner, range) = (owner.to_owned(), range.clone());
        let name: String = text.text.chars().take(50).collect();
        list = list.child(row().key(format!("text-range/run/{id}")).w_full().h(26.0).px(4.0).gap(6.0).items_center()
            .radius(6.0).hover(t.hover).focusable(true).label(tr!("Select {{0}}, {{1}}, weight {{2}}", name, value, style.font_weight))
            .child(el().size(14.0, 14.0).radius(4.0).fill(sheet_render::color(style.color)).border(1.0, t.edge))
            .child(label(name, ty::SM, t.ink).grow(1.0).min_w(0.0).truncate())
            .child(label(value, ty::MONO_XS, t.muted_fg).max_w(114.0).truncate())
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(ed) = s.editor_mut() && ed.revision() == revision && ed.selected.as_ref() == Some(&owner)
                    && ed.begin_canvas_text(&owner) && let Some(ct) = &mut ed.canvas_text
                {
                    ct.edit.set_selection(range.start, range.end);
                    tx.focus("canvas-text", false);
                }
            }));
    }
    if content.runs.len() > 6 {
        list = list.child(label(tr!("Select more runs on the canvas"), ty::XS, t.muted_fg));
    }
    Some(list)
}
