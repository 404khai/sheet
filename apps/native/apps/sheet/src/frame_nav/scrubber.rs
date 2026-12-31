//! The bottom-left corner: Fit, a tick per frame between two arrows, and the frame count.

use std::time::Duration;

use rune::{El, TextStyle, Tx, WheelEvent, el, row};

use super::geometry::{HEIGHT, PREVIEW_GAP, Scrubber};
use super::index::FrameIndex;
use super::{Canvas, Dock, Filter, Hold, LINGER, Popover, preview, spoken, visit, visit_overview};
use crate::App;
use crate::editor::Editor;
use crate::icons::icon;
use crate::settings::Prefs;
use crate::shortcuts::Command;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, label};

pub(super) const COUNT: &str = "nav/count";
const DIGITS: TextStyle = TextStyle { weight: 500., ..ty::SM };
const BUTTON: f32 = 30.;

/// Shares the bottom of the canvas out, and notes what it leaves for a frame to be shown in.
pub(crate) fn dock(ed: &Editor, canvas: &Canvas) -> Dock {
    let index = ed.frame_index();
    let shown = if ed.presenting() { 0 } else { index.len() };
    let current = ed.current_frame().and_then(|id| index.position(&id));
    let dock = canvas.dock(shown, [false, true].map(|compact| count_width(count_text(current, shown, compact), compact)));
    // Rows above the toolbar span the canvas; the floating inspector covers its right side.
    ed.nav.covered.set([canvas.floating.map_or(0., |w| w + 10.), dock.covered()]);
    dock
}

/// The current frame's number, and what follows it. The whole page counts its frames.
fn count_text(current: Option<usize>, total: usize, compact: bool) -> (Option<String>, String) {
    match current {
        Some(i) => (Some((i + 1).to_string()), format!("/ {total}")),
        None if compact => (Some("–".to_owned()), format!("/ {total}")),
        None => (Some(total.to_string()), String::new()),
    }
}

fn count_width((number, total): (Option<String>, String), compact: bool) -> f32 {
    let measure = |text: &str| rune::text::measure(text, &[], DIGITS.features("'tnum' 1"), None).0.ceil();
    let text = number.map_or(0., |n| measure(&n)) + if total.is_empty() { 0. } else { 3. + measure(&total) };
    (2. * count_pad(compact) + 13. + 1. + 4. + text).max(46.)
}

const fn count_pad(compact: bool) -> f32 { if compact { 5. } else { 7. } }

/// The scrubber with its preview above it. The preview hangs off the same element, so the
/// pointer can cross from one to the other without leaving.
pub(crate) fn corner(t: &Theme, s: &App, ed: &Editor, canvas: &Canvas, place: &Scrubber) -> El {
    let index = ed.frame_index();
    let agents = ed.agent_frames(sheet_db::now_ms());
    let covered = s.menu.is_some() || ed.nav.popover_open() || ed.frame_picker.is_some();
    let peek = ed.nav.peek.as_deref().filter(|_| !covered).and_then(|id| index.get(id));
    let corner = el().key("nav").pin(Some(place.x), None, None, Some(place.bottom)).size(place.width, HEIGHT)
        .child(scrubber(t, ed, &s.prefs, &index, &agents, place, covered || peek.is_some()));
    corner.children(peek.map(|(i, frame)| {
        let size = canvas.preview(place, ed.nav.rasters);
        preview::hung(t, ed, &index, i, frame, agents.contains(&frame.id), size, place.width)
            .pin(Some(0.), None, None, Some(HEIGHT + PREVIEW_GAP - preview::BRIDGE))
    }))
}

fn scrubber(t: &Theme, ed: &Editor, prefs: &Prefs, index: &FrameIndex, agents: &[String], place: &Scrubber, quiet: bool) -> El {
    let current = ed.current_frame().and_then(|id| index.position(&id));
    let overview = current.is_none() && ed.shows_overview();
    ed.nav.at_overview.set(overview);
    let compact = place.compact;
    let arrow = |previous: bool| {
        let (key, glyph, name, command, hold) = if previous {
            ("nav/previous", "chevron-left", tr!("Previous frame"), Command::PrevFrame, Hold::Previous)
        } else {
            ("nav/next", "chevron-right", tr!("Next frame"), Command::NextFrame, Hold::Next)
        };
        let button = button(t, key, 28., name).child(icon(glyph, 16., t.ink))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.with_editor(|ed, db| {
                    ed.commit_canvas_text(db);
                    ed.step_frame(previous, tx);
                    // The arrows peek at where they go next.
                    if compact && ed.nav.peek.is_some() && let Some(id) = ed.frame_beside(previous) { ed.nav.show(&id); }
                });
            });
        if !compact { return hint(button, quiet, || prefs.shortcuts.hint(command, name)); }
        peeks(button, hold, move |ed| ed.frame_beside(previous))
    };
    let (number, total) = count_text(current, index.len(), compact);
    let digits = DIGITS.features("'tnum' 1");
    let count = button(t, COUNT, 0., tr!("Browse frames")).w(count_width((number.clone(), total.clone()), compact))
        .has_popup(rune::HasPopup::Dialog).expanded(matches!(ed.nav.open, Some(Popover::Frames { .. })))
        .child(row().gap(4.).items_center()
            .child(icon("grid", 13., t.muted_fg).mr(1.))
            .child(row().gap(3.).items_center()
                .children(number.map(|n| label(n, digits, t.ink)))
                .children((!total.is_empty()).then(|| label(total, digits, t.muted_fg)))))
        .on_press(open_grid);
    let count = hint(count, quiet, || tr!("Browse frames").to_owned());

    let pill = row().key("nav/scrubber").role("group").label(tr!("Frames")).size(place.width, HEIGHT).px(5.).items_center()
        .hit().wheel_passes_below();
    #[cfg(target_os = "macos")]
    let pill = crate::theme::control(t, pill, 22.);
    #[cfg(not(target_os = "macos"))]
    let pill = crate::theme::glass(t, pill.radius(22.).continuous_corners(), 22., crate::lens::Glass::chrome(t.dark));
    if compact { return pill.child(arrow(true)).child(count).child(arrow(false)); }

    let rule = || el().size(1., 16.).mx(3.).fill(t.edge);
    let fit = button(t, "nav/fit", BUTTON, tr!("Fit all frames"))
        .child(icon("viewfinder", 17., if overview { t.selection } else { t.ink }))
        .on_press(visit_overview);
    pill.child(hint(fit, quiet, || prefs.shortcuts.hint(Command::Fit, tr!("Fit all frames"))))
        .child(rule())
        .child(arrow(true))
        .child(ticks(t, ed, index, agents, place, current))
        .child(arrow(false))
        .child(rule())
        .child(count)
}

/// Clear at rest, so the pill reads as one control. The wheel goes on to the canvas.
fn button(t: &Theme, key: &'static str, width: f32, name: &str) -> El {
    row().key(key).role("button").label(name.to_owned()).size(width, BUTTON).radius(16.).continuous_corners()
        .items_center().justify_center().hover(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .wheel_passes_below()
}

/// A tooltip would cover the preview, or explain a control whose popover is already open.
fn hint(button: El, quiet: bool, text: impl FnOnce() -> String) -> El {
    if quiet { button } else { button.help(text()).help_above() }
}

/// Resting on the control, or tabbing to it, shows the frame it leads to.
fn peeks(control: El, hold: Hold, frame: impl Fn(&Editor) -> Option<String> + Copy + 'static) -> El {
    control
        .hover_delays(Duration::ZERO, LINGER)
        .on_hover_change(move |s: &mut App, inside, _| {
            let Some(ed) = s.editor_mut() else { return };
            if inside && let Some(id) = frame(ed) { ed.nav.show(&id); }
            ed.nav.hold(hold, inside);
        })
        .on_focus_change(move |s: &mut App, focused, tx| {
            let Some(ed) = s.editor_mut() else { return };
            let focused = focused && tx.focus_visible();
            if focused && let Some(id) = frame(ed) { ed.nav.show(&id); }
            ed.nav.focus(focused, tx);
        })
}

pub(super) fn open_grid(s: &mut App, tx: &mut Tx) {
    let Some(ed) = s.editor_mut() else { return };
    if !ed.frames_shown() { return; }
    let many = ed.frame_index().len() > 9;
    ed.nav.open(Popover::Frames { search: rune::TextEdit::new(""), filter: Filter::All });
    super::grid::reveal(ed, tx);
    s.menu = None;
    tx.focus_when_shown(if many { super::grid::SEARCH } else { super::grid::ALL }, tx.by_keys());
}

fn ticks(t: &Theme, ed: &Editor, index: &FrameIndex, agents: &[String], place: &Scrubber, current: Option<usize>) -> El {
    let total = index.len();
    let shown = place.ticks;
    let start = ed.nav.first_tick(shown, total, current);
    let windowed = shown < total;
    let hot = ed.nav.hot.as_deref().and_then(|id| index.position(id));
    let mut strip = row().key("nav/ticks").px(1.).h(36.).items_center()
        .hover_delays(Duration::ZERO, LINGER)
        .on_hover_change(|s: &mut App, inside, _| {
            if let Some(ed) = s.editor_mut() { ed.nav.hold(Hold::Ticks, inside); }
        });
    // With more frames than ticks the wheel runs through them. Otherwise it is the canvas's.
    strip = if windowed {
        strip.hit().on_wheel(|s: &mut App, e: WheelEvent, _: &mut Tx| {
            if e.mods.cmd || e.mods.ctrl { return false; }
            let Some(ed) = s.editor_mut() else { return false };
            let delta = if e.dy.abs() >= e.dx.abs() { e.dy } else { e.dx };
            ed.nav.scroll_ticks(delta, e.ticks.is_some() || e.ticks_x.is_some() || e.notch);
            true
        })
    } else {
        strip.wheel_passes_below()
    };
    for (n, frame) in index.frames[start..start + shown].iter().enumerate() {
        let i = start + n;
        let on = current == Some(i);
        let major = total > 10 && (i + 1) % 5 == 0;
        let away = hot.map(|h| h.abs_diff(i));
        let (width, rest) = if on { (4., 20.) } else if major { (3., 16.) } else { (3., 13.) };
        // The tick under the pointer stands up, and its neighbours lean into it.
        let (width, height) = match away {
            Some(0) => (4., 23.),
            Some(1) => (width, 19_f32.max(rest)),
            Some(2) => (width, 15_f32.max(rest)),
            _ => (width, rest),
        };
        let fades = n == 0 && start > 0 || n + 1 == shown && i + 1 < total;
        let ink = if on || away == Some(0) { t.selection } else { t.ink.alpha(if fades { 0.20 } else { 0.44 }) };
        let agent = agents.contains(&frame.id);
        let (hovered, focused, target) = (frame.id.clone(), frame.id.clone(), frame.id.clone());
        let mut tick = el().key(format!("nav/tick/{}", frame.id)).role("button").size(place.pitch, 36.).center()
            .label(spoken(i + 1, &frame.name, frame.comments, agent)).a11y_selected(on)
            .focusable(true).felt()
            .child(el().size(width, height).mb(3.).radius(4_f32.min(width * 0.5)).fill(ink)
                .animated_changes().motion(mo::HOVER).frame_motion(mo::HOVER))
            .on_hover_change(move |s: &mut App, inside, _| {
                let Some(ed) = s.editor_mut() else { return };
                if inside {
                    ed.nav.hot = Some(hovered.clone());
                    ed.nav.show(&hovered);
                } else if ed.nav.hot.as_ref() == Some(&hovered) {
                    ed.nav.hot = None;
                }
            })
            .on_focus_change(move |s: &mut App, on, tx| {
                let Some(ed) = s.editor_mut() else { return };
                let on = on && tx.focus_visible();
                if on {
                    ed.nav.hot = Some(focused.clone());
                    ed.nav.show(&focused);
                } else if ed.nav.hot.as_ref() == Some(&focused) {
                    ed.nav.hot = None;
                }
                ed.nav.focus(on, tx);
            })
            .press_on_return()
            .on_press(move |s: &mut App, tx: &mut Tx| visit(s, &target, tx));
        if !windowed { tick = tick.wheel_passes_below(); }
        if frame.comments > 0 || agent {
            tick = tick.child(row().pin(Some(0.), None, Some(0.), Some(1.)).h(6.).gap(1.).items_center().justify_center().inert()
                .children((frame.comments > 0).then(|| el().size(4., 4.).radius(2.).fill(t.selection)))
                .children(agent.then(|| super::agent_mark(t, 7.))));
        }
        strip = strip.child(tick);
    }
    strip
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_names_the_current_frame_and_the_whole_page_counts() {
        let text = |current, compact| {
            let (number, total) = count_text(current, 12, compact);
            format!("{} {total}", number.unwrap_or_default()).trim().to_owned()
        };
        assert_eq!(text(Some(2), false), "3 / 12");
        assert_eq!(text(Some(2), true), "3 / 12");
        assert_eq!(text(None, false), "12");
        assert_eq!(text(None, true), "– / 12");
    }

    #[test]
    fn a_count_of_thousands_makes_its_button_wider() {
        let width = |current, total| count_width(count_text(current, total, false), false);
        assert_eq!(width(None, 5), 46.);
        assert!(width(Some(999), 1000) > 80.);
    }
}
