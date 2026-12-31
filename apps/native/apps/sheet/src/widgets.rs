//! Sheet's interface pieces: buttons, fields, segmented controls, panels, dialogs and toasts.
//! Every pressable piece scales to 0.97 under the pointer and eases its hover fill; nothing
//! here animates on a keyboard action.

use rune::{Color, El, Spring, TextEdit, TextStyle, Transition, Tx, col, el, row, text, text_input};

use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, elevation, mo, ty};

pub fn label(s: impl rune::IntoTextStr, style: TextStyle, c: Color) -> El {
    text(s).font(style).color(c)
}

/// Reuse a single 2× dot tile across the blank canvases in Home and Settings.
pub fn blank_canvas(t: &Theme) -> El {
    static DOT: std::sync::OnceLock<rune::Pixels> = std::sync::OnceLock::new();
    let dot = DOT.get_or_init(|| {
        let mut rgba = vec![0; 24 * 24 * 4];
        for y in 11..=12 {
            for x in 11..=12 {
                rgba[(y * 24 + x) * 4 + 3] = 255;
            }
        }
        rune::Pixels::from_rgba(24, 24, rgba)
    });
    let paper = if t.dark { t.well } else { t.surface_2 };
    el().w_full().h_full().center().fill(if t.vibrant_window() { paper.alpha(0.32) } else { paper })
        .pixels_tile(dot, [12.0, 12.0]).pixels_tint(t.ink.alpha(0.17))
}

fn pressable(t: &Theme, e: El) -> El {
    e.hover(t.hover).press(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
}

/// A secondary button: a small chip of clear glass (a solid lit chip with Liquid Glass off),
/// ink on top.
pub fn ghost(t: &Theme, key: &str, s: impl rune::IntoTextStr) -> El {
    chip_shell(t, row().key(key.to_owned()).h(28.0).px(11.0).radius(10.0).continuous_corners().items_center().justify_center(), 10.0)
        .child(label(s, ty::SM, t.ink))
}

/// The chip `ghost` buttons wear, for callers that lay out their own content. With the lens
/// it is clear glass (added as `e`'s first child, so call this before adding content; `radius`
/// is `e`'s corner radius); otherwise light at the top, a specular rim, a hairline and a soft
/// drop.
pub fn chip_shell(t: &Theme, e: El, radius: f32) -> El {
    let e = crate::theme::rim(t, e).hover_brightness(if t.dark { 1.15 } else { 0.98 }).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER);
    if t.lens() {
        return e.child(crate::lens::glass_layer(crate::lens::Glass::clear(t.dark), radius));
    }
    // Light: translucent white, so the window's material shows through as it does around it.
    let (top, bottom) = if t.dark { (Color::WHITE.alpha(0.10), Color::WHITE.alpha(0.065)) } else { (Color::WHITE.alpha(0.55), Color::WHITE.alpha(0.34)) };
    e.fill(bottom)
        .gradient(top, bottom)
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: Color::BLACK.alpha(if t.dark { 0.35 } else { 0.08 }), inset: false })
}

/// The filled button: the accent, ink on top.
pub fn primary(t: &Theme, key: &str, s: impl rune::IntoTextStr) -> El {
    accent_shell(t, row().key(key.to_owned()).h(30.0).px(14.0).radius(10.0).continuous_corners().items_center().justify_center()).child(label(s, ty::MEDIUM, t.accent_fg))
}

/// The filled button with a leading glyph ("+ New design").
pub fn primary_icon(t: &Theme, key: &str, glyph: &'static str, s: impl rune::IntoTextStr) -> El {
    accent_shell(t, row().key(key.to_owned()).h(30.0).pl(10.0).pr(14.0).gap(6.0).radius(10.0).continuous_corners().items_center().justify_center())
        .child(icon(glyph, 14.0, t.accent_fg))
        .child(label(s, ty::MEDIUM, t.accent_fg))
}

/// The glossy accent slab every primary action shares (see `theme::gloss`).
pub fn accent_shell(t: &Theme, e: El) -> El {
    filled_shell(t, t.accent_fill, e)
}

pub fn filled_shell(t: &Theme, color: Color, e: El) -> El {
    crate::theme::gloss(t, color, e)
        .hover_brightness(1.04)
        .press_brightness(0.94)
        .focusable(true)
        .felt().press_scale(mo::PRESS)
        .motion(mo::HOVER)
}

/// Titlebar chrome over the window's vibrancy (the home search, the theme and settings
/// capsule, Play's controls): clear lens glass on macOS, added as `e`'s first child (call this
/// before adding content; `radius` is `e`'s corner radius). Native `NSGlassEffectView` here
/// came out faint in light and murky in dark. Elsewhere a frosted capsule lit along the top
/// and edged by a hairline; with Liquid Glass off, a wash of the vibrancy.
pub fn chrome_glass(t: &Theme, e: El, radius: f32) -> El {
    if !t.liquid {
        return crate::theme::vibrant_chrome(t, e);
    }
    if t.lens() {
        return e.child(crate::lens::glass_layer(crate::lens::Glass::clear(t.dark), radius));
    }
    let (top, bottom, edge, lit) = if t.dark {
        (Color::WHITE.alpha(0.13), Color::WHITE.alpha(0.07), Color::WHITE.alpha(0.12), Color::WHITE.alpha(0.18))
    } else {
        (Color::WHITE.alpha(0.78), Color::WHITE.alpha(0.52), Color::BLACK.alpha(0.07), Color::WHITE)
    };
    e.fill(bottom)
        .gradient(top, bottom)
        .backdrop_blur(16.0)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: edge, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: lit, inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 3.0, spread: 0.0, color: Color::BLACK.alpha(if t.dark { 0.25 } else { 0.04 }), inset: false })
}

/// Requests a selection tick on primary pointer-down without consuming the press.
pub trait Felt {
    fn felt(self) -> Self;
}

impl Felt for El {
    fn felt(self) -> Self {
        self.on_any_press(|app: &mut App, button: rune::PointerButton, p: rune::PointerEvent, tx: &mut Tx| {
            tx.live_only();
            if button == rune::PointerButton::Primary && p.x >= 0.0 && p.y >= 0.0 && p.x <= p.w && p.y <= p.h {
                // Overlapping controls can observe the same press in the same input frame.
                let now = tx.clock();
                if app.last_press_haptic != Some(now) {
                    app.last_press_haptic = Some(now);
                    if cfg!(target_os = "macos") && !app.headless {
                        // window_haptics plays this tick after drawing the press. Initialising
                        // the trackpad synchronously here can cost a full animation frame.
                        tx.request_urgent_frame();
                    } else {
                        tx.haptic(rune::Haptic::Selection);
                    }
                }
            }
        })
    }
}

/// A light haptic tick for a choice that changed (a tab, a segment, a tool, a slider step).
pub fn tick(tx: &mut Tx) {
    haptic(tx, rune::Haptic::Selection);
}

/// A soft landing: something dropped or snapped into place, or a slider reached an end.
pub fn thud(tx: &mut Tx) {
    haptic(tx, rune::Haptic::Impact(rune::ImpactStrength::Soft));
}

/// A firm bump for a committed action (a save, a commit).
pub fn bump(tx: &mut Tx) {
    haptic(tx, rune::Haptic::Impact(rune::ImpactStrength::Medium));
}

/// Play through AppKit because Rune's macOS software renderer discards queued haptics.
/// Headless tests record the request in Rune's queue instead of hitting the trackpad.
fn haptic(tx: &mut Tx, h: rune::Haptic) {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        use objc2_app_kit::NSHapticFeedbackPattern;
        if rune::is_headless() { return tx.haptic(h); }
        let pattern = match h {
            rune::Haptic::Selection => NSHapticFeedbackPattern::LevelChange,
            rune::Haptic::Impact(rune::ImpactStrength::Light | rune::ImpactStrength::Soft) => NSHapticFeedbackPattern::Alignment,
            _ => NSHapticFeedbackPattern::Generic,
        };
        play(pattern);
    }
    #[cfg(any(not(target_os = "macos"), test))]
    tx.haptic(h);
}

#[cfg(target_os = "macos")]
pub(crate) fn play(pattern: objc2_app_kit::NSHapticFeedbackPattern) {
    use objc2_app_kit::{NSHapticFeedbackManager, NSHapticFeedbackPerformanceTime, NSHapticFeedbackPerformer};
    NSHapticFeedbackManager::defaultPerformer().performFeedbackPattern_performanceTime(pattern, NSHapticFeedbackPerformanceTime::Now);
}

/// A bordered button for the second choice beside a primary one.
pub fn secondary(t: &Theme, key: &str, s: impl rune::IntoTextStr) -> El {
    pressable(t, row().key(key.to_owned()).h(28.0).px(12.0).radius(8.0).items_center().justify_center().fill(t.surface_2).border(1.0, t.line))
        .child(label(s, ty::MEDIUM, t.ink))
}

/// A square icon-only button with a tooltip.
pub fn icon_button(t: &Theme, key: &str, name: &'static str, help: &str) -> El {
    pressable(t, el().key(key.to_owned()).size(28.0, 28.0).radius(8.0).center()).help(help.to_owned()).child(icon(name, 16.0, t.ink))
}

/// A tool in the floating toolbar; `on` marks the active one.
pub fn tool(t: &Theme, key: &str, name: &'static str, on: bool) -> El {
    let e = el().key(key.to_owned()).size(36.0, 36.0).radius(18.0).center().focusable(true).felt().press_scale(0.9).motion(mo::HOVER).help_above();
    let e = if on { crate::theme::gloss(t, t.accent_fill, e).hover_brightness(1.04) } else { e.hover(t.hover) };
    e.child(icon(name, 18.0, if on { t.accent_fg } else { t.ink }))
}

/// A text field in a well.
pub fn field(t: &Theme, key: &str, name: &str, edit: &TextEdit, style: TextStyle, bind: impl for<'a> Fn(&'a mut App) -> &'a mut TextEdit + 'static) -> El {
    field_input(t, text_input(edit, style).key(key.to_owned()).label(name.to_owned()).w_full().color(t.ink).on_edit(bind), key)
}

/// The well around an input built by the caller (to add `on_submit` and the like).
pub fn field_input(t: &Theme, input: El, key: &str) -> El {
    field_well(t, key).h(28.0).child(input)
}

pub fn field_well(t: &Theme, key: &str) -> El {
    row().key(format!("{key}/well")).w_full().px(8.0).radius(6.0).items_center().fill(t.field).border(1.0, t.field_edge)
}

/// Beside a design's name: Git has changes to commit.
pub fn uncommitted_dot(t: &Theme) -> El {
    el().size(6.0, 6.0).radius(3.0).fill(t.accent).label(tr!("Uncommitted changes")).help(tr!("Uncommitted changes"))
}

/// A key as a keycap.
pub fn kbd(t: &Theme, keys: &str) -> El {
    row().h(18.0).px(5.0).radius(5.0).items_center().fill(t.field).border(1.0, t.field_edge).child(label(keys, ty::MONO_XS, t.muted_fg))
}

thread_local! {
    /// The knob control (switch, segmented, slider) a pointer is holding, by key. Builders
    /// only see the theme, so the drag handlers record it here and the next build reads it.
    static HELD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Records a drag on the control `key`: held from pointer-down until it is let go.
fn hold(key: &str, phase: rune::Phase) {
    HELD.with(|h| match phase {
        rune::Phase::Down => *h.borrow_mut() = Some(key.to_owned()),
        rune::Phase::Up => *h.borrow_mut() = None,
        _ => {}
    });
}

/// Whether the control `key` is held right now.
fn held(key: &str) -> bool {
    HELD.with(|h| h.borrow().as_deref() == Some(key))
}

/// The far shadow a held drop casts. None on lens glass: Rune fills a shadow under the whole
/// box, which hazes through a clear drop.
fn drop_shadow(t: &Theme) -> rune::Shadow {
    let color = if t.lens() { Color::TRANSPARENT } else { Color::BLACK.alpha(if t.dark { 0.45 } else { 0.18 }) };
    rune::Shadow { x: 0.0, y: 6.0, blur: 14.0, spread: -2.0, color, inset: false }
}

/// A switch: a rounded-square track that fills with the accent (lit from below) when on, and
/// a squarish white key that slides across on a spring, ringed by a translucent grey rim and
/// lifted on a soft shadow. Tap it to flip it, or hold the key and drag it left or right: it
/// flips as soon as the drag heads the other way. Each flip ticks the trackpad, and pressing
/// the key ticks too. `set` runs with the new value only when it changes. While held, the key
/// swells a touch.
pub fn switch(t: &Theme, key: &str, name: &str, on: bool, set: impl Fn(&mut App, bool, &mut Tx) + 'static) -> El {
    const W: f32 = 38.0;
    const H: f32 = 22.0;
    const KNOB_W: f32 = 23.0;
    const R: f32 = 7.5;
    let grabbed = held(key);
    let knob_id = format!("{key}/knob");
    let (face_top, face_bottom) = (Color::WHITE, rune::color::hex("#f1f1f0").unwrap_or(Color::WHITE));
    let knob = el().key(knob_id.clone()).matched(knob_id).matched_in_place().matched_motion(rune::Spring::new(0.28, 0.12))
        .size(KNOB_W, H).radius(R - 0.5).continuous_corners()
        .scale(if grabbed { 1.08 } else { 1.0 }).scale_motion(mo::GROW)
        .fill(face_bottom).gradient(face_top, face_bottom)
        // A white band inside the rim, then the grey rim, then the lift.
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 2.0, color: Color::WHITE, inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.5, color: Color::BLACK.alpha(if t.dark { 0.45 } else { 0.24 }), inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 3.0, blur: 7.0, spread: -1.0, color: Color::BLACK.alpha(if t.dark { 0.5 } else { 0.18 }), inset: false });
    // On: the accent, a shade deeper at the top and lighter at the bottom.
    let track = row().key(key.to_owned()).size(W, H).radius(R).continuous_corners().items_center();
    let track = if on {
        track.fill(t.accent_fill).gradient(t.accent_fill.mix(Color::BLACK, 0.18), t.accent_fill)
    } else {
        track.fill(if t.dark { Color::WHITE.alpha(0.14) } else { Color::BLACK.alpha(0.1) })
    };
    let track = track.label(name.to_owned())
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: Color::BLACK.alpha(if on { 0.16 } else if t.dark { 0.3 } else { 0.08 }), inset: true })
        .child(el().grow(if on { 1.0 } else { 0.0 }))
        .child(knob)
        .child(el().grow(if on { 0.0 } else { 1.0 }));
    let held_key = key.to_owned();
    let set = std::rc::Rc::new(set);
    let activate = set.clone();
    // Track the displayed value across redraws so each drag flips once per direction.
    let shown = std::cell::Cell::new(on);
    track.role("switch").checked(on).focusable(true).animated_changes().motion(mo::HOVER)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            // Pointer taps are already handled by the drag gesture below.
            if tx.press_point().is_none() {
                activate(s, !on, tx);
            }
        })
        .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            hold(&held_key, d.phase);
            let want = match d.phase {
                rune::Phase::Down => {
                    shown.set(on);
                    tick(tx);
                    return;
                }
                // A tap (no real travel) flips it; a drag lands where it was heading.
                rune::Phase::Up if d.dx.abs() < 3.0 => {
                    if d.cancelled() {
                        return;
                    }
                    !shown.get()
                }
                _ if d.dx > 4.0 => true,
                _ if d.dx < -4.0 => false,
                _ => return,
            };
            if want != shown.get() {
                shown.set(want);
                tick(tx);
                set(s, want, tx);
            }
        })
}

/// One option of a segmented control.
pub struct Seg {
    pub id: String,
    pub icon: Option<&'static str>,
    pub label: String,
    pub help: Option<String>,
}

/// A segmented control: a recessed track and the chosen option on a glass knob that slides
/// between options on a spring. Press an option, or hold the knob (or any option) and drag:
/// the knob follows the pointer from option to option, each one a haptic tick, as iOS's
/// segmented controls do. `pick` runs with the option's id whenever the choice changes.
pub fn segmented(t: &Theme, key: &str, segs: Vec<Seg>, chosen: &str, pick: impl Fn(&mut App, &str, &mut Tx) + Clone + 'static) -> El {
    segments(t, key, segs, chosen, false, pick)
}

pub fn segmented_commit(t: &Theme, key: &str, segs: Vec<Seg>, chosen: &str, pick: impl Fn(&mut App, &str, &mut Tx) + Clone + 'static) -> El {
    segments(t, key, segs, chosen, true, pick)
}

fn segments(t: &Theme, key: &str, segs: Vec<Seg>, chosen: &str, commit_on_release: bool, pick: impl Fn(&mut App, &str, &mut Tx) + Clone + 'static) -> El {
    // The track sits on the window's vibrancy: clear lens glass with Liquid Glass on, a slab
    // of the vibrancy with it off (macOS), so content scrolled under it stays out of the way.
    // Never a dark well.
    let bar = row().key(key.to_owned()).w_full().h(32.0).padding(3.0).gap(0.0).radius(11.0).continuous_corners().animated_changes();
    let mut bar = if t.lens() {
        bar.child(crate::lens::glass_layer(crate::lens::Glass::clear(t.dark), 11.0))
    } else if t.vibrant_window() {
        crate::theme::vibrant_fill(t, bar)
    } else if !t.vibrancy {
        bar.fill(t.secondary)
    } else {
        bar.fill(crate::theme::wash(t))
    };
    let pill_id = format!("{key}/pill");
    let ids: std::rc::Rc<Vec<String>> = std::rc::Rc::new(segs.iter().map(|s| s.id.clone()).collect());
    // The option a drag last landed on, so moving within one option picks nothing.
    let landed = std::rc::Rc::new(std::cell::RefCell::new(ids.iter().find(|i| i.as_str() == chosen).cloned()));
    for (at, s) in segs.into_iter().enumerate() {
        let on = s.id == chosen;
        let id = s.id.clone();
        let press = {
            let pick = pick.clone();
            let landed = landed.clone();
            move |a: &mut App, tx: &mut Tx| {
                if !on && landed.borrow().as_ref() != Some(&id) {
                    *landed.borrow_mut() = Some(id.clone());
                    pick(a, &id, tx);
                }
            }
        };
        // Options share the width equally, so a drag's offset in option widths says which
        // option is under the pointer.
        let drag = {
            let (pick, ids, landed, held_key) = (pick.clone(), ids.clone(), landed.clone(), key.to_owned());
            move |a: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
                hold(&held_key, d.phase);
                if d.phase == rune::Phase::Down || d.w <= 0.0 || d.cancelled() || (commit_on_release && d.phase != rune::Phase::Up) {
                    return;
                }
                let under = (at as f32 + (d.x / d.w).floor()).clamp(0.0, (ids.len() - 1) as f32) as usize;
                let target = ids[under].as_str();
                if landed.borrow().as_deref() != Some(target) {
                    *landed.borrow_mut() = Some(target.to_owned());
                    tick(tx);
                    pick(a, target, tx);
                }
            }
        };
        let text_w = if s.label.is_empty() { 0.0 } else { rune::text::measure(&s.label, &[], ty::SM, None).0 };
        let natural = text_w + if s.icon.is_some() { 15.0 } else { 0.0 } + if s.icon.is_some() && text_w > 0.0 { 6.0 } else { 0.0 } + 18.0;
        let name = if s.label.is_empty() { s.help.as_ref().unwrap_or(&s.id) } else { &s.label };
        let mut cell = el().key(format!("{key}/{}", s.id)).grow(1.0).min_w(natural).h_full().radius(8.0).center().focusable(true)
            .label(name.clone()).a11y_selected(on).felt().on_press(press).on_drag(drag);
        if on {
            // The knob: translucent white in light (a step brighter than the track, so the
            // window's material still shows), smoked glass in dark; a specular line along the
            // top, a hairline edge and a soft drop. It slides to the next choice on a spring
            // with a little give, so a drag feels like it carries the knob.
            let (top, bottom) = if t.dark { (Color::WHITE.alpha(0.22), Color::WHITE.alpha(0.12)) } else { (Color::WHITE.alpha(0.78), Color::WHITE.alpha(0.62)) };
            // While held it swells and clears, so the track shows through the glass.
            let grabbed = held(key);
            let knob = el().key(pill_id.clone()).matched(pill_id.clone()).matched_in_place().matched_motion(rune::Spring::new(0.32, 0.18))
                .absolute(0.0, 0.0).w_full().h_full().radius(8.0).continuous_corners()
                .scale(if grabbed { 1.22 } else { 1.0 }).scale_motion(mo::GROW)
                .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: if t.lens() && t.dark { Color::TRANSPARENT } else if t.dark { Color::WHITE.alpha(0.12) } else { Color::BLACK.alpha(0.1) }, inset: false })
                // White glass on a light track needs an edge and a lift to read.
                .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 3.0, spread: 0.0, color: if t.lens() && !t.dark { Color::BLACK.alpha(0.12) } else { Color::TRANSPARENT }, inset: false });
            // On macOS the knob is a drop of lens glass; elsewhere a lit white chip.
            cell = cell.child(if grabbed {
                let knob = knob.box_shadow(drop_shadow(t));
                if t.lens() { knob.child(crate::lens::glass_layer(crate::lens::Glass::drop(t.dark), 8.0)) } else { knob.fill(top.alpha(0.5)) }
            } else if t.lens() {
                knob.child(crate::lens::glass_layer(crate::lens::Glass::knob(t.dark), 8.0))
            } else {
                knob.fill(bottom).gradient(top, bottom)
                    .box_shadow(rune::Shadow { x: 0.0, y: 2.0, blur: 5.0, spread: 0.0, color: Color::BLACK.alpha(if t.dark { 0.45 } else { 0.12 }), inset: false })
                    .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: Color::WHITE.alpha(if t.dark { 0.25 } else { 1.0 }), inset: true })
            });
        }
        // No hover tint on the options: the knob slides onto the option just hovered, and its
        // glass would carry that tint (a darker knob) until the pointer left.
        let ink = if on { t.ink } else { t.muted_fg };
        let mut inner = row().gap(6.0).items_center();
        if let Some(i) = s.icon {
            inner = inner.child(icon(i, 15.0, ink));
        }
        if !s.label.is_empty() {
            inner = inner.child(label(s.label, ty::SM, ink));
        }
        if let Some(h) = s.help {
            cell = cell.help(h);
        }
        bar = bar.child(cell.child(inner));
    }
    bar
}

/// The raised content card on platforms without a native window rim.
#[cfg(not(target_os = "macos"))]
pub fn card(t: &Theme, e: El) -> El {
    e.fill(t.card)
        .radius(18.0)
        .continuous_corners()
        .clip_rounded(18.0)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: t.edge, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 2.0, blur: 8.0, spread: -2.0, color: t.shadow, inset: false })
}

/// The surface of a window-like panel (dialogs, the ⌘K palette): the window's own colour, a
/// faint hairline and a soft, deep shadow. No glass and no lit rim: these are windows, not
/// chrome.
pub fn solid_sheet(t: &Theme, e: El, radius: f32) -> El {
    let [_, _, ambient] = elevation(t);
    e.radius(radius).continuous_corners()
        .fill(if t.dark { t.float } else { t.background })
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: if t.dark { Color::WHITE.alpha(0.08) } else { Color::BLACK.alpha(0.1) }, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 24.0, blur: 60.0, spread: -12.0, color: Color::BLACK.alpha(if t.dark { 0.6 } else { 0.22 }), inset: false })
        .box_shadow(ambient)
}

/// A dialog over a dimmed window. The backdrop and the dialog fade together, once, and the
/// layout lands at once: nothing slides or grows into place. A press on the backdrop runs
/// `dismiss`.
///
/// A dialog is a window, not chrome: it is a quiet solid sheet (the window's own surface, a
/// faint hairline and a soft shadow) on every platform, never lens glass with a lit rim.
pub fn modal(t: &Theme, key: &str, panel: El, dismiss: impl Fn(&mut App) + 'static) -> El {
    let sheet = solid_sheet(t, col().key(key.to_owned()).clip_rounded(16.0), 16.0);
    dimmed(t, key, sheet.child(panel), dismiss)
}

/// Import comes from a compact menu. Settle the panel gently into place
/// while the full-window scrim fades independently.
pub fn import_modal(t: &Theme, key: &str, panel: El, dismiss: impl Fn(&mut App) + 'static) -> El {
    let sheet = solid_sheet(t, col().key(key.to_owned()), 16.)
        .animated_changes()
        .transition(Transition::offset(0., 6.).combined(Transition::scale(0.985)))
        .transition_motion(mo::ENTER, mo::EXIT)
        .enter_in_instant();
    dimmed(t, key, sheet.child(panel.clip_rounded(16.)), dismiss)
}

/// Settings keeps the window material behind its tab bar and inset reading pane.
pub fn settings_modal(t: &Theme, panel: El) -> El {
    let dismiss = |s: &mut App| s.settings = None;
    let sheet = col().key("settings/dialog").role("dialog").label(tr!("Settings")).modal(true, dismiss)
        .radius(20.0).continuous_corners().clip_rounded(20.0).shadow_outside()
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: t.ink.alpha(0.12), inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 3.0, blur: 10.0, spread: -2.0, color: t.shadow, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 22.0, blur: 56.0, spread: -12.0, color: Color::BLACK.alpha(if t.dark { 0.56 } else { 0.22 }), inset: false });
    let base = if t.dark { t.float } else { t.background };
    let sheet = if t.vibrancy {
        sheet.fill(base.alpha(if t.dark { 0.78 } else { 0.72 })).backdrop_blur(48.0)
    } else {
        sheet.fill(base)
    };
    dimmed(t, "settings", sheet.child(panel), dismiss)
}

/// A window-like sheet that lets the window's vibrancy through: the window's own surface at
/// `opacity` over a heavy blur, with a hairline edge. No box shadows: Rune fills those under
/// the box, a haze through a translucent sheet. Below about 0.7 what is under it shows as
/// blotches.
pub fn frosted_sheet(t: &Theme, e: El, radius: f32, opacity: f32) -> El {
    if !t.vibrancy {
        return solid_sheet(t, e, radius);
    }
    let fill = if t.dark { t.float.alpha(opacity) } else { t.background.alpha(opacity) };
    e.radius(radius).continuous_corners()
        .fill(fill).backdrop_blur(48.0)
        .border(1.0, if t.dark { Color::WHITE.alpha(0.1) } else { Color::BLACK.alpha(0.1) })
}

/// The dimmed window behind a dialog: it fades in and out with it, and a press on it runs
/// `dismiss`.
fn dimmed(t: &Theme, key: &str, sheet: El, dismiss: impl Fn(&mut App) + 'static) -> El {
    el().key(format!("{key}/backdrop")).absolute(0.0, 0.0).w_full().h_full().fill(Color::BLACK.alpha(if t.dark { 0.45 } else { 0.25 })).center()
        .motion(Spring::NONE)
        .animated_changes()
        .transition(Transition::opacity())
        .transition_motion(mo::FADE_IN, mo::FADE_OUT)
        .on_press(dismiss)
        .child(sheet.on_press(|_: &mut App| {}))
}

pub const ACTION_TOAST_CONTENT: f32 = 320.0;

/// A corner card with room for a message and a row of buttons.
pub fn action_toast(t: &Theme, card: El) -> El {
    const PAD: f32 = 10.0;
    // The buttons in its corners are rounded by 10.
    const RADIUS: f32 = 10.0 + PAD;
    let lift = |y: f32, blur: f32, alpha: f32| rune::Shadow { x: 0.0, y, blur, spread: -blur / 4.0, color: Color::BLACK.alpha(alpha), inset: false };
    frosted_sheet(t, card, RADIUS, 0.9)
        .fill(if t.dark { t.float } else { t.surface }.alpha(if t.vibrancy { 0.92 } else { 1.0 }))
        .shadow_outside()
        .box_shadow(lift(2.0, 8.0, if t.dark { 0.4 } else { 0.1 }))
        .box_shadow(lift(18.0, 48.0, if t.dark { 0.6 } else { 0.24 }))
        .w(ACTION_TOAST_CONTENT + 2.0 * PAD).padding(PAD).gap(13.0)
        .role("status").live_region(rune::LiveRegion::Polite)
        // A press on the card itself never reaches the canvas or closes Settings under it.
        .on_press(|_: &mut App| {})
        .animated_changes()
        .transition(Transition::offset(0.0, 18.0).combined(Transition::scale(0.95)).combined(Transition::opacity()))
        .transition_motion(Spring::new(0.42, 0.18), mo::EXIT)
}

/// What a notice reports, which sets its mark and tint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Something the person asked for happened ("Copied…", "Saved…").
    Success,
    /// Neither: a hint or a state.
    Info,
    /// Something was refused or failed; the message says what to do.
    Error,
}

impl Notice {
    /// The kind a status line reads as, from its wording: refusals and failures first (a
    /// message that says what went wrong is never shown as a success), then completions,
    /// else a plain note.
    pub fn of(message: &str) -> Notice {
        // The name of a design, page or folder, or attached SVG fidelity notes, must not colour a confirmation as an error.
        if [
            "Saved to ", "Restored “", "Switched to ", "Exported ", "Downloaded ",
            "Copied as SVG.", "The browser copied the SVG as plain text only.", "Resolved the conflict",
            "Agent edit undone", "Agent edit redone",
        ].iter().any(|done| message.starts_with(done)) {
            return Notice::Success;
        }
        let m = format!(" {} ", message.to_ascii_lowercase());
        let failed = [
            " not ", "n't ", "cannot", "could not", "unable", "failed", "error", "refused", "invalid", "no such", "missing", "must ", "nothing was",
            "left as it was", "too many", "limit", "already", "no hand-off", "is not a", "kept as typed", "only ", " instead",
        ];
        let done = ["copied", "saved", "created", "committed", "applied", "added", "exported", "renamed", "restored", "inserted", "uploaded", "deleted", "moved"];
        if failed.iter().any(|w| m.contains(w)) {
            Notice::Error
        } else if done.iter().any(|w| m.contains(w)) {
            Notice::Success
        } else {
            Notice::Info
        }
    }
}

/// A notice that rises from the bottom of the canvas: a raised card sized to its message
/// (one line when it fits, wrapping up to 420 points), a tinted mark, and a dismiss button
/// that stays beside the text, never across the canvas.
pub fn toast(t: &Theme, key: &str, message: &str, notice: Notice, close: impl Fn(&mut App) + 'static) -> El {
    toast_with(t, key, crate::i18n::message(message), notice, None, close)
}

/// A [`toast`] with an action (such as Undo) between the message and the dismiss button.
pub fn toast_with(t: &Theme, key: &str, message: String, notice: Notice, action: Option<El>, close: impl Fn(&mut App) + 'static) -> El {
    let (mark, tint) = match notice {
        Notice::Success => ("check", t.success),
        Notice::Info => ("info", t.ink),
        Notice::Error => ("alert-circle", t.destructive),
    };
    let [highlight, contact, ambient] = elevation(t);
    // The mark: a lit, tinted tile with an inner edge, like a key cap.
    let badge = el().size(28.0, 28.0).radius(8.0).center().fill(tint.alpha(if t.dark { 0.20 } else { 0.11 }))
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: tint.alpha(if t.dark { 0.32 } else { 0.22 }), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: Color::WHITE.alpha(if t.dark { 0.10 } else { 0.6 }), inset: true })
        .child(icon(mark, 15.0, tint));
    let close = pressable(t, el().size(26.0, 26.0).radius(7.0).center())
        .key(format!("{key}/close"))
        .label(tr!("Dismiss"))
        .help(tr!("Dismiss"))
        .child(icon("close", 11.0, t.muted_fg))
        .on_press(close);
    // An error carries a hairline of its tint around the card, so it reads at a glance.
    let ring = match notice {
        Notice::Error => tint.alpha(if t.dark { 0.38 } else { 0.24 }),
        _ => t.edge,
    };
    let shell = row().key(key.to_owned())
        .max_w(520.0)
        .min_w(0.0)
        .pl(10.0).pr(6.0).py(8.0).gap(10.0)
        .radius(16.0)
        .continuous_corners()
        .items_center();
    // Lens glass on macOS (first, under the content), with no box shadows: Rune fills them
    // under the whole box, a haze through the glass. A frosted card elsewhere.
    let shell = if !t.vibrancy {
        crate::theme::solid(t, shell)
    } else if t.lens() {
        shell.child(crate::lens::glass_layer(crate::lens::Glass::panel(t.dark), 16.0))
    } else if cfg!(target_os = "macos") {
        // The window's vibrancy, as the toolbar and the zoom pill wear it, edged by a hairline.
        // No box shadows: Rune fills them under the box, a haze through a translucent toast.
        crate::theme::vibrant_chrome(t, shell)
    } else {
        shell.fill(if t.dark { t.float.alpha(0.8) } else { Color::WHITE.alpha(0.82) }).backdrop_blur(18.0)
            .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: ring, inset: false })
            .box_shadow(highlight)
            .box_shadow(contact)
            .box_shadow(ambient)
            // A deeper cast below than the other floating chrome: the toast sits above it.
            .box_shadow(rune::Shadow { x: 0.0, y: 12.0, blur: 28.0, spread: -8.0, color: Color::BLACK.alpha(if t.dark { 0.55 } else { 0.18 }), inset: false })
    };
    shell
        .animated_changes()
        .transition(Transition::offset(0.0, 10.0).combined(Transition::scale(0.96)).combined(Transition::opacity()))
        .transition_motion(mo::ENTER, mo::EXIT)
        .child(badge)
        .child(label(message, ty::SM, t.ink).wrap().max_w(420.0).min_w(0.0).shrink().py(3.0))
        .children(action)
        .child(close)
}

/// Where a slider drag is: still moving, or let go (with whether it was cancelled).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slide {
    Moving,
    Done { cancelled: bool },
}

/// A slider: `name` on the left and `readout` (the value as the user reads it) on the right
/// above a quiet recessed track. A flat, slightly raised fill runs from the left up to `value`
/// and carries a thin vertical handle at its right end, which brightens and grows while held.
/// `value` is 0 to 1; `change` runs with the new value on every move and once on release, so
/// a caller can preview live and save once. A press anywhere on the track jumps there.
///
/// The fill shrinks to just its handle at 0 and fills the track at 1. A drag ticks the
/// trackpad every 5% and bumps at either end.
pub fn slider(t: &Theme, key: &str, name: &str, readout: String, value: f32, change: impl Fn(&mut App, f32, Slide, &mut Tx) + 'static) -> El {
    col().w_full().min_w(0.0).gap(6.0)
        .child(row().w_full().items_center().justify_between()
            .child(label(name, ty::SM, t.ink))
            .child(label(readout, ty::MONO_SM, t.muted_fg)))
        .child(slider_track(t, key, name, value, 20, change))
}

/// The shared track for sliders with either a stacked or inline readout.
/// `steps` sets the number of haptic intervals across the full range.
pub fn slider_track(t: &Theme, key: &str, name: &str, value: f32, steps: i32, change: impl Fn(&mut App, f32, Slide, &mut Tx) + 'static) -> El {
    const H: f32 = 34.0;
    const INSET: f32 = 2.0;
    const R: f32 = 10.0;
    let v = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
    let grabbed = held(key);
    // The handle: a hairline of ink at the fill's end, brighter and taller while held.
    let handle_h = if grabbed { 20.0 } else { 16.0 };
    let handle = el().key(format!("{key}/handle")).w(2.0).h(handle_h).radius(1.0)
        .fill(t.ink.alpha(if grabbed { 1.0 } else { 0.6 }))
        .pin(None, Some((H - 2.0 * INSET - handle_h) / 2.0), Some(6.0), None)
        .animated_changes().motion(mo::HOVER);
    // At 0 the fill is just wide enough for its handle, flush with the left edge.
    let base = 14.0;
    // The fill hangs from the end of the value's share of the track back to the left edge.
    let (fill, edge, lit) = if t.dark {
        (Color::WHITE.alpha(0.09), Color::WHITE.alpha(0.06), Color::WHITE.alpha(0.07))
    } else {
        (Color::WHITE, Color::BLACK.alpha(0.08), Color::WHITE)
    };
    let pill = el().pin(Some(-base), Some(0.0), Some(0.0), Some(0.0)).radius(R - INSET).continuous_corners()
        .fill(fill)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: edge, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: lit, inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: Color::BLACK.alpha(if t.dark { 0.3 } else { 0.06 }), inset: false })
        .child(handle);
    let step = std::cell::Cell::new((v * steps as f32).round() as i32);
    let held_key = key.to_owned();
    row().key(key.to_owned()).w_full().min_w(0.0).h(H).padding(INSET).radius(R).continuous_corners()
        .fill(if t.dark { Color::WHITE.alpha(0.035) } else { Color::BLACK.alpha(0.045) })
        .items_center().focusable(true).label(name.to_owned())
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: if t.dark { Color::BLACK.alpha(0.5) } else { Color::BLACK.alpha(0.05) }, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: Color::BLACK.alpha(if t.dark { 0.35 } else { 0.06 }), inset: true })
        .child(el().w(base).h_full())
        .child(el().h_full().grow(v).min_w(0.0).child(pill))
        .child(el().h_full().grow(1.0 - v).min_w(0.0))
        .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            hold(&held_key, d.phase);
            let span = (d.w - 2.0 * INSET - base).max(1.0);
            let at = ((d.x - INSET - base) / span).clamp(0.0, 1.0);
            let now = (at * steps as f32).round() as i32;
            if now != step.get() {
                step.set(now);
                if now == 0 || now == steps { thud(tx) } else { tick(tx) }
            }
            let phase = match d.phase {
                rune::Phase::Up => Slide::Done { cancelled: d.cancelled() },
                _ => Slide::Moving,
            };
            change(s, at, phase, tx);
        })
}

/// A hairline inset from the panel's edges, between groups inside a panel.
pub fn inset_rule(t: &Theme) -> El {
    el().w_full().px(12.0).py(5.0).child(el().w_full().h(1.0).fill(t.edge))
}

/// A vertical rule between toolbar groups.
pub fn vdivider(t: &Theme) -> El {
    el().w(1.0).h(20.0).fill(t.line)
}
