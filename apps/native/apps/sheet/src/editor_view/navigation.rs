use super::{App, Editor, El, LAYER_ROW, LeftTab, ScrollGlide, Theme, Tx, el, field_input, ghost, icon, icon_button, label, row, text_input, ty};
use rune::{Icon, TextEdit, col};
use sheet_model::Node;

static LOCK: Icon = Icon::svg("sheet/locked", r#"<svg viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 10V7a6 6 0 1 1 12 0v3a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3v-6a3 3 0 0 1 3-3Zm2.5 0h7V7a3.5 3.5 0 0 0-7 0Zm2.25 5a1.25 1.25 0 0 1 2.5 0v2a1.25 1.25 0 0 1-2.5 0Z"/></svg>"#);
static UNLOCK: Icon = Icon::svg("sheet/unlocked", r#"<svg viewBox="0 0 24 24"><path fill-rule="evenodd" d="M6 10V7a6 6 0 0 1 12 0h-2.5a3.5 3.5 0 0 0-7 0v3H18a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3v-6a3 3 0 0 1 3-3Zm4.75 5a1.25 1.25 0 0 1 2.5 0v2a1.25 1.25 0 0 1-2.5 0Z"/></svg>"#);

pub(super) fn layer_controls(t: &Theme, ed: &Editor, id: &str, show: bool) -> Option<El> {
    let state = ed.doc.layer_state(id);
    if !show && !state.locked && !state.hidden { return None; }
    let name = ed.doc.layer_name(id);
    let button = |lock: bool, glyph: El, label: &str| {
        let id = id.to_owned();
        let key = if lock { "lock" } else { "visibility" };
        let name = format!("{label} {name}");
        el().key(format!("layer-{key}/{id}")).size(22.0, 24.0).center().radius(6.0).hover(t.hover)
            .role("button").label(name.clone()).help(name).focusable(true).child(glyph)
            .on_press(move |s: &mut App| s.with_editor(|ed, db| ed.toggle_layer_state(db, &id, lock)))
    };
    let lock = rune::icon(if state.locked { &LOCK } else { &UNLOCK }, 13.0).color(if state.locked { t.ink } else { t.muted_fg });
    let eye = icon(if state.hidden { "eye-off" } else { "eye" }, 14.0, if state.hidden { t.ink } else { t.muted_fg });
    Some(row().key(format!("layer-controls/{id}")).items_center()
        .children((show || state.locked).then(|| button(true, lock, if state.locked { tr!("Unlock") } else { tr!("Lock") })))
        .children((show || state.hidden).then(|| button(false, eye, if state.hidden { tr!("Show") } else { tr!("Hide") }))))
}

pub(super) fn reveal_row(ed: &mut Editor, id: &str, tx: &mut Tx) {
    if let Some(row) = ed.expand_to(id) {
        let offset = row.saturating_sub(3) as f32 * LAYER_ROW;
        if ed.agent_motion.reduced.get() {
            tx.scroll_to_instant("layers", 0.0, offset);
        } else {
            tx.scroll_to_glide("layers", 0.0, offset, ScrollGlide::new().pre_jump(false));
        }
    }
}

pub(crate) fn navigate(ed: &mut Editor, id: &str, tx: &mut Tx) {
    ed.reveal(id);
    reveal_row(ed, id, tx);
    ed.go_to_selection();
}

pub(crate) fn trail(t: &Theme, ed: &Editor, id: &str) -> Option<El> {
    let mut path = Vec::new();
    let mut current = ed.doc.nodes.get(id)?.parent_id();
    while let Some(parent) = current {
        if ed.page.as_deref() == Some(parent) { break; }
        path.push(parent.to_owned());
        current = ed.doc.nodes.get(parent).and_then(Node::parent_id);
    }
    if path.is_empty() { return None; }
    let mut line = row().key("layer-path").w_full().px(9.0).items_center().gap(1.0);
    let mut crumbs = path.iter().take(3).cloned().collect::<Vec<_>>();
    if path.len() > 3 && let Some(root) = path.last() { crumbs[2] = root.clone(); }
    for parent in crumbs.into_iter().rev() {
        let name = ed.doc.layer_name(&parent);
        let title = tr!("Select parent · {{0}}", name);
        line = line.child(row().key(format!("ancestor/{parent}")).h(22.0).min_w(0.0).px(4.0).radius(5.0)
            .items_center().hover(t.hover).focusable(true).label(title.clone()).help(title)
            .child(label(name, ty::XS, t.muted_fg).min_w(0.0).truncate())
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if let Some(ed) = s.editor_mut() { navigate(ed, &parent, tx); }
            }))
            .child(icon("chevron-right", 10.0, t.muted_fg));
    }
    Some(line)
}

pub(crate) fn restricted(t: &Theme, ed: &Editor, id: &str) -> Option<El> {
    let locked = ed.doc.locked_by(id);
    let hidden = ed.doc.hidden_by(id);
    let owner = hidden.or(locked)?.to_owned();
    let message = if hidden.is_some() { tr!("Hidden on the canvas and in exports") } else { tr!("Locked in Layers") };
    let description = if owner == id { message.to_owned() } else { format!("{} · {message}", ed.doc.layer_name(&owner)) };
    let toggle = if hidden.is_some() { tr!("Show layer") } else { tr!("Unlock layer") };
    let lock = hidden.is_none();
    Some(col().w_full().padding(12.0).gap(10.0)
        .child(label(description, ty::SM, t.muted_fg).wrap().w_full())
        .child(ghost(t, "selection/restore", toggle).on_press(move |s: &mut App| {
            s.with_editor(|e, db| e.toggle_layer_state(db, &owner, lock));
        })))
}

pub(crate) fn open_find(s: &mut App, tx: &mut Tx) {
    if let Some(e) = s.editor_mut() {
        e.left_open = true;
        e.set_left(LeftTab::Layers);
        e.prefer_layers = true;
        e.layer_find.get_or_insert_with(|| TextEdit::new(""));
        tx.focus("layer-search", false);
    }
}

pub(crate) fn find_next(ed: &mut Editor, previous: bool, tx: &mut Tx) {
    let results = ed.find_layers();
    if results.is_empty() { return; }
    let at = results.iter().position(|id| ed.selected.as_ref() == Some(id));
    let index = if previous { (at.unwrap_or(0) + results.len() - 1) % results.len() }
        else { at.map_or(0, |i| (i + 1) % results.len()) };
    navigate(ed, &results[index], tx);
    ed.prefer_layers = true;
}

pub(super) fn fold_button(t: &Theme, ed: &Editor) -> Option<El> {
    use crate::editor::LayerTree;
    let collapse = match ed.layer_tree {
        LayerTree::Flat => return None,
        LayerTree::Folded => false,
        LayerTree::Expanded => true,
    };
    let help = if collapse { tr!("Collapse all layers") } else { tr!("Expand all layers") };
    let arrow = |down| icon("chevron-down", 11., t.muted_fg)
        .rotate(if down { 0. } else { std::f32::consts::PI }).group_color(t.ink);
    Some(el().key("layers/fold").size(28., 28.).radius(7.).center().hover(t.hover)
        .hover_group_pointer().focusable(true).label(help).help(help)
        .child(col().items_center().child(arrow(collapse)).child(arrow(!collapse).mt(-4.)))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.with_editor(|e, db| {
                e.fold_page_layers(db, collapse);
                if let Some(id) = e.selected.clone() && !collapse { reveal_row(e, &id, tx); }
                else { tx.scroll_to_instant("layers", 0., 0.); }
            });
        }))
}

pub(super) fn find_bar(t: &Theme, ed: &Editor) -> Option<El> {
    let query = ed.layer_find.as_ref()?;
    let results = ed.find_layers();
    let position = results.iter().position(|id| ed.selected.as_ref() == Some(id)).map(|n| format!("{}/", n + 1)).unwrap_or_default();
    let count = format!("{position}{}", results.len());
    let input = field_input(t, text_input(query, ty::SM).key("layer-search").w_full().color(t.ink).single_line().autofocus()
        .label(tr!("Find layers on this page")).placeholder(tr!("Find layers"), t.muted_fg)
        .on_edit(|s: &mut App| s.editor_edit(|e| e.layer_find.as_mut()))
        .on_submit(|s: &mut App, tx: &mut Tx| {
            if let Some(ed) = s.editor_mut() { find_next(ed, tx.mods().shift, tx); }
        }), "layer-search");
    Some(row().key("layers/search").w_full().px(10.0).py(5.0).items_center().gap(4.0)
        .child(el().grow(1.0).min_w(0.0).child(input))
        .child(label(count, ty::MONO_XS, t.muted_fg))
        .child(icon_button(t, "layers/next", "arrow-down", tr!("Next match  ↵")).label(tr!("Next match")).on_press(|s: &mut App, tx: &mut Tx| {
            if let Some(e) = s.editor_mut() { find_next(e, false, tx); }
        }))
        .child(icon_button(t, "layers/close", "x", tr!("Close search  Esc")).label(tr!("Close search")).on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() { e.layer_find = None; e.prefer_layers = false; }
        })))
}
