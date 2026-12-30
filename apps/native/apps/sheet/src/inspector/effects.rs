//! The Effects menu and the expandable controls for each layer.
use super::*;
use sheet_css::effects::{self, Kind, Layer, PROPERTY};
use sheet_db::Db;

fn title(kind: Kind) -> &'static str {
    match kind {
        Kind::DropShadow => tr!("Drop shadow"),
        Kind::InnerShadow => tr!("Inner shadow"),
        Kind::OuterGlow => tr!("Outer glow"),
        Kind::InnerGlow => tr!("Inner glow"),
        Kind::Bevel => tr!("Bevel & emboss"),
        Kind::Overlay => tr!("Colour overlay"),
        Kind::Blur => tr!("Layer blur"),
        Kind::Backdrop => tr!("Background blur"),
        Kind::Noise => tr!("Noise"),
    }
}

pub(super) fn layers(ed: &Editor) -> &[Layer] {
    ed.target_style().and_then(|s| s.effects.as_deref()).map_or(&[], |fx| &fx.layers)
}

pub(crate) fn add(e: &mut Editor, db: &Db, kind: Kind) {
    let mut list = layers(e).to_vec();
    if list.len() >= effects::MAX_LAYERS { return; }
    list.push(Layer::new(kind));
    e.set_style(db, PROPERTY, Some(effects::css(&list)));
    e.effect_open = Some(list.len() - 1);
}

pub(crate) fn menu(s: &mut App) {
    let Some(ed) = s.editor() else { return };
    let target = ed.style_target();
    let enabled = layers(ed).len() < effects::MAX_LAYERS;
    let mut menu = Menu::new("effects/add", move |s, id, tx| {
        if let Some(kind) = Kind::ALL.into_iter().find(|k| k.name() == id) {
            s.with_editor(|e, db| {
                if e.style_target() != target { return; }
                add(e, db, kind);
                if let Some(i) = e.effect_open { tx.scroll_into_view_in("inspector", format!("effects/layer/{i}")); }
            });
        }
    });
    for kind in Kind::ALL {
        if matches!(kind, Kind::OuterGlow | Kind::Bevel | Kind::Blur | Kind::Noise) { menu = menu.separator(); }
        menu = menu.item(Item::new(kind.name(), title(kind)).enabled(enabled));
    }
    s.open_menu(menu);
}

fn edit(e: &mut Editor, db: &Db, index: usize, remove: bool) {
    let mut list = layers(e).to_vec();
    let Some(layer) = list.get_mut(index) else { return };
    if remove {
        list.remove(index);
        e.effect_open = None;
    } else {
        layer.hidden = !layer.hidden;
    }
    e.set_style(db, PROPERTY, (!list.is_empty()).then(|| effects::css(&list)));
}

pub(super) fn preview(e: &mut Editor, index: usize, change: impl FnOnce(&mut Layer)) {
    let mut list = layers(e).to_vec();
    let Some(layer) = list.get_mut(index) else { return };
    change(layer);
    e.preview_styles(BTreeMap::from([(PROPERTY.to_owned(), Some(effects::css(&list)))]));
}

fn settings(t: &Theme, i: usize, layer: Layer) -> El {
    let mut body = col().w_full().gap(6.);
    let ink = |highlight: bool, label_text: &str| {
        let c = if highlight { layer.highlight } else { layer.color };
        let paint = Paint::from_rgba(c);
        row().w_full().gap(7.).items_center()
            .child(label(label_text.to_owned(), ty::SM, t.muted_fg).grow(1.).min_w(0.).truncate())
            .child(swatch(t, format!("effect/{i}/colour/{highlight}"), paint.clone(), label_text, PaintTarget::Effect(i, highlight)))
            .child(label(paint.hex, ty::MONO_SM, t.ink))
            .child(label(format!("{}%", paint.alpha), ty::MONO_XS, t.muted_fg))
    };
    if layer.kind == Kind::Bevel {
        body = body.child(ink(true, tr!("Highlight"))).child(ink(false, tr!("Shadow")));
    } else if !matches!(layer.kind, Kind::Blur | Kind::Backdrop | Kind::Noise) {
        body = body.child(ink(false, tr!("Colour")));
    }
    let track = |id: &str, name: &str, unit: &str, (lo, hi): (f32, f32), field: fn(&mut Layer) -> &mut f32| {
        let mut snapshot = layer;
        let value = *field(&mut snapshot);
        let step = if id == "opacity" { 0.01 } else if layer.kind == Kind::Noise && id == "size" { 0.25 } else { 1. };
        let control = crate::widgets::slider_track(t, &format!("effect/{i}/{id}"), name, (value-lo)/(hi-lo), 20, move |s, v, phase, _| {
            let n = ((lo + v * (hi-lo)) / step).round() * step;
            s.with_editor(|e, db| match phase {
                Slide::Moving => preview(e, i, |l| *field(l) = n),
                Slide::Done { cancelled } => e.end_style_preview(db, cancelled, "Edit effect"),
            });
        });
        row().w_full().items_center().gap(6.)
            .child(label(name.to_owned(), ty::SM, t.muted_fg).w(49.).truncate().help(name.to_owned()))
            .child(el().grow(1.).min_w(0.).child(control))
            .child(label(if id == "opacity" { format!("{}%", (value * 100.).round()) } else { format!("{value}{unit}") }, ty::MONO_XS, t.ink).w(42.))
    };
    if matches!(layer.kind, Kind::DropShadow | Kind::InnerShadow) {
        body = body.child(track("x", "X", "px", (-100., 100.), |l| &mut l.x))
            .child(track("y", "Y", "px", (-100., 100.), |l| &mut l.y));
    }
    if !matches!(layer.kind, Kind::Overlay | Kind::Noise) {
        body = body.child(track("blur", tr!("Blur"), "px", (0., 100.), |l| &mut l.blur));
    }
    match layer.kind {
        Kind::DropShadow | Kind::InnerShadow | Kind::InnerGlow | Kind::OuterGlow =>
            body.child(track("spread", tr!("Spread"), "px", (-50., 50.), |l| &mut l.spread)),
        Kind::Bevel => body.child(track("size", tr!("Size"), "px", (0., 32.), |l| &mut l.size))
            .child(track("angle", tr!("Angle"), "°", (0., 360.), |l| &mut l.angle)),
        Kind::Noise => body.child(track("amount", tr!("Amount"), "%", (0., 100.), |l| &mut l.amount))
            .child(track("size", tr!("Size"), "px", (0.25, 8.), |l| &mut l.size)),
        Kind::Overlay => body.child(track("opacity", tr!("Opacity"), "", (0., 1.), |l| &mut l.color.a)),
        _ => body,
    }
}

pub(super) fn rows(t: &Theme, ed: &Editor) -> El {
    let mut rows = col().w_full().gap(6.);
    for (i, &layer) in layers(ed).iter().enumerate() {
        let open = ed.effect_open == Some(i);
        let mut group = col().key(format!("effects/layer/{i}")).w_full().gap(8.);
        let name = title(layer.kind);
        let toggle = row().key(format!("effect/{i}/settings")).h(28.).items_center().gap(5.).grow(1.).min_w(0.)
            .px(6.).radius(7.).hover(t.hover).felt().focusable(true).label(name)
            .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.muted_fg))
            .child(label(name, ty::SM, if layer.hidden { t.muted_fg } else { t.ink }).truncate().grow(1.))
            .on_press(move |s: &mut App| if let Some(e) = s.editor_mut() { e.effect_open = (!open).then_some(i); });
        group = group.child(row().w_full().items_center().gap(2.).child(toggle)
            .child(icon_button(t, &format!("effect/{i}/visible"), if layer.hidden { "eye-off" } else { "eye" },
                if layer.hidden { tr!("Show effect") } else { tr!("Hide effect") })
                .on_press(move |s: &mut App| s.with_editor(|e, db| edit(e, db, i, false))))
            .child(icon_button(t, &format!("effect/{i}/remove"), "minus", tr!("Remove effect"))
                .on_press(move |s: &mut App| s.with_editor(|e, db| edit(e, db, i, true)))));
        if open { group = group.child(settings(t, i, layer)); }
        rows = rows.child(group);
    }
    rows
}
