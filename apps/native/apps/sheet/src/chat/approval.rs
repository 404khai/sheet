//! ACP supplies both the action and the choices. Keep one-time decisions
//! separate from grants that persist, and never approve on a default key.
use super::{App, Chat};
use crate::icons::icon;
use crate::theme::{Theme, elevation, mo, ty};
use crate::widgets::{Felt, label};
use rune::{Color, El, ScrollSpec, Tx, col, el, row};
use serde_json::Value;
use sheet_acp::Permission;

fn swatch(value: &str) -> Option<Color> {
    value.strip_prefix('#')?;
    rune::color::hex(value)
}

fn field(t: &Theme, key: &str, v: &Value) -> El {
    let value = v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string());
    let name = match key {
        "fill" => tr!("Fill"),
        "outline" => tr!("Outline"),
        "command" => tr!("Command"),
        "path" | "filePath" => tr!("File"),
        _ => key,
    };
    let title = label(name.to_owned(), ty::SM, t.muted_fg);
    if value.len() > 28 || value.contains('\n') || matches!(key, "command" | "cmd" | "script") {
        return col()
            .gap(4.)
            .w_full()
            .py(5.)
            .child(title)
            .child(label(value, ty::MONO_SM, t.ink).wrap().w_full().selectable(true));
    }
    let lower = swatch(&value);
    row()
        .w_full()
        .min_h(28.)
        .items_center()
        .gap(7.)
        .child(title.grow(1.).min_w(0.).truncate().help_when_truncated(name.to_owned()))
        .children(
            lower.map(|color| el().size(15., 15.).radius(5.).continuous_corners().fill(color).border(0.7, t.edge)),
        )
        .child(label(value, ty::MONO_SM, t.ink).shrink().min_w(0.).wrap().selectable(true))
}

fn answer(t: &Theme, p: &Permission, i: Option<usize>, primary: bool) -> El {
    let (option, name) = i
        .map(|i| (Some(p.options[i].id.clone()), p.options[i].name.clone()))
        .unwrap_or_else(|| (None, tr!("Cancel").to_owned()));
    let request = p.id.clone();
    let ink = if primary { t.accent_fg } else { t.ink };
    let mut button = row()
        .key(format!("chat/permission/{}", i.unwrap_or(usize::MAX)))
        .focusable(true)
        .label(name.clone())
        .min_h(32.)
        .min_w(0.)
        .grow(1.)
        .px(10.)
        .py(6.)
        .items_center()
        .justify_center()
        .gap(5.)
        .radius(10.)
        .continuous_corners()
        .felt()
        .press_scale(0.96)
        .motion(mo::HOVER);
    if primary {
        button = button.fill(t.accent_fill).hover_brightness(1.05).child(icon("check", 13., ink));
    } else {
        button = button.fill(t.field).hover(t.secondary);
    }
    button.child(label(name, ty::MEDIUM, ink).shrink().min_w(0.).wrap()).on_press(move |s: &mut App, tx: &mut Tx| {
        if let Some(ed) = s.editor_mut()
            && ed.chat.permissions.front().is_some_and(|p| p.id == request)
        {
            ed.chat.answer(option.clone());
            crate::widgets::tick(tx);
        }
    })
}

pub(super) fn card(t: &Theme, c: &Chat) -> Option<El> {
    let p = c.permissions.front()?;
    static SHIELD: rune::Icon = rune::Icon::svg(
        "chat/shield",
        r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2.5c2.4 1.7 5.1 2.8 8 3.2v5.6c0 5.4-3.5 8.3-8 10.2-4.5-1.9-8-4.8-8-10.2V5.7c2.9-.4 5.6-1.5 8-3.2Z"/><path d="m8.6 11.6 2.2 2.3 4.7-5"/></svg>"#,
    );
    let warm = Color::srgb(if t.dark { 0xf6be68 } else { 0x965300 });
    let mut header = row()
        .w_full()
        .items_center()
        .gap(7.)
        .child(
            el().size(24., 24.).radius(8.).fill(warm.alpha(0.12)).center().child(rune::icon(&SHIELD, 16.).color(warm)),
        )
        .child(label(tr!("Approval needed"), ty::MEDIUM, t.ink).min_w(0.).grow(1.).truncate());
    if !p.detail.is_empty() {
        header = header.child(
            row()
                .key("chat/inspect-request")
                .h(25.)
                .gap(3.)
                .px(5.)
                .items_center()
                .focusable(true)
                .radius(7.)
                .hover(t.hover)
                .label(tr!("Details"))
                .checked(c.inspect_request)
                .child(label(tr!("Details"), ty::XS, t.muted_fg))
                .child(icon(if c.inspect_request { "chevron-down" } else { "chevron-right" }, 11., t.muted_fg))
                .on_press(|s: &mut App| {
                    if let Some(ed) = s.editor_mut() {
                        ed.chat.inspect_request = !ed.chat.inspect_request;
                    }
                }),
        );
    }
    let mut card = col()
        .key(format!("chat/permit/{}", p.id))
        .w_full()
        .padding(13.)
        .gap(11.)
        .radius(17.)
        .continuous_corners()
        .fill(t.float)
        .border(0.7, t.edge)
        .box_shadow(elevation(t)[1])
        .child(header)
        .child(label(p.title.clone(), super::panel::BODY, t.ink).wrap().w_full().selectable(true));
    if !p.detail.is_empty() {
        let mut box_ = col()
            .key("chat/input-detail")
            .w_full()
            .max_h(168.)
            .scroll(ScrollSpec::default())
            .px(10.)
            .py(6.)
            .radius(10.)
            .fill(t.field)
            .gap(2.);
        let fields = serde_json::from_str::<Value>(&p.detail).ok();
        if !c.inspect_request
            && let Some(map) = fields.as_ref().and_then(Value::as_object)
            && !map.is_empty()
            && map.len() <= 8
            && map.values().all(|v| !v.is_object() && !v.is_array())
        {
            for (key, value) in map {
                box_ = box_.child(field(t, key, value));
            }
        } else if !c.inspect_request
            && let Some(map) = fields.as_ref().and_then(Value::as_object)
            && let Some((key, value)) = map
                .iter()
                .find(|(k, _)| matches!(k.as_str(), "command" | "cmd" | "script" | "path" | "filePath" | "designId"))
        {
            box_ = box_
                .child(field(t, key, value))
                .child(label(tr!("View the full request in Details"), ty::XS, t.muted_fg).wrap().w_full());
        } else {
            box_ = box_.child(label(p.detail.clone(), ty::MONO_XS, t.ink).wrap().w_full().selectable(true));
        }
        card = card.child(box_);
    }
    let mut actions = row().w_full().gap(7.).items_center();
    let mut others = Vec::new();
    let mut once = None;
    let mut deny = None;
    for (i, opt) in p.options.iter().enumerate() {
        match opt.kind.as_str() {
            "allow_once" if once.is_none() => once = Some(i),
            "reject_once" if deny.is_none() => deny = Some(i),
            _ => others.push(i),
        }
    }
    actions = actions.child(answer(t, p, deny, false));
    if let Some(i) = once {
        actions = actions.child(answer(t, p, Some(i), true));
    }
    card = card.child(actions);
    for i in others {
        card = card.child(answer(t, p, Some(i), false).w_full());
    }
    Some(super::panel::arrive(card))
}
