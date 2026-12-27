//! Canvas controls stay in screen points, including on a zoomed-out board.
use rune::{Color, Cursor, El, Transition, Tx, el};
use sheet_model::frames::{DeviceFrame, DeviceKind};

use crate::editor::Editor;
use crate::icons::solid;
use crate::theme::{Theme, mo};
use crate::widgets::{Felt, Seg, segmented_commit};
use crate::App;

pub(super) const MODE_WIDTH: f32 = 134.;
pub(super) const BUTTON: f32 = 26.;

pub(super) fn outline(t: &Theme, ed: &Editor, id: &str, rect: [f32; 4], on: bool) -> El {
    let mut corners = [0.; 4];
    let mut bounds = rect;
    if let Some(device) = ed.doc.nodes.get(id).and_then(DeviceFrame::of) {
        let k = device.scale(rect[2].into(), rect[3].into()) as f32;
        if device.is_phone() { bounds = device.bounds(rect); }
        let pad = (rect[0] - bounds[0]) + 1.;
        let r = device.corner_radius * k + pad;
        corners = match device.kind {
            DeviceKind::Duo => [8. * k + pad, r, r, 8. * k + pad],
            DeviceKind::MacBookAir | DeviceKind::MacBookPro => [r, r, 0., 0.],
            _ => [r; 4],
        };
    }
    let [x, y, w, h] = bounds;
    el().key(format!("live/outline/{id}")).absolute(x - 1., y - 1.)
        .size(w + 2., h + 2.).corners(corners).continuous_corners().inert().a11y_hidden()
        .border(1., t.selection.alpha(if on { 1. } else { 0.45 }))
        .animated_changes().motion(rune::Spring::NONE)
        .transition(Transition::opacity()).transition_motion(mo::FADE_IN, rune::Anim::INSTANT)
}

pub(super) fn mode_switch(t: &Theme, ed: &Editor) -> Option<El> {
    if !ed.live_canvas && !ed.has_playable_frames() { return None; }
    let modes = [
        ("design", tr!("Design"), tr!("Select and edit layers")),
        ("live", tr!("Live"), tr!("Interact with frames on the canvas")),
    ].into_iter().map(|(id, name, help)| Seg {
        id: id.into(), icon: None, label: name.into(), help: Some(help.into()),
    }).collect();
    // Commit once on release so scrubbing back to Live can't reset a running frame.
    let switch = segmented_commit(t, "canvas/mode", modes, if ed.live_canvas { "live" } else { "design" },
        |s: &mut App, mode, tx| {
            tx.animated();
            s.with_editor(|ed, db| {
                if mode == "live" { ed.enter_live_canvas(db, tx); }
                else { ed.leave_live_canvas(); tx.blur(); }
            });
        }).label(tr!("Canvas mode"));
    Some(crate::theme::solid(t, el().key("canvas/modes").size(MODE_WIDTH, 32.).radius(11.).continuous_corners())
        .animated_changes().motion(rune::Spring::NONE)
        .transition(Transition::opacity().combined(Transition::offset(0., -3.)))
        .transition_motion(mo::ENTER, mo::FADE_OUT).child(switch))
}

/// Above the active frame, or just inside the viewport if the frame is partly offscreen.
pub(super) fn maximize(t: &Theme, ed: &Editor, id: &str) -> Option<El> {
    let [x, y, w, h] = ed.displayed_rect(id)?.map(|v| v * ed.zoom);
    let [_, _, vw, vh] = ed.viewport;
    let [px, py] = ed.pan;
    let outset = ed.doc.nodes.get(id).and_then(DeviceFrame::of)
        .map_or(0., |device| device.outsets(w.into(), h.into())[1] as f32);
    let right = (x + w + px).min(vw - 8.).max(BUTTON + 8.);
    let top = (y + py - outset - BUTTON - 6.).min(vh - BUTTON - 8.).max(8.);
    let active = ed.live_canvas;
    let button = el().key("canvas/maximize").size(BUTTON, BUTTON).center()
        .absolute(right - BUTTON - px, top - py)
        .label(tr!("Maximize frame")).help(tr!("Maximize frame"))
        .focusable(true).felt().cursor(Cursor::Pointer).hover_group_pointer()
        .animated_changes().motion(mo::HOVER).press_scale(mo::PRESS)
        .transition(Transition::opacity().combined(Transition::scale(0.9)).combined(Transition::offset(0., 3.)))
        .transition_motion(mo::ENTER, rune::Anim::INSTANT);
    let base = if t.dark { Color::WHITE } else { Color::BLACK };
    Some(crate::theme::solid(t, button.radius(8.).continuous_corners())
        .hover(t.float.mix(base, 0.045))
        .child(rune::icon(&solid::ARROWS_EXPAND, 15.).color(if active { t.ink } else { t.muted_fg }).group_color(t.ink))
        .on_press(|s: &mut App, tx: &mut Tx| s.toggle_play(tx)))
}
