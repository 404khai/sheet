//! Edit the component's CSS size rules without leaving the canvas.
use super::{App, Editor, Item, Menu, Theme, dropdown, ghost, icon, icon_button, inline_field, label, primary, ty};
use crate::component_props::Bound;
use crate::component_props::responsive::{Action, Edit, Rule, Test};
use rune::{El, col, el, row};

fn condition(test: Test) -> &'static str {
    match test {
        Test::MaxWidth => tr!("Width ≤"),
        Test::MinWidth => tr!("Width ≥"),
        Test::MaxHeight => tr!("Height ≤"),
        Test::MinHeight => tr!("Height ≥"),
    }
}

fn action_name(action: Action) -> &'static str {
    match action {
        Action::Hide => tr!("Hide"),
        Action::Row => tr!("Row"),
        Action::Column => tr!("Column"),
    }
}

fn target_name(ed: &Editor, b: &Bound, id: &str) -> String {
    if id == b.instance.root_id { tr!("Component layout").into() } else { ed.doc.layer_name(id) }
}

pub(super) fn controls(t: &Theme, ed: &Editor, b: &Bound) -> Option<El> {
    if b.component.stylesheet_id.is_none() || b.instance.bindings.len() < 2 { return None }
    let rules = ed.size_rules(b);
    if rules.is_empty() && ed.size_targets(b).is_empty() { return None }
    let size = ed.size_box(b);
    let active = |rule: &Rule| size.is_some_and(|s| rule.test.matches(rule.px, s));
    let count = rules.iter().filter(|r| active(r)).count();
    let open = ed.size_rules_open;
    let title = tr!("Responsive layout");
    let head = row().key("size-rules/toggle").grow(1.0).min_w(0.0).h(28.0).gap(6.0).items_center().radius(6.0)
        .hover(t.hover).focusable(true).label(title).help(tr!("Change the layout as each instance resizes"))
        .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11.0, t.muted_fg))
        .child(label(title, ty::SM, t.ink).grow(1.0).min_w(0.0).truncate())
        .children((!rules.is_empty()).then(|| label(tr!("{{0}} of {{1}} active", count, rules.len()), ty::XS, t.component).truncate()))
        .on_press(move |s: &mut App| {
            if let Some(ed) = s.editor_mut() {
                ed.size_rules_open = !open;
                ed.size_rule_edit = None;
            }
        });
    let plus = icon_button(t, "size-rules/add", "plus", tr!("Add size rule")).label(tr!("Add size rule")).on_press(|s: &mut App| {
        if let Some(ed) = s.editor_mut() { ed.start_size_rule(None); }
    });
    let mut list = col().key("size-rules").w_full().gap(4.0)
        .child(row().w_full().items_center().child(head).children(ed.size_rule_edit.is_none().then_some(plus)));
    if !open { return Some(list); }
    if let Some((w, h)) = size {
        list = list.child(label(tr!("Content box · {{0}} × {{1}} px", w.round(), h.round()), ty::XS, t.muted_fg).key("size-rules/size"));
    }
    if let Some(edit) = &ed.size_rule_edit {
        return Some(list.child(form(t, ed, b, edit)));
    }
    if rules.is_empty() {
        list = list.child(label(tr!("Add a rule to rearrange or hide layers at a chosen width or height."), ty::SM, t.muted_fg).wrap().w_full());
    }
    for rule in rules {
        let on = active(&rule);
        let id = rule.id.clone();
        let size_label = format!("{} {} px", condition(rule.test), rule.px);
        let target = target_name(ed, b, &rule.target);
        let action = action_name(rule.action);
        let help = tr!("{{0}} · {{1}} · {{2}}", size_label, target, action);
        let glyph = match rule.action { Action::Hide => "eye-off", Action::Row => "arrow-right", Action::Column => "arrow-down" };
        let trigger = row().key(format!("size-rules/edit/{id}")).min_w(0.0).grow(1.0).items_center().gap(7.0)
            .h(37.0).px(6.0).radius(6.0).focusable(true).hover(t.hover)
            .fill(if on { t.component.alpha(0.07) } else { t.field }).label(help.clone()).help(help)
            .child(el().size(6.0, 6.0).radius(3.0).fill(if on { t.component } else { t.edge }))
            .child(col().grow(1.0).min_w(0.0).gap(1.0)
                .child(label(size_label, ty::MONO_XS, if on { t.component } else { t.muted_fg }).truncate())
                .child(label(format!("{target} · {action}"), ty::SM, t.ink).truncate().w_full()))
            .child(icon(glyph, 13.0, if on { t.component } else { t.muted_fg }))
            .on_press(move |s: &mut App| {
                if let Some(ed) = s.editor_mut() { ed.start_size_rule(Some(&rule)); }
            });
        let remove = icon_button(t, &format!("size-rules/remove/{id}"), "minus", tr!("Remove size rule"))
            .on_press(move |s: &mut App| s.with_editor(|ed, db| ed.remove_size_rule(db, &id)));
        list = list.child(row().w_full().gap(3.0).items_center().child(trigger).child(remove));
    }
    Some(list)
}

fn form(t: &Theme, ed: &Editor, b: &Bound, edit: &Edit) -> El {
    let root = b.instance.root_id.clone();
    let layout = root == edit.target;
    let chosen = edit.target.clone();
    let layer = target_name(ed, b, &chosen);
    let target = if edit.rule.is_some() {
        label(layer, ty::MEDIUM, t.ink).truncate().w_full()
    } else {
        dropdown(t, "size-rules/target", layer, tr!("Choose a layer to change"), move |s| {
            let Some(ed) = s.editor() else { return };
            let Some(b) = ed.bound_selection() else { return };
            let root = root.clone();
            let mut menu = Menu::new("size-rules/target", move |app, picked, _| {
                if let Some(edit) = app.editor_mut().and_then(|e| e.size_rule_edit.as_mut()) {
                    edit.target = picked.to_owned();
                    edit.action = if picked == root { Action::Row } else { Action::Hide };
                }
            });
            for id in ed.size_targets(&b) {
                menu = menu.item(Item::new(&id, target_name(ed, &b, &id)).checked(id == chosen));
            }
            s.open_menu(menu);
        })
    };
    let test = edit.test;
    let when = dropdown(t, "size-rules/test", condition(test).into(), tr!("Choose a size condition"), move |s| {
        let mut menu = Menu::new("size-rules/test", |app, picked, _| {
            if let Some(next) = Test::ALL.into_iter().find(|t| t.css() == picked)
                && let Some(ed) = app.editor_mut()
            {
                let size = ed.bound_selection().and_then(|b| ed.size_box(&b));
                if let Some(edit) = &mut ed.size_rule_edit {
                    if edit.rule.is_none() && next.height() != edit.test.height() && let Some((w, h)) = size {
                        edit.threshold = rune::TextEdit::new((if next.height() { h } else { w }).round().max(1.).to_string());
                    }
                    edit.test = next;
                }
            }
        });
        for opt in Test::ALL {
            menu = menu.item(Item::new(opt.css(), condition(opt)).checked(opt == test));
        }
        s.open_menu(menu);
    });
    let px = inline_field(t, "size-rules/px", &edit.threshold, true, "px", |ed| Some(&mut ed.size_rule_edit.as_mut()?.threshold),
        |s, _| s.with_editor(|ed, db| ed.save_size_rule(db)));
    let chosen = edit.action;
    let action = dropdown(t, "size-rules/action", action_name(chosen).into(), tr!("Choose what changes"), move |s| {
        let mut menu = Menu::new("size-rules/action", |app, picked, _| {
            if let Some(edit) = app.editor_mut().and_then(|e| e.size_rule_edit.as_mut())
                && let Some(next) = Action::ALL.into_iter().find(|a| a.id() == picked)
            {
                edit.action = next;
            }
        });
        for opt in Action::ALL {
            if layout && opt == Action::Hide { continue }
            menu = menu.item(Item::new(opt.id(), action_name(opt)).checked(opt == chosen));
        }
        s.open_menu(menu);
    });
    col().key("size-rules/form").w_full().gap(6.0).py(4.0)
        .child(target)
        .child(row().w_full().items_center().gap(5.0)
            .child(col().grow(1.0).min_w(0.0).child(when))
            .child(col().w(67.0).child(px))
            .child(label("px", ty::XS, t.muted_fg)))
        .child(action)
        .child(label(tr!("Applies to all instances of this component."), ty::XS, t.muted_fg).wrap().w_full())
        .children(edit.error.as_ref().map(|message| label(message.clone(), ty::XS, t.destructive).wrap().w_full()))
        .child(row().w_full().items_center().gap(6.0).child(el().grow(1.0))
            .child(ghost(t, "size-rules/cancel", tr!("Cancel")).on_press(|s: &mut App| {
                if let Some(ed) = s.editor_mut() { ed.size_rule_edit = None; }
            }))
            .child(primary(t, "size-rules/save", tr!("Save")).on_press(|s: &mut App| s.with_editor(|ed, db| ed.save_size_rule(db)))))
}
