//! Additional motion tracks and the layers that own them.

use super::{App, Editor, El, Felt, Motion, Theme, Tx, col, icon, label, row, ty};
use crate::motion::{self, Effect};
use rune::ScrollSpec;
use sheet_css::cascade::{InputSet, LiveInput};
use sheet_model::interactions::{Action, Transition, Trigger};

fn input_name(input: LiveInput) -> &'static str {
    match input {
        LiveInput::Hover => tr!("On hover"),
        LiveInput::Active => tr!("On press"),
        LiveInput::Focus => tr!("On focus"),
        LiveInput::FocusVisible => tr!("Keyboard focus"),
        LiveInput::FocusWithin => tr!("Focus within"),
    }
}

fn input_names(inputs: InputSet) -> String {
    if inputs.iter().eq([LiveInput::Hover, LiveInput::Active]) {
        return tr!("Hover + press").into();
    }
    inputs.iter().map(input_name).collect::<Vec<_>>().join(" + ")
}

fn trigger_name(trigger: &Trigger) -> String {
    match trigger {
        Trigger::Click => tr!("On click"),
        Trigger::HoverIn => tr!("On hover"),
        Trigger::HoverOut => tr!("On hover out"),
        Trigger::Press => tr!("On press"),
        Trigger::Release => tr!("On release"),
        Trigger::Focus => tr!("On focus"),
        Trigger::Blur => tr!("On blur"),
        Trigger::KeyDown { key } => return key.clone(),
        Trigger::AfterDelay { ms } => return tr!("After {{0}}ms", ms),
        Trigger::ScrollInto => tr!("On scroll into view"),
    }.into()
}

fn track(t: &Theme, ed: &Editor, kind: Motion, i: usize) -> El {
    let Some(item) = ed.related_motion.tracks(kind).get(i) else { return rune::el() };
    let child = ed.style_target().as_ref() != Some(&item.owner);
    let (trigger, detail, time) = match &item.effect {
        Effect::Spin => (String::new(), format!("Three.js · {}", tr!("Automatic rotation")), String::new()),
        Effect::Css(layer, state) => {
            let name = match kind {
                Motion::Transition => motion::title_of(&motion::PROPERTIES, &layer.parts[0], tr!("All")),
                Motion::Animation => layer.parts[0].clone(),
            };
            let easing = motion::title_of(&motion::EASINGS_MENU, &layer.parts[2], tr!("Ease"));
            let duration = &layer.parts[1];
            let time = match crate::playback::seconds(duration) {
                Some(seconds) if seconds >= 1. => format!("{seconds}s"),
                Some(_) => format!("{}ms", motion::as_ms(duration)),
                None => duration.clone(),
            };
            let mut detail = format!("{name} · {easing}");
            if kind == Motion::Animation && layer.parts[3].eq_ignore_ascii_case("infinite") {
                detail.push_str(" · ");
                detail.push_str(tr!("Forever"));
            }
            let trigger = state.map(input_names).unwrap_or_default();
            (trigger, detail, time)
        }
        Effect::Interaction(interaction) => {
            let effect = match &interaction.action {
                Action::Navigate { transition, frame } => {
                    let name = match transition {
                        Transition::Dissolve => tr!("Dissolve"),
                        Transition::Slide => tr!("Slide"),
                        Transition::Push => tr!("Push"),
                        Transition::Instant => return rune::el(),
                    };
                    format!("{name} → {}", ed.doc.layer_name(frame))
                }
                Action::PlayAnimation { name, .. } => name.clone(),
                _ => return rune::el(),
            };
            (trigger_name(&interaction.trigger), effect, String::new())
        }
    };
    let title = if !child && !trigger.is_empty() {
        trigger.clone()
    } else {
        let name = ed.doc.layer_name(&item.owner);
        ed.doc.element(&item.owner).filter(|e| e.tag == name)
            .and_then(|e| e.attributes.get("aria-label").cloned().or_else(|| {
                crate::editor_view::spoken_text(ed, ed.index.children(&item.owner))
            })).unwrap_or(name)
    };
    let detail = if child && !trigger.is_empty() { format!("{trigger} · {detail}") } else { detail };
    let key = format!("motion/{}/related/{i}", kind.property());
    let mut line = row().key(key).w_full().h(44.).px(9.).gap(6.).items_center().radius(8.).fill(t.field)
        .label(format!("{title} · {detail} {time}").trim_end().to_owned())
        .child(col().grow(1.).min_w(0.).gap(2.)
            .child(label(&title, ty::MEDIUM, t.ink).truncate().help_when_truncated(&title))
            .child(label(&detail, ty::XS, t.muted_fg).truncate().help_when_truncated(&detail)));
    if !time.is_empty() {
        line = line.child(label(time, ty::MONO_XS, t.muted_fg).max_w(70.).truncate());
    }
    if !child { return line; }
    let id = item.owner.clone();
    line.focusable(true).role("button").felt().hover(t.hover).help(tr!("Select the layer that owns this value."))
        .child(icon("chevron-right", 12., t.muted_fg))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(ed) = s.editor_mut() && ed.doc.nodes.contains_key(&id) {
                crate::editor_view::navigation::navigate(ed, &id, tx);
                tx.scroll_into_view_in("inspector", "selection/motion");
            }
        })
}

pub(super) fn view(t: &Theme, ed: &Editor, kind: Motion) -> Option<El> {
    let tracks = ed.related_motion.tracks(kind);
    if tracks.is_empty() { return None; }
    let list = col().key(format!("motion/{}/related", kind.property())).w_full();
    if tracks.len() <= 4 {
        return Some(list.gap(4.).children((0..tracks.len()).map(|i| track(t, ed, kind, i))));
    }
    let rows = col().w_full().growth(rune::GrowthSpec::default()).virtual_rows(
        tracks.len(), 48.,
        move |_: &App, i| std::borrow::Cow::Owned(format!("motion/{}/row/{i}", kind.property())),
        move |s: &App, i| match s.editor() {
            Some(ed) => col().w_full().pb(4.).child(track(&s.view_theme.get(), ed, kind, i)),
            None => rune::el(),
        },
    ).virtual_rows_version((ed.version, &ed.selected));
    Some(list.h(188.).scroll(ScrollSpec::default()).scroll_edge_fade(6.).child(rows))
}
