use super::{App, Editor, Theme, field, ghost, glyph, icon, label, primary, selection_styles, solid_sheet, ty};
use rune::{Align, El, Side, col, el, row};
use sheet_css::cascade::{Declaration, Origin};

fn origin(ed: &Editor, d: &Declaration) -> String {
    let at = match &d.origin {
        Origin::Inline => tr!("Inline").to_owned(),
        Origin::Attribute => tr!("SVG attribute").to_owned(),
        Origin::Template { .. } => tr!("Component").to_owned(),
        Origin::Override { .. } => tr!("Instance override").to_owned(),
        Origin::Rule { selector, .. } => selector.clone(),
    };
    match &d.node {
        Some(id) if Some(id) != ed.style_target().as_ref() => tr!("Inherited from {{0}} · {{1}}", ed.doc.layer_name(id), at),
        _ => at,
    }
}

pub(super) fn inspect_button(t: &Theme, key: &'static str, property: &'static str, help: &str) -> El {
    glyph(t, key.into(), "sliders", false, help).help(help.to_owned()).on_press(move |s: &mut App| {
        if let Some(ed) = s.editor_mut() { ed.inspect_property(property, key); }
    })
}

pub(super) fn source_line(t: &Theme, ed: &Editor, key: &'static str, property: &'static str, prefix: &str) -> El {
    let source = ed.inspection.sources.get(property);
    let token = source.and_then(|s| s.variables.first());
    let detail = match (source, token) {
        (_, Some(v)) => v.property.clone(),
        (Some(s), _) => origin(ed, &s.declaration),
        _ => tr!("Default").into(),
    };
    let mut caption = if prefix.is_empty() { detail } else { format!("{prefix} · {detail}") };
    if token.is_some() && let Some(mode) = ed.selected.as_deref().and_then(|id| ed.active_mode(id)) {
        caption.push_str(&format!(" · {mode}"));
    }
    let help = source.map_or_else(|| tr!("Inspect {{0}}", property), |s| {
        let d = &s.declaration;
        format!("{} · {}: {}{}", origin(ed, d), d.property, d.value, if d.important { " !important" } else { "" })
    });
    let tint = if token.is_some() { t.component } else { t.muted_fg };
    row().key(key).w_full().h(20.0).px(4.0).gap(5.0).items_center().radius(5.0).hover(t.hover).focusable(true)
        .label(help.clone()).help(help)
        .child(icon(if token.is_some() { "link" } else { "info" }, 12.0, tint))
        .child(label(caption, ty::XS, tint).grow(1.0).min_w(0.0).truncate())
        .child(icon("chevron-right", 11.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            if let Some(ed) = s.editor_mut() { ed.inspect_property(property, key); }
        })
}

fn close(s: &mut App) {
    if let Some(ed) = s.editor_mut() { ed.property_editor = None; }
}

fn action(t: &Theme, key: &str, title: impl Into<String>, run: impl Fn(&mut App) + 'static) -> El {
    let title = title.into();
    row().key(key.to_owned()).w_full().h(26.0).px(7.0).radius(6.0).items_center().gap(6.0)
        .hover(t.hover).focusable(true).label(title.clone()).help(title.clone())
        .child(label(title, ty::SM, t.ink).grow(1.0).min_w(0.0).truncate())
        .child(icon("chevron-right", 12.0, t.muted_fg)).on_press(run)
}

pub(crate) fn property_editor(t: &Theme, ed: &Editor) -> Option<El> {
    let panel = ed.property_editor.as_ref()?;
    let property = panel.property.as_str();
    if panel.variables.is_some() { return selection_styles::binding_picker(t, ed); }
    let group = panel.group.as_ref();
    let source = ed.inspection.sources.get(property).filter(|_| group.is_none());
    let shared = panel.shared.as_ref();
    let current = shared.or_else(|| source.map(|s| &s.declaration));
    let mut body = solid_sheet(t, col().key("property-editor").w(300.0).padding(12.0).gap(8.0), 14.0)
        .role("dialog").label(tr!("Style source"))
        .child(label(if let Some(group) = group { crate::i18n::text(group.title) } else if shared.is_some() { tr!("Edit shared source") } else { tr!("Style source") }, ty::MEDIUM, t.ink));
    if let Some(group) = group {
        let current = group.variable.as_deref().or(group.value.as_deref()).unwrap_or(tr!("Mixed"));
        body = body.child(label(tr!("{{0}} uses · {{1}}", group.targets.len(), current), ty::SM, t.muted_fg).truncate());
    } else if let Some(d) = current {
        let raw = format!("{}: {}{}", d.property, d.value, if d.important { " !important" } else { "" });
        let at = origin(ed, d);
        body = body
            .child(label(at.clone(), ty::SM, t.muted_fg).truncate().help(at))
            .child(label(raw.clone(), ty::MONO_XS, t.ink).w_full().truncate().help(raw));
    } else {
        body = body.child(label(tr!("{{0}} · Default", property), ty::MONO_XS, t.muted_fg));
    }
    if shared.is_none() && property == "background-image" {
        body = body.child(label(tr!("This fill has image layers. Edit the authored CSS to keep the other layers intact."), ty::SM, t.muted_fg).w_full());
        body = body.child(action(t, "source/css", tr!("Show CSS"), |s| {
            close(s);
            if let Some(e) = s.editor_mut() { e.css_open = true; }
        }));
    } else {
        let title = if group.is_some() { tr!("Replace selected values").into() }
            else { shared.map_or_else(|| tr!("Override {{0}} here", property), |d| tr!("New value for {{0}}", d.property)) };
        body = body.child(label(title.clone(), ty::XS, t.muted_fg).truncate())
            .child(field(t, "source/value", &title, &panel.value, ty::MONO_SM,
                |s| s.editor_edit(|e| e.property_editor.as_mut().map(|p| &mut p.value))));
        if shared.is_none() && ed.bindable(property) {
            body = body.child(action(t, "source/bind", tr!("Bind variable"), |s| {
                if let Some(ed) = s.editor_mut() { ed.show_bindings(); }
            }));
        }
        if shared.is_none() && group.is_none() {
            if let Some(s) = source {
                let d = &s.declaration;
                if matches!(d.origin, Origin::Rule { .. } | Origin::Template { .. }) || d.node != ed.style_target() {
                    let d = d.clone();
                    body = body.child(action(t, "source/shared", tr!("Edit shared source"), move |app| {
                        if let Some(ed) = app.editor_mut() { ed.edit_shared(d.clone()); }
                    }));
                }
                for (i, variable) in s.variables.iter().enumerate() {
                    let variable = variable.clone();
                    let name = tr!("Edit {{0}} · {{1}}", variable.property, origin(ed, &variable));
                    body = body.child(action(t, &format!("source/token/{i}"), name, move |app| {
                        if let Some(ed) = app.editor_mut() { ed.edit_shared(variable.clone()); }
                    }));
                }
                if !s.variables.is_empty() {
                    let property = property.to_owned();
                    body = body.child(action(t, "source/detach", tr!("Detach variable here"), move |app| {
                        app.with_editor(|e, db| e.detach_variable(db, &property));
                    }));
                }
            }
            if ed.has_local(property) {
                let property = property.to_owned();
                body = body.child(action(t, "source/reset", tr!("Reset local style"), move |app| {
                    app.with_editor(|e, db| e.reset_local(db, &property));
                }));
            }
            if matches!(property, "display" | "background-color") {
                let flow = property == "display";
                body = body.child(action(t, "source/off", if flow { tr!("Switch to block layout") } else { tr!("Remove fill here") }, move |app| {
                    close(app);
                    app.with_editor(|e, db| {
                        if flow { e.set_style(db, "display", Some("block".into())); }
                        else { e.set_style(db, "background-color", Some("transparent".into())); }
                    });
                }));
            }
        }
        let review = panel.review.as_ref().filter(|p| p.value == panel.value.text.trim());
        if let Some(review) = review {
            let count = review.affected;
            let names = review.examples.join(", ");
            body = body
                .child(label(tr!("{{0}} {{1}} will change", count, if count == 1 { "layer" } else { "layers" }), ty::MEDIUM, t.ink).key("source/count"))
                .child(label(names.clone(), ty::XS, t.muted_fg).key("source/affected").truncate().help(names));
        } else if let Some(error) = &panel.error {
            body = body.child(label(crate::i18n::message(error), ty::SM, t.destructive).key("source/error").w_full());
        }
        let submit = if group.is_none() && shared.is_none() { tr!("Apply here") } else if review.is_none() { tr!("Preview impact") }
            else if group.is_some() { tr!("Apply to selection") } else { tr!("Apply shared edit") };
        body = body.child(row().key("source/actions").w_full().gap(6.0).items_center()
            .child(ghost(t, "source/cancel", tr!("Cancel")).on_press(close))
            .child(el().grow(1.0))
            .child(primary(t, "source/apply", submit).on_press(|s: &mut App| s.with_editor(|e, db| e.submit_property(db)))));
    }
    Some(body.focus_return(panel.anchor.clone()).anchored_fit(panel.anchor.clone(), Side::Left, Align::Start, 8.0).modal(true, close))
}
