//! Appearance controls and live editor previews for Settings.

use rune::{Color, El, Key, KeyEvent, Shadow, Tx, col, el, row};

use super::{LIQUID_GLASS_SETTING, Prefs, UI_SCALE, rule, setting, ui_scale};
use crate::app_icon::AppIcon;
use crate::i18n::Language;
use crate::icons::icon;
use crate::menu::{Item, Menu};
use crate::theme::{Accent, Theme, mo, ty};
use crate::widgets::{Felt, Slide, label, slider_track, switch};
use crate::{App, ThemeChoice};

/// A cropped editor, including the actual selection color for this accent and theme.
/// Drawing both halves from the same coordinates keeps the System preview seamless.
fn miniature(t: Theme, width: f32, offset: f32) -> El {
    let k = width / 160.0;
    let rect = |x: f32, y: f32, w: f32, h: f32, r: f32, fill: Color| {
        el().absolute(x * k, y * k).size(w * k, h * k).radius(r * k).fill(fill)
    };
    let paper = if t.dark { t.surface_2.mix(Color::WHITE, 0.06) } else { t.surface };
    let canvas = if t.dark { t.surface } else { t.canvas };
    let muted = t.ink.alpha(if t.dark { 0.32 } else { 0.20 });
    let shadow = Shadow { x: 0.0, y: 2.0, blur: 5.0, spread: 0.0, color: t.shadow, inset: false };
    let mut scene = el().absolute(offset, 0.0).size(width, 88.0 * k).fill(canvas)
        .child(rect(12.0, 12.0, 136.0, 84.0, 8.0, paper).box_shadow(shadow).border(0.8, t.edge))
        .children([20.0, 26.0, 32.0].map(|x| rect(x, 19.0, 3.5, 3.5, 2.0, muted)))
        .child(rect(43.0, 19.0, 28.0, 3.0, 1.5, muted))
        .child(rect(133.0, 18.0, 8.0, 5.0, 2.0, t.selection))
        .child(rect(13.0, 28.0, 134.0, 1.0, 0.0, t.edge))
        .child(rect(49.0, 29.0, 98.0, 60.0, 0.0, canvas))
        .child(rect(17.0, 34.0, 27.0, 8.0, 2.0, t.selection.alpha(0.14)));
    for (i, len) in [13.0, 10.0, 15.0, 8.0].into_iter().enumerate() {
        let ink = if i == 0 { t.selection } else { muted };
        let y = 36.0 + i as f32 * 11.0;
        scene = scene.child(rect(20.0, y, 4.0, 4.0, 1.0, ink)).child(rect(27.0, y + 1.0, len, 2.0, 1.0, ink));
    }
    scene = scene.child(rect(76.0, 40.0, 40.0, 24.0, 1.0, t.selection.alpha(0.12)).border(1.0, t.selection));
    for (x, y) in [(74.0, 38.0), (113.0, 38.0), (74.0, 61.0), (113.0, 61.0)] {
        scene = scene.child(rect(x, y, 5.0, 5.0, 1.0, paper).border(1.0, t.selection));
    }
    scene.child(icon("pointer", 14.0 * k, t.ink).absolute(104.0 * k, 52.0 * k))
        .child(rect(76.0, 73.0, 44.0, 12.0, 6.0, paper).box_shadow(shadow))
        .children([81.0, 91.0, 101.0, 111.0].map(|x| rect(x, 77.0, 4.0, 4.0, 1.5, if x == 81.0 { t.selection } else { muted })))
}

fn check(t: &Theme, size: f32) -> El {
    el().size(size, size).radius(size / 2.0).center().fill(t.accent_fill).a11y_hidden()
        .child(icon("check", size * 0.72, t.accent_fg))
}

fn theme_choices(t: &Theme, prefs: &Prefs, width: f32) -> El {
    let w = if width <= 560.0 { 60.0 } else { 80.0 };
    let h = w * 0.55;
    let mut choices = row().role("radiogroup").label(tr!("Appearance")).focus_group().w_full().gap(10.0);
    for (choice, name) in [(ThemeChoice::System, "System"), (ThemeChoice::Light, "Light"), (ThemeChoice::Dark, "Dark")] {
        let selected = prefs.theme == choice;
        let scene = |dark, offset| miniature(Theme::of(dark).with_accent(prefs.accent), w, offset);
        let frame = el().size(w, h).clip_rounded(7.0).radius(7.0).continuous_corners().a11y_hidden();
        let preview = match choice {
            ThemeChoice::Light => frame.child(scene(false, 0.0)),
            ThemeChoice::Dark => frame.child(scene(true, 0.0)),
            ThemeChoice::System => frame
                .child(scene(false, 0.0))
                .child(el().absolute(w / 2.0, 0.0).size(w / 2.0, h).clip_rounded(0.0).child(scene(true, -w / 2.0))),
        };
        let option = row().key(format!("settings/theme/{name}")).role("radio").label(crate::i18n::text(name))
            .checked(selected).focus_selected(selected).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
            .w(0.0).grow(1.0).min_w(0.0).h(h + 16.0).pl(8.0).pr(12.0).gap(10.0).items_center()
            .radius(15.0).continuous_corners().hover_group_pointer()
            .child(preview.child(el().absolute(0.0, 0.0).size(w, h).radius(7.0).continuous_corners().border(0.75, t.edge)))
            .child(label(crate::i18n::text(name), ty::MEDIUM, t.ink).grow(1.0));
        let option = if selected {
            option.fill(t.accent.alpha(0.045)).border(1.5, t.accent).child(check(t, 16.0))
        } else {
            option.border(1.0, t.edge).hover(t.hover).hover_border(t.ink.alpha(0.18))
        };
        choices = choices.child(option.on_press(move |s: &mut App, tx: &mut Tx| {
            if s.prefs.theme != choice {
                s.set_prefs(|p| p.theme = choice);
                tx.set_color_scheme(choice.scheme());
            }
        }));
    }
    choices
}

fn accents(t: &Theme, current: Accent) -> El {
    row().gap(6.0).role("radiogroup").label(tr!("Accent color")).focus_group().children(Accent::ALL.map(|a| {
        let fill = a.swatch(t.dark);
        let selected = current == a;
        el().key(format!("settings/accent/{}", a.id())).size(30.0, 30.0).center().radius(15.0)
            .role("radio").label(crate::i18n::text(a.id())).checked(selected).focus_selected(selected).focusable(true).felt().help(crate::i18n::text(a.id()))
            .press_scale(0.9).hover_scale(1.08).motion(mo::HOVER)
            .border(1.5, if selected { t.accent } else { Color::TRANSPARENT })
            .child(if selected { check(t, 22.0) } else { el().size(22.0, 22.0).radius(11.0).fill(fill) })
            .on_press(move |s: &mut App| {
                if s.prefs.accent != a { s.set_prefs(|p| p.accent = a); }
            })
    }))
}

fn app_icons(t: &Theme, current: AppIcon, width: f32) -> El {
    let size = if width <= 560.0 { 76.0 } else { 92.0 };
    let choices = row().role("radiogroup").label(tr!("App icon")).focus_group().w_full().h_full().padding(6.0).gap(4.0)
        .children(AppIcon::ALL.map(|choice| {
            let selected = current == choice;
            let mut tile = col().key(format!("settings/app-icon/{}", choice.id())).role("radio")
                .label(crate::i18n::text(choice.name())).checked(selected).focus_selected(selected).focusable(true)
                .w(0.0).grow(1.0).min_w(0.0).h_full().center().radius(12.0).continuous_corners()
                .felt().hover_group_pointer().press_scale(mo::PRESS).motion(mo::HOVER);
            if choice == AppIcon::default() {
                tile = tile.help(tr!("Default app icon"));
            }
            let mut art = choice.view(size).group_scale(1.07).group_motion(mo::LIFT, mo::HOVER);
            if selected {
                tile = tile.child(crate::theme::control(t, el().absolute(0.0, 0.0).w_full().h_full().inert(), 12.0));
                art = art.child(el().pin(None, None, Some(3.0), Some(3.0)).size(22.0, 22.0)
                    .radius(11.0).fill(t.float).center().child(check(t, 18.0)));
            } else {
                tile = tile.hover(t.hover);
            }
            tile.child(art)
                .child(label(crate::i18n::text(choice.name()), rune::TextStyle { weight: if selected { 600.0 } else { 450.0 }, ..ty::SM },
                    if selected { t.ink } else { t.muted_fg }).group_color(t.ink).a11y_hidden())
                .on_press(move |app: &mut App| app.choose_app_icon(choice))
        }));
    super::icon_canvas(t, size + 44.0).child(choices)
}

/// Preview the value while dragging. Rescale and persist only once the pointer is released.
fn interface_size(t: &Theme, app: &App) -> El {
    let (lo, hi) = UI_SCALE;
    let draft = app.settings.as_ref().and_then(|st| st.scale_draft);
    let k = draft.unwrap_or(app.prefs.ui_scale);
    let fraction = (k - lo) / (hi - lo);
    let steps = ((hi - lo) / 0.05).round() as i32;
    let slider = slider_track(t, "settings/ui-scale", tr!("Interface size"), fraction, steps, move |s, value, phase, _| {
        let next = ui_scale(lo + value * (hi - lo));
        let Some(st) = s.settings.as_mut() else { return };
        match phase {
            Slide::Moving => st.scale_draft = Some(next),
            Slide::Done { cancelled } => {
                st.scale_draft = None;
                if !cancelled && s.prefs.ui_scale != next {
                    s.set_prefs(|p| p.ui_scale = next);
                }
            }
        }
    })
        .w(176.0).role("slider")
        .range_value(f64::from((k * 100.0).round()), f64::from(lo * 100.0), f64::from(hi * 100.0)).range_step(5.0)
        .on_step(|s: &mut App, by, _| s.set_prefs(|p| p.ui_scale = ui_scale(p.ui_scale + by as f32 * 0.05)))
        .on_set_value(|s: &mut App, v, _| s.set_prefs(|p| p.ui_scale = ui_scale(v as f32 / 100.0)))
        .on_key(|s: &mut App, ev: &KeyEvent, _: &mut Tx| {
            let delta = match ev.key {
                Key::Left | Key::Down => -0.05,
                Key::Right | Key::Up => 0.05,
                _ => return false,
            };
            s.set_prefs(|p| p.ui_scale = ui_scale(p.ui_scale + delta));
            true
        });
    let reset = el().key("settings/ui-scale/reset").size(24.0, 24.0).center().radius(7.0)
        .label(tr!("Reset interface size to 100%")).help(tr!("Reset to 100%")).child(icon("reset", 14.0, t.muted_fg));
    let reset = if k == 1.0 {
        reset.disabled(true).opacity(0.45)
    } else {
        reset.focusable(true).felt().hover(t.hover).press_scale(mo::PRESS).motion(mo::HOVER)
            .on_press(|s: &mut App| s.set_prefs(|p| p.ui_scale = 1.0))
    };
    row().gap(8.0).items_center().child(slider)
        .child(label(format!("{}%", (k * 100.0).round()), ty::MONO_SM, t.ink).w(38.0).align(rune::Align::Center))
        .child(reset)
}

/// The chosen language and a chevron; pressing it lists the languages, each in its own name.
fn languages(t: &Theme, current: Language) -> El {
    const KEY: &str = "settings/language";
    row().key(KEY).w(178.0).h(32.0).pl(12.0).pr(10.0).gap(8.0).items_center().radius(10.0).continuous_corners()
        .fill(t.field).hover(t.hover).focusable(true).felt().motion(mo::HOVER)
        .role("button").label(format!("{}, {}", tr!("Language"), current.name()))
        .child(label(current.name(), ty::MEDIUM, t.ink).grow(1.0).min_w(0.0).truncate())
        .child(icon("chevron-down", 11.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let menu = Menu::new(KEY, |s, id, _| {
                if let Some(language) = Language::parse(id) {
                    s.choose_language(language);
                }
            });
            s.open_menu(Language::ALL.into_iter().fold(menu, |menu, l| {
                menu.item(Item::new(l.id(), l.name()).checked(l == current))
            }));
        })
}

#[cfg(not(target_os = "macos"))]
fn set_vibrancy(app: &mut App, on: bool, tx: &mut Tx) {
    app.set_prefs(|p| p.vibrancy = on);
    tx.set_window_backdrop(app.prefs.window_backdrop());
    // Clearing a backdrop leaves the window transparent until explicitly disabled.
    if !on {
        tx.set_window_transparent(false);
    }
}

pub(super) fn general(t: &Theme, app: &App, width: f32) -> El {
    let prefs = &app.prefs;
    let shared = switch(t, "settings/global-assets", tr!("Shared assets"), prefs.global_assets, |s, on, _| s.set_prefs(|p| p.global_assets = on));
    let mut body = col().w_full()
        .child(super::heading(t, tr!("App icon")).pb(10.0))
        .child(app_icons(t, prefs.app_icon, width))
        .child(super::heading(t, tr!("Appearance")).pt(20.0).pb(10.0))
        .child(theme_choices(t, prefs, width).mb(4.0))
        .child(setting(t, tr!("Accent color"), "", accents(t, prefs.accent)));
    if !crate::LINKED {
        body = body.child(rule(t)).child(setting(t, tr!("Language"), "", languages(t, prefs.language)));
    }
    body = body
        .child(rule(t))
        .child(setting(t, tr!("Interface size"), "", interface_size(t, app)));
    #[cfg(target_os = "macos")]
    {
        let title = tr!("Always show editor title bar");
        let toggle = switch(t, "settings/title-bar", title, prefs.always_show_title_bar,
            |s, on, _| s.set_prefs(|p| p.always_show_title_bar = on));
        body = body.child(rule(t)).child(setting(t, title, "", toggle));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let vibrancy = switch(t, "settings/vibrancy", tr!("Vibrancy"), prefs.vibrancy, set_vibrancy);
        body = body.child(rule(t)).child(setting(t, tr!("Vibrancy"), "", vibrancy));
    }
    if LIQUID_GLASS_SETTING {
        let glass = switch(t, "settings/liquid-glass", tr!("Liquid Glass"), prefs.liquid_glass, |s, on, _| s.set_prefs(|p| p.liquid_glass = on));
        body = body.child(rule(t)).child(setting(t, tr!("Liquid Glass"), "", glass));
    }
    body.child(rule(t))
        .child(setting(t, tr!("Show uploads from every design in Assets"), "", shared))
}
