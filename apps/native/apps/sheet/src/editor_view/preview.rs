//! Canvas controls stay in screen points, including on a zoomed-out board.
use rune::{Color, Cursor, El, Icon, Transition, Tx, el};

use crate::editor::Editor;
use crate::theme::{Theme, mo};
use crate::widgets::{Felt, Seg, segmented_commit};
use crate::App;

pub(super) const MODE_WIDTH: f32 = 134.;
pub(super) const BUTTON: f32 = 26.;

static EXPAND: Icon = Icon::svg("canvas/expand", r#"<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M8.8 2.5h4.7v4.7m0-4.7-4.7 4.7M7.2 13.5H2.5V8.8m0 4.7 4.7-4.7"/></svg>"#);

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
    let outset = ed.doc.nodes.get(id).and_then(sheet_model::frames::DeviceFrame::of)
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
        .transition_motion(mo::ENTER, mo::FADE_OUT);
    let base = if t.dark { Color::WHITE } else { Color::BLACK };
    Some(crate::theme::solid(t, button.radius(8.).continuous_corners())
        .hover(t.float.mix(base, 0.045))
        .child(rune::icon(&EXPAND, 14.).color(if active { t.ink } else { t.muted_fg }).group_color(t.ink))
        .on_press(|s: &mut App, tx: &mut Tx| s.toggle_play(tx)))
}
