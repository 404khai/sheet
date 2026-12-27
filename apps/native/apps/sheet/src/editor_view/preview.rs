//! Canvas controls stay in screen points, including on a zoomed-out board.
use rune::{Anim, Color, Cursor, Drag, El, Phase, Transition, Tx, el, row};
use sheet_model::frames::{DeviceFrame, DeviceKind};

use crate::editor::Editor;
use crate::icons::solid;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, label, tick};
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

fn choose_mode(s: &mut App, live: bool, tx: &mut Tx) {
    tx.animated();
    s.with_editor(|ed, db| {
        if live { ed.enter_live_canvas(db, tx); }
        else { ed.leave_live_canvas(); tx.blur(); }
    });
}

pub(super) fn mode_switch(t: &Theme, ed: &Editor) -> Option<El> {
    if !ed.live_canvas && !ed.has_playable_frames() { return None; }
    const PAD: f32 = 3.;
    const WIDTH: f32 = MODE_WIDTH / 2. - PAD;
    let pos = ed.mode_drag.unwrap_or(if ed.live_canvas { 1. } else { 0. });
    let moving = ed.mode_drag.is_some();
    let motion = if moving || ed.agent_motion.reduced.get() { Anim::INSTANT } else { Anim::new(super::sidebars::SWITCH) };
    let track = row().key("canvas/mode").role("tablist").label(tr!("Canvas mode"))
        .size(MODE_WIDTH, 32.).padding(PAD).radius(11.).continuous_corners()
        .animated_changes().motion(rune::Spring::NONE)
        .transition(Transition::opacity().combined(Transition::offset(0., -3.)))
        .transition_motion(mo::ENTER, Anim::INSTANT);
    let thumb = el().key("canvas/mode/pill").absolute(PAD + pos * WIDTH, PAD).size(WIDTH, 26.)
        .radius(8.).continuous_corners().inert().a11y_hidden().frame_motion(motion)
        .fill(if t.dark { t.float.mix(Color::WHITE, 0.15) } else { Color::WHITE })
        .box_shadow(rune::Shadow { x: 0., y: 1., blur: 3., spread: 0., color: Color::BLACK.alpha(0.13), inset: false })
        .border(0.5, t.edge);
    let mut track = crate::theme::solid(t, track).fill(t.float.mix(t.ink, 0.055)).child(thumb);
    for (live, key, name, help) in [
        (false, "canvas/mode/design", tr!("Design"), tr!("Select and edit layers")),
        (true, "canvas/mode/live", tr!("Live"), tr!("Interact with frames on the canvas")),
    ] {
        let on = ed.live_canvas == live;
        let ink = t.muted_fg.mix(t.ink, if live { pos } else { 1. - pos });
        track = track.child(el().key(key).size(WIDTH, 26.).radius(8.).center().cursor(Cursor::Pointer)
            .role("tab").a11y_selected(on).label(name).help(help).focusable(true).felt()
            .child(label(name, ty::SM, ink).motion(mo::HOVER))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if !on && tx.press_point().is_none() { choose_mode(s, live, tx); }
            })
            // Move only the thumb during a drag. A cancelled gesture or a trip
            // across the midpoint and back must not discard the live session.
            .on_drag(move |s: &mut App, drag: &mut Drag, tx: &mut Tx| {
                let Some(ed) = s.editor_mut() else { return };
                let pos = ((if live { 1. } else { 0. }) + drag.dx / WIDTH).clamp(0., 1.);
                match drag.phase {
                    Phase::Down => {}
                    Phase::Move => {
                        if drag.dx.abs() < 2. && ed.mode_drag.is_none() { return; }
                        if ed.mode_drag.map_or(ed.live_canvas, |v| v >= 0.5) != (pos >= 0.5) { tick(tx); }
                        ed.mode_drag = Some(pos);
                    }
                    Phase::Up => {
                        ed.mode_drag = None;
                        tx.animated();
                        if !drag.cancelled() && ed.live_canvas != (pos >= 0.5) {
                            choose_mode(s, pos >= 0.5, tx);
                        }
                    }
                }
            }));
    }
    Some(track)
}

/// Above the active frame, or just inside the viewport if the frame is partly offscreen.
pub(super) fn maximize(t: &Theme, ed: &Editor, id: &str) -> Option<El> {
    let [x, y, w, h] = ed.displayed_rect(id)?.map(|v| v * ed.zoom);
    let [_, _, vw, vh] = ed.viewport;
    let [px, py] = ed.pan;
    let outset = ed.doc.nodes.get(id).and_then(DeviceFrame::of)
        .map_or(0., |device| device.outsets(w.into(), h.into())[1] as f32);
    if vw > 0. && vh > 0. && (x + w + px <= 0. || x + px >= vw || y + h + py <= 0. || y + py >= vh) {
        return None;
    }
    let left = if ed.rulers { super::RULER_SIDE } else { 0. };
    let ruler = if ed.rulers { super::RULER } else { 0. };
    let right = (x + w + px).min(vw - 8.).max(left + BUTTON + 8.);
    // When the frame top is cropped, dock below the controls sharing this
    // corner. The Mac zoom strip can push the switch onto a second row.
    #[cfg(target_os = "macos")]
    let (tools, bottom) = {
        let agents = crate::agent_motion::badges_width(ed);
        (MODE_WIDTH + 210. + agents, if vw < MODE_WIDTH + 350. + agents { 86. } else { 46. })
    };
    #[cfg(not(target_os = "macos"))]
    let (tools, bottom) = (MODE_WIDTH + 24., 54.);
    let min_y = ruler + if right > vw - tools { bottom } else { 8. };
    let top = (y + py - outset - BUTTON - 6.).min(vh - BUTTON - 8.).max(min_y);
    let active = ed.live_canvas;
    let button = el().key("canvas/maximize").size(BUTTON, BUTTON).center()
        .absolute(right - BUTTON - px, top - py)
        .label(tr!("Maximize frame")).help(tr!("Maximize frame"))
        .focusable(true).felt().cursor(Cursor::Pointer).hover_group_pointer()
        .animated_changes().motion(mo::HOVER).frame_motion(Anim::INSTANT).press_scale(mo::PRESS)
        .transition(Transition::opacity().combined(Transition::scale(0.9)).combined(Transition::offset(0., 3.)))
        .transition_motion(mo::ENTER, rune::Anim::INSTANT);
    let base = if t.dark { Color::WHITE } else { Color::BLACK };
    Some(crate::theme::solid(t, button.radius(8.).continuous_corners())
        .hover(t.float.mix(base, 0.045))
        .child(rune::icon(&solid::ARROWS_EXPAND, 15.).color(if active { t.ink } else { t.muted_fg }).group_color(t.ink))
        .on_press(|s: &mut App, tx: &mut Tx| s.toggle_play(tx)))
}
