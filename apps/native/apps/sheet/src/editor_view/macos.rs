//! One frosted window behind the drawing surface. The sidebars tint that
//! same material and fade into the rim around the canvas corners.

use std::f32::consts::FRAC_PI_2;
use rune::{Color, Cx, El, Pixels, Shadow, Tx, col, el, row};

use super::{GUTTER, RULER, Sidebar, sidebars::{Layout, MIN_CANVAS}};
use crate::App;
use crate::editor::{Editor, LeftTab, RightTab};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, icon_button, label};
use crate::window_material::{self, HEADER};

pub(super) const CONTROL: f32 = 34.;
const INSET: f32 = 10.;
const GAP: f32 = 8.;
const PILL: f32 = 30.;
pub(super) const SLIDE: rune::Curve = rune::Curve::tween(0.23, rune::Easing::cubic(0.22, 0.72, 0.22, 1.));

pub(super) fn editor_theme(t: Theme) -> Theme {
    let background = Color::srgb(if t.dark { 0x111114 } else { 0xeeeef1 });
    Theme {
        background,
        vibrancy_tint: background.alpha(if t.dark { 0.46 } else { 1. - 0.08 }),
        canvas: Color::srgb(if t.dark { 0x161618 } else { 0xf8f8f9 }),
        dot: Color::srgb(if t.dark { 0x333337 } else { 0xd4d4d8 }),
        float: Color::srgb(if t.dark { 0x29292d } else { 0xffffff }),
        ..t
    }
}

thread_local! {
    // A two-point dot at 2×. The renderer repeats this mask in one draw.
    static DOT: Pixels = {
        let mut rgba = vec![0; 48 * 48 * 4];
        for y in 22..26 {
            for x in 22..26 {
                let distance = (x as f32 - 23.5).hypot(y as f32 - 23.5);
                let at = (y * 48 + x) * 4;
                rgba[at..at + 3].fill(255);
                rgba[at + 3] = (255. * (2.5 - distance).clamp(0., 1.)) as u8;
            }
        }
        Pixels::from_rgba(48, 48, rgba)
    };
}

pub(super) fn dots(t: &Theme, ed: &Editor) -> Option<El> {
    if ed.prototype.is_some() || ed.stage_rgba().is_some() || (ed.pixel_grid && ed.zoom >= super::PIXEL_GRID_ZOOM) {
        return None;
    }
    // The first dot is centred one pitch before the origin, so the live
    // offset can travel a whole pitch in either axis without exposing an edge.
    let pitch = ed.dot_pitch();
    let start = Some(-1.5 * pitch);
    Some(DOT.with(|dot| el().key("canvas/dots").pin(start, start, Some(0.), Some(0.))
        .pixels_tile(dot, [pitch; 2]).pixels_tint(t.dot).live_offset(&ed.dot_offset)
        .inert().a11y_hidden()))
}

/// Tinted floating controls stay legible even over contrasting artwork.
pub(super) fn control(t: &Theme, e: El, radius: f32) -> El {
    let e = e.radius(radius).continuous_corners()
        .border(1., t.edge)
        .box_shadow(Shadow { x: 0., y: 2., blur: 6., spread: -1., color: t.shadow, inset: false });
    if t.vibrancy { e.fill(t.float.alpha(0.95)) } else { e.fill(t.float) }
}

// Keep the whole sheet at its final width while the canvas edge uncovers it.
// Individual fields, scroll positions and dividers never spring into place.
fn panel(t: &Theme, side: Sidebar, width: f32, body: El) -> El {
    let (key, offset) = match side {
        Sidebar::Layers => ("left-island", -28.),
        Sidebar::Inspector => ("right-island", 28.),
    };
    let mut sheet = el().key(key).w(width).h_full().min_h(0.).animated_changes().motion(rune::Spring::NONE)
        .transition(rune::Transition::opacity()).transition_motion(mo::ENTER, mo::EXIT).enter_in_instant();
    if t.vibrant_window() {
        // Carry the tint past the resize grip, then taper it under the canvas.
        // Only the narrow strip above and below the rounded canvas is exposed.
        const FADE: f32 = 56.;
        let edge = Some(-GUTTER);
        let inner = Some(-GUTTER - FADE);
        let (left, right, angle) = match side {
            Sidebar::Layers => (edge, inner, FRAC_PI_2),
            Sidebar::Inspector => (inner, edge, -FRAC_PI_2),
        };
        let tint = t.vibrancy_tint;
        let fade = FADE / (width + 2. * GUTTER + FADE);
        let underlay = el().pin(left, edge, right, edge).inert().linear_gradient(angle, [
            (0., tint), (1. - fade, tint), (1. - fade * 0.75, tint.alpha(tint.a * 0.85)),
            (1. - fade * 0.25, tint.alpha(tint.a * 0.15)), (1., tint.alpha(0.)),
        ]);
        sheet = sheet.child(underlay);
    }
    // Move the contents, leaving the native material at rest beneath the edge.
    sheet.child(body.w_full().h_full().min_h(0.).instant_changes()
        .transition(rune::Transition::offset(offset, 0.)).transition_motion(SLIDE, mo::EXIT).enter_in_instant())
}

fn close_inspector(s: &mut App) {
    if let Some(ed) = s.editor_mut() { ed.close_inspector(); }
}

fn comments_button(t: &Theme, ed: &Editor, visible: bool) -> El {
    let (name, unanswered) = super::comments_label(ed);
    let help = if visible { "Hide comments" } else { "Show comments" };
    let stroke = if visible { t.accent_fg } else { t.ink };
    let bubble = rune::Shape::new().view_box(20., 20.).stroke_svg(
        "M4.1 14.6A7.45 7.45 0 1 1 7.1 16.9L2.6 17.6Z", 1.6, rune::LineCap::Round, stroke,
    );
    let button = el().key("panel/comments").size(CONTROL, CONTROL).center()
        .label(name).help(help).checked(visible).focusable(true).felt()
        .press_scale(mo::PRESS).motion(mo::HOVER).hover_brightness(1.16);
    let button = if visible {
        button.radius(10.).continuous_corners().fill(t.accent)
    } else {
        control(t, button, 10.)
    };
    button.child(el().size(19., 19.).shape(bubble))
        .children((unanswered && !visible).then(|| el().absolute(23., 4.).size(6., 6.).radius(3.).fill(t.selection)))
        .on_press(move |s: &mut App| {
            if visible {
                close_inspector(s);
            } else {
                super::open_right(s, RightTab::Comments);
            }
        })
}

pub(super) fn canvas_controls(t: &Theme, ed: &Editor, layout: &Layout, center: El) -> El {
    let top = (HEADER - CONTROL) * 0.5 + if ed.rulers { RULER } else { 0. };
    let comments = layout.inspector.is_some() && ed.right == RightTab::Comments;
    let play = super::play_button(t, ed).map(|button| control(t, el().h(CONTROL).px(3.).center(), 10.).child(button));
    let narrow = layout.canvas < 720.;
    let stack = play.is_some() && layout.layers.is_none() && layout.canvas < 420.;
    let mut tools = row().key("canvas/controls").pin(None, Some(top), Some(INSET), None).frame_motion(SLIDE)
        .gap(GAP).items_center();
    let mut center = center;
    if stack {
        center = center.children(play.map(|button| button.pin(None, Some(top + CONTROL + GAP), Some(INSET), None)));
    } else {
        tools = tools.children(play);
    }
    let tools = tools
        .child(super::zoom_pill(t, ed))
        .child(comments_button(t, ed, comments));
    let follow_y = if stack { top + 2. * (CONTROL + GAP) } else if narrow { top + CONTROL + GAP } else { top + 2. };
    center.child(tools)
        .children((!ed.agents.is_empty()).then(|| {
            row().key("follow-bar").pin(Some(0.), Some(follow_y), Some(0.), None)
                .gap(6.).items_center().justify_center()
                .child(crate::agent_motion::badges(t, ed, true))
                .child(crate::agent_motion::follow_pill(t, ed))
        }))
}

/// Keep the tool strip centred on the window until a sidebar would cover it.
pub(super) fn dock(dock: El, layout: &Layout) -> El {
    let side = |width: Option<f32>| width.map_or(0., |w| w + GUTTER);
    let room = (layout.canvas - MIN_CANVAS).max(0.);
    let inset = (side(layout.inspector) - side(layout.layers)).clamp(-room, room);
    dock.pl(GAP + inset.max(0.)).pr(GAP + (-inset).max(0.))
}

pub(super) fn inspector(t: &Theme, ed: &Editor, width: f32, content: El) -> El {
    let tabs = [
        (RightTab::Design, "design", "Design", "sliders"),
        (RightTab::Comments, "comments", "Comments", "comment"),
        (RightTab::History, "history", "History", "history"),
        (RightTab::Export, "export", "Export", "arrow-up-right"),
    ];
    let mut buttons = row().key("right-tabs").items_center().gap(2.);
    let mut title = "";
    for (tab, key, name, glyph) in tabs {
        let on = ed.right == tab;
        if on { title = name; }
        let help = if tab == RightTab::Comments { super::comments_label(ed).0 } else { name.to_owned() };
        buttons = buttons.child(super::bar_icon(t, &format!("right-tabs/{key}"), glyph, on, &help)
            .radius(9.).fill(if on { t.ink.alpha(0.10) } else { Color::TRANSPARENT })
            .a11y_selected(on).on_press(move |s: &mut App| {
                if !on { super::open_right(s, tab); }
            }));
    }
    let header = row().w_full().h(HEADER).pl(12.).pr(6.).items_center().gap(8.).window_drag()
        .child(label(title, ty::MEDIUM, t.ink).grow(1.).min_w(0.).truncate())
        .child(buttons)
        .child(icon_button(t, "panel/close", "close", "Close panel").label("Close panel").on_press(close_inspector));
    panel(t, Sidebar::Inspector, width, col().child(header).child(content))
}

fn layers(t: &Theme, s: &App, ed: &Editor, width: f32, single: bool) -> El {
    // Leave the leading part of the header to the native window controls.
    let header = row().w_full().h(HEADER).pr(8.).gap(4.).items_center().window_drag()
        .child(el().grow(1.)).children(super::page_button(t, ed, single))
        .child(super::home_button(t));
    let footer = row().w_full().px(6.).py(8.).items_center()
        .child(crate::sharing::button(t, ed, true))
        .children(super::branch_button(t, ed))
        .child(el().grow(1.)).child(super::commit_button(t, ed));
    let body = col()
        .child(header)
        .child(el().w_full().min_h(0.).grow(1.).child(super::left_panel(t, ed, width, s.prefs.components_h)))
        .child(footer);
    panel(t, Sidebar::Layers, width, body)
}

fn toggle_layers(s: &mut App, tx: &mut Tx, open: bool) {
    let Some(ed) = s.editor_mut() else { return };
    ed.left_open = !open;
    ed.prefer_layers = !open;
    if open {
        ed.sync_shaders();
    } else {
        ed.set_left(LeftTab::Layers);
        if let Some(id) = ed.selected.clone() { super::navigation::reveal_row(ed, &id, tx); }
    }
}

/// The hot area stays mounted over the corner without capturing canvas presses.
/// AppKit owns the traffic lights, including their hit targets and fullscreen behaviour.
fn window_controls(t: &Theme, s: &App, ed: &Editor, cx: &mut Cx<App>, layout: &Layout) -> El {
    let open = layout.layers.is_some();
    let playing = ed.prototype.is_some();
    let scale = s.prefs.ui_scale;
    let origin = window_material::LIGHT_CENTER_X - PILL / 2.;
    let fullscreen = cx.is_full_screen();
    let top = GUTTER + (HEADER - PILL) * 0.5;
    let top = if open { top } else { top.max(cx.full_screen_top_inset() + GAP) };
    let picking = s.editor_corner_hovered || crate::tabs::picking(s) || ed.name_edit.is_some();
    let show = open || picking || playing;
    let width = PILL + 2. * rune::Chrome::TRAFFIC_PITCH / scale;
    cx.set_titlebar(window_material::titlebar(scale, top + PILL / 2.).controls(show || fullscreen));

    // The tab picker follows the corner onto the canvas when Layers is open.
    // Wrap beneath the traffic lights if the zoom controls would crowd it.
    let button_x = if fullscreen { origin } else { origin + width + GAP };
    let canvas_x = GUTTER + layout.layers.map_or(0., |w| w + GUTTER);
    let leading = if open { canvas_x + GAP } else { button_x + PILL + GAP };
    let available = canvas_x + layout.canvas - leading - 182. - if ed.play_frame().is_some() { 82. } else { 0. };
    let wrap = available < 156.;
    let tab_x = if wrap { canvas_x + GAP } else { leading };
    let tab_y = if wrap { top + PILL + GAP + 4. } else { top };
    let tab_width = if wrap { 176. } else { available.min(220.) };
    // Cover the entire top-left control strip (traffic lights, sidebar button, and tab picker)
    // so hovering any control's resting position reveals the strip without reaching deep into
    // the canvas. When narrow windows wrap the tab picker onto a second row, keep the resting
    // hot zone on the top row and expand downward only while already revealed.
    let (hot_w, hot_h) = if playing {
        (origin + width, top + PILL)
    } else if wrap && !picking {
        ((button_x + PILL).max(tab_x + tab_width), top + PILL)
    } else {
        (tab_x + tab_width, tab_y + PILL)
    };
    let mut corner = el().key("editor/corner").absolute(0., 0.)
        .size(hot_w + GAP, hot_h + 12.)
        .on_hover_change(|s: &mut App, inside, _| s.editor_corner_hovered = inside);
    if !show { return corner; }
    if !fullscreen {
        let lights = el().key("editor/lights").absolute(origin, top).size(width, PILL).window_drag().a11y_hidden()
            .animated_changes().transition(rune::Transition::opacity()).transition_motion(mo::FADE_IN, mo::FADE_OUT);
        corner = corner.child(if open { lights } else { control(t, lights, PILL / 2.) });
    }
    if playing { return corner; }
    let help = if open { "Hide layers" } else { "Show layers" };
    let button = el().key("panel/left").absolute(button_x, top).size(PILL, PILL).radius(PILL / 2.).center()
        .checked(open).label(help).help(help).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .animated_changes().transition(rune::Transition::opacity()).transition_motion(mo::FADE_IN, mo::FADE_OUT)
        .on_press(move |s: &mut App, tx: &mut Tx| toggle_layers(s, tx, open));
    let button = if open { button.hover(t.hover) } else { control(t, button, PILL / 2.).hover_brightness(1.16) };
    let sidebar = rune::icon(&crate::icons::solid::SIDEBAR, 18.).color(t.ink.alpha(0.84));
    corner.child(button.child(sidebar))
        .children(picking.then(|| {
            let pill = row().absolute(tab_x, tab_y).h(PILL).items_center()
                .animated_changes().frame_motion(SLIDE)
                .transition(rune::Transition::offset(0., -4.).combined(rune::Transition::opacity()))
                .transition_motion(mo::ENTER, mo::FADE_OUT).enter_in_instant();
            crate::tabs::picker(t, ed, control(t, pill, PILL / 2.), tab_width)
        }))
}

pub(super) fn workspace(t: &Theme, s: &App, ed: &Editor, cx: &mut Cx<App>, layout: &Layout, center: El) -> El {
    let controls = window_controls(t, s, ed, cx, layout);
    let pane = el().key("canvas-island").grow(1.).min_w(0.).h_full().fill(t.canvas)
        .animated_changes().motion(rune::Spring::NONE).frame_motion(SLIDE).paint_order(1);
    let center = window_material::raised(t, pane, center.frame_motion(SLIDE));
    let mut panels = row().key("editor-panels").w_full().h_full().padding(GUTTER);
    if let Some(width) = layout.layers {
        panels = panels.child(layers(t, s, ed, width, layout.single_panel))
            .child(Sidebar::Layers.divider(t, width, layout.canvas));
    }
    panels = panels.child(center);
    if let Some(width) = layout.inspector {
        panels = panels.child(Sidebar::Inspector.divider(t, width, layout.canvas))
            .child(super::right_panel(t, ed, width));
    }
    el().key("editor-main").w_full().h_full()
        .child(panels)
        .child(controls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ThemeChoice;
    use crate::editor::Tool;

    fn editor(size: (f32, f32)) -> rune::Runtime<App> {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut rt = rune::Runtime::new(app, crate::view, size, rune::Env::default());
        rt.headless_chrome(rune::Chrome::DEFAULT, Some(rune::Titlebar::new(48.)), false);
        rt.frame(0.);
        rt.frame(0.016);
        rt
    }

    #[test]
    fn canvas_follows_appearance_and_keeps_custom_page_paint() {
        let mut rt = editor((1200., 800.));
        let canvas = |rt: &rune::Runtime<App>| rt.elements().into_iter()
            .find(|el| el.key.as_deref() == Some("canvas")).expect("canvas").fill;
        for (choice, system, dark) in [
            (ThemeChoice::Dark, false, true),
            (ThemeChoice::Light, true, false),
            (ThemeChoice::System, true, true),
            (ThemeChoice::System, false, false),
        ] {
            rt.set_system_dark(system);
            rt.update(|s, _| s.theme_choice = choice);
            rt.frame(0.016);
            let t = rt.state.view_theme.get();
            assert_eq!(t.dark, dark);
            assert_eq!(canvas(&rt), t.canvas);
            assert_eq!(canvas(&rt).r < 0.5, dark);
            assert_eq!(t.dot.r > t.canvas.r, dark);
            assert_eq!(t.float.r < 0.5, dark);
            assert!(rt.find("canvas/dots").is_some());
        }
        rt.update(|s, _| s.with_editor(|e, db| {
            e.transact(db, sheet_model::Transaction::new("Paint", vec![
                sheet_model::Operation::PageSetStage { page_id: None, color: Some("#0284c7".into()) },
            ]));
        }));
        rt.frame(0.016);
        assert!(rt.find("canvas/dots").is_none());
        rt.update(|s, _| s.theme_choice = ThemeChoice::Dark);
        rt.frame(0.016);
        assert_eq!(canvas(&rt), Color::srgb(0x0284c7));
    }

    #[test]
    fn corner_reveals_native_controls_and_docks_layers_without_a_title_row() {
        let mut rt = editor((1200., 800.));
        let view = |rt: &rune::Runtime<App>| rt.state.editor().expect("editor").viewport;
        let initial = view(&rt);
        assert_eq!(initial, [GUTTER, GUTTER, 1200. - GUTTER * 2., 800. - GUTTER * 2.]);
        for key in ["panel/left", "left-island", "right-island", "tabs/picker", "commit/open"] {
            assert!(rt.find(key).is_none(), "{key}");
        }
        assert_eq!(rt.chrome_insets().leading, 0.);
        let (zoom, top) = rt.find("zoom").expect("zoom");
        let (comments, y) = rt.find("panel/comments").expect("comments");
        assert!(zoom > 1000. && zoom < comments && top == y && top < 60.);
        let (x, y) = rt.find("toolbar").expect("toolbar");
        assert!((x - 600.).abs() <= 1. && y > 720.);
        // Hovering over the tab picker's resting position reveals the whole control strip,
        // while hovering just below the header strip leaves it hidden.
        rt.pointer_move(240., 76.);
        rt.frame(0.016);
        assert!(rt.find("tabs/picker").is_none() && rt.find("panel/left").is_none());
        rt.pointer_move(240., 30.);
        rt.frame(0.016);
        assert!(rt.chrome_insets().leading > 0.);
        assert!(rt.find("panel/left").is_some() && rt.find("tabs/picker").is_some());
        rt.pointer_move(44., 36.);
        rt.frame(0.016);
        assert!(rt.chrome_insets().leading > 0.);
        let (x, y) = rt.find("panel/left").expect("sidebar");
        assert!(y < 31.);
        assert!(rt.find("tabs/picker").is_some_and(|(tab, _)| tab > x));
        rt.pointer_move(x, y);
        rt.frame(0.016);
        assert_eq!(view(&rt), initial);
        rt.click("panel/left");
        rt.pointer_move(620., 440.);
        rt.frame(0.016);
        assert!(rt.find("layers").is_some() && rt.find("tabs").is_none());
        assert!(rt.find("tabs/picker").is_none());
        assert!(view(&rt)[0] > 240. && view(&rt)[1] == GUTTER);
        rt.click("panel/left");
        rt.pointer_move(620., 440.);
        rt.frame(0.016);
        assert_eq!(rt.chrome_insets().leading, 0.);
        assert_eq!(view(&rt), initial);
        rt.pointer_down(440., 7.);
        rt.pointer_move(470., 28.);
        assert_eq!(rt.take_titlebar_action(), Some(rune::TitlebarAction::Drag));
        rt.pointer_up(470., 28.);
    }

    #[test]
    fn tab_menu_stays_anchored_and_switches_without_opening_layers() {
        let mut rt = editor((1200., 800.));
        let original = rt.state.editor().expect("editor").design.id.clone();
        let open = |rt: &mut rune::Runtime<App>| {
            rt.pointer_move(34., 30.);
            rt.frame(0.016);
            rt.click("tabs/picker");
            rt.frame(0.016);
            rt.pointer_move(500., 240.);
            rt.frame(0.25);
            assert!(rt.find("tabs/picker").is_some() && rt.find("menu/panel").is_some());
            assert!(rt.find("left-island").is_none());
        };
        open(&mut rt);
        rt.click("menu/item/0/new");
        rt.frame(0.25);
        assert_eq!(rt.state.tab_order.len(), 2);
        assert_ne!(rt.state.editor().expect("new").design.id, original);
        let check_rows = |rt: &rune::Runtime<App>| {
            let elements = rt.elements();
            for (index, id) in rt.state.tab_order.iter().enumerate() {
                let key = format!("menu/item/{}/switch/{id}", index + 2);
                let row = elements.iter().find(|e| e.key.as_deref() == Some(&key)).expect("tab row");
                assert_eq!(row.role, "menuitemradio");
                assert_eq!(row.fill.a > 0., id == &rt.state.editor().expect("active").design.id);
            }
            let column = |shortcut: &str| {
                let [x, _, width, _] = elements.iter().find(|e| e.text.as_deref() == Some(shortcut))
                    .expect("tab shortcut").rect;
                (x, width)
            };
            assert_eq!(column("⌘1"), column("⌘2"));
        };
        open(&mut rt);
        check_rows(&rt);
        rt.click(&format!("menu/item/2/switch/{original}"));
        rt.frame(0.25);
        assert_eq!(rt.state.editor().expect("switched").design.id, original);
        open(&mut rt);
        check_rows(&rt);
        rt.click("menu/item/5/rename");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("design-name"));
    }

    #[test]
    fn rim_and_both_sidebars_share_one_full_strength_material() {
        let mut rt = editor((1200., 800.));
        let rim = ([0., 0., 1200., 800.], 1.);
        assert_eq!(rt.presented("window/rim"), Some(rim));
        crate::workflow_tests::show_layers(&mut rt);
        rt.click("panel/comments");
        rt.frame(0.04);
        assert_eq!(rt.presented("window/rim"), Some(rim));
        rt.frame(0.25);
        for dark in [true, false] {
            rt.set_system_dark(dark);
            rt.frame(0.25);
            let tint = rt.state.view_theme.get().vibrancy_tint;
            assert_eq!(tint.a, if dark { 0.46 } else { 0.92 });
            assert!(rt.find("left-island").is_some() && rt.find("right-island").is_some());
            assert_eq!(rt.presented("window/rim"), Some(rim));
            let materials = rt.system_materials();
            assert_eq!(materials.len(), 1);
            assert_eq!(materials[0].material, rune::SystemMaterial::Sidebar);
            assert_eq!(materials[0].opacity, 1.);
            assert_eq!(rt.presented("canvas").expect("opaque drawing surface").1, 1.);
        }
        rt.set_system_reduced_transparency(true);
        rt.frame(0.25);
        assert!(rt.system_materials().is_empty());
    }

    #[test]
    fn home_welcome_and_settings_keep_the_editor_rim() {
        let mut rt = editor((1200., 800.));
        let material = rt.system_materials()[0].id;
        let canvas = rt.presented("canvas-island").expect("canvas");
        crate::workflow_tests::show_layers(&mut rt);
        rt.frame(0.25);
        let lights = rt.core().headless_chrome_current().traffic_light_rects();
        rt.click("titlebar/home");
        rt.frame(0.25);
        assert_eq!(rt.presented("home/surface"), Some(canvas));
        assert_eq!(rt.system_materials()[0].id, material);
        assert_eq!(rt.core().headless_chrome_current().traffic_light_rects(), lights);
        rt.click("settings");
        rt.frame(0.25);
        assert!(rt.find("settings/dialog").is_some());
        assert_eq!(rt.system_materials()[0].id, material);
        rt.click("settings/close");
        rt.frame(0.25);
        rt.update(|s, tx| s.open_onboarding(tx));
        rt.frame(0.016);
        rt.frame(0.25);
        assert_eq!(rt.presented("welcome/stage").expect("welcome").0, canvas.0);
        assert_eq!(rt.system_materials()[0].id, material);
    }

    #[test]
    fn native_buttons_stay_in_the_pill_and_clear_of_home_search_at_every_scale() {
        for scale in [0.8, 1., 1.5] {
            let mut rt = editor((960., 620.));
            rt.update(|s, _| s.prefs.ui_scale = scale);
            rt.frame(0.016);
            rt.pointer_move(40., 40.);
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.016);
            // AppKit positions the lights in window points, Rune lays out the
            // controls in zoomed view points.
            let lights = rt.core().headless_chrome_current().traffic_light_rects().expect("traffic lights");
            let controls = rt.elements();
            let rect = |key: &str| controls.iter().find(|el| el.key.as_deref() == Some(key))
                .expect("control").rect.map(|v| v * scale);
            let [x, y, width, height] = rect("editor/lights");
            for [left, top, w, h] in lights {
                assert!(left >= x + 4. && top >= y + 4.);
                assert!(left + w <= x + width - 4. && top + h <= y + height - 4.);
            }
            assert!(x + width < rect("panel/left")[0]);
            rt.update(|s, _| s.close_editor());
            rt.frame(0.016);
            let search = rt.elements().into_iter().find(|el| el.key.as_deref() == Some("search")).expect("search");
            let [left, top, _, height] = search.rect.map(|v| v * scale);
            let [green, y, w, h] = lights[2];
            assert!(left >= green + w + 8.);
            assert!((top + height / 2. - y - h / 2.).abs() < 1.);
        }
    }

    #[test]
    fn only_layers_refits_an_overview_and_both_preserve_manual_zoom() {
        let mut rt = editor((1200., 800.));
        rt.update(|s, _| s.with_editor(|e, db| {
            e.add_frame(db, 1800., 720., "Desktop");
            e.select(None);
            e.fit();
        }));
        rt.frame(0.016);
        let camera = |rt: &rune::Runtime<App>| {
            let ed = rt.state.editor().expect("editor");
            (ed.pan, ed.zoom)
        };
        let original = camera(&rt);
        rt.click("panel/comments");
        rt.frame(0.25);
        assert_eq!(camera(&rt), original);
        rt.click("panel/close");
        rt.frame(0.25);
        assert_eq!(camera(&rt), original);
        crate::workflow_tests::show_layers(&mut rt);
        assert!(camera(&rt).1 < original.1);
        rt.click("panel/left");
        rt.frame(0.016);
        assert_eq!(camera(&rt), original);
        rt.click("zoom/in");
        rt.frame(0.016);
        let manual = camera(&rt);
        assert!(manual.1 > original.1);
        rt.click("panel/comments");
        rt.frame(0.016);
        assert_eq!(camera(&rt), manual);
    }

    #[test]
    fn selection_animates_the_canvas_edge_without_moving_the_drawing_or_tools() {
        let mut rt = editor((1200., 800.));
        rt.update(|s, _| s.with_editor(|e, db| {
            e.add_rect(db, [80., 80., 100., 100.]);
            e.select(None);
            e.set_camera([0., 0.], 1.);
        }));
        rt.frame(0.25);
        let width = |rt: &rune::Runtime<App>| rt.presented("canvas-island").expect("canvas edge").0[2];
        let full = width(&rt);
        rt.pointer_down(124., 124.);
        rt.frame(0.016);
        assert!((rt.find("toolbar").expect("toolbar on press").0 - 600.).abs() < 1.);
        rt.pointer_up(124., 124.);
        rt.frame(0.04);
        let mid = width(&rt);
        assert!((rt.find("toolbar").expect("toolbar mid-animation").0 - 600.).abs() < 1.);
        rt.frame(0.25);
        let open = width(&rt);
        assert!(open < mid && mid < full, "open {open}, mid {mid}, full {full}");
        assert_eq!(rt.state.editor().expect("editor").pan, [0., 0.]);
        assert!((rt.find("toolbar").expect("toolbar").0 - 600.).abs() < 1.);
        rt.click("panel/close");
        rt.frame(0.016);
        rt.frame(0.04);
        assert!(width(&rt) > open && width(&rt) < full);
        assert!((rt.find("toolbar").expect("toolbar during dismissal").0 - 600.).abs() < 1.);
        rt.frame(0.25);
        assert_eq!(width(&rt), full);
    }

    #[test]
    fn inspector_only_brings_a_fully_hidden_selection_into_view_after_release() {
        let mut rt = editor((1200., 800.));
        rt.poll = Some(crate::poll);
        rt.update(|s, _| s.with_editor(|e, db| {
            e.add_rect(db, [1020., 80., 100., 100.]);
            e.select(None);
            e.set_camera([0., 0.], 1.);
        }));
        rt.frame(0.25);
        rt.pointer_down(1060., 124.);
        rt.frame(0.016);
        rt.frame(0.04);
        assert_eq!(rt.state.editor().expect("held").pan, [0., 0.]);
        rt.pointer_up(1060., 124.);
        rt.frame(0.016);
        rt.frame(0.1);
        let mid = rt.state.editor().expect("moving").pan[0];
        rt.frame(0.25);
        let ed = rt.state.editor().expect("released");
        assert!(ed.pan[0] < mid && mid < 0., "pan {:?}, mid {mid}", ed.pan);
        assert!((1120. + ed.pan[0] - (ed.viewport[2] - 20.)).abs() < 1.);
        assert_eq!((ed.zoom, ed.pan[1]), (1., 0.));
    }

    #[test]
    fn comments_and_selection_share_the_right_panel_at_both_window_sizes() {
        for size in [(640., 413.), (1440., 900.)] {
            let mut rt = editor(size);
            rt.click("panel/comments");
            rt.frame(0.016);
            assert!(rt.find("comments").is_some());
            assert_eq!(rt.state.editor().expect("editor").tool, Tool::Select);
            rt.click("panel/comments");
            rt.frame(0.016);
            assert!(rt.find("right-island").is_none());
            rt.update(|s, _| s.with_editor(|e, db| {
                e.add_rect(db, [80., 80., 100., 100.]);
                e.select(None);
                e.set_camera([0., 0.], 1.);
            }));
            rt.frame(0.016);
            for _ in 0..2 {
                rt.pointer_down(124., 124.);
                rt.pointer_up(124., 124.);
                rt.frame(0.016);
                assert!(rt.find("selection-settings").is_some(), "{size:?}");
                rt.click("panel/close");
                rt.frame(0.016);
                assert!(rt.find("right-island").is_none());
                assert!(rt.state.editor().expect("editor").selected.is_some());
            }
            crate::workflow_tests::show_layers(&mut rt);
            let layers = rt.elements().into_iter().find(|el| el.key.as_deref() == Some("layers")).expect("layers");
            assert!(layers.rect[3] >= super::super::LAYER_ROW, "{size:?} {:?}", layers.rect);
            rt.click("tool/comment");
            rt.frame(0.016);
            assert!(rt.find("comments").is_some() && rt.find("comments/markup").is_some());
            assert_eq!(rt.find("left-island").is_some(), size.0 > 1000.);
            rt.click("panel/close");
            rt.frame(0.016);
            assert_eq!(rt.state.editor().expect("editor").tool, Tool::Select);
            assert!(rt.find("left-island").is_some());
        }
    }

    #[test]
    fn long_page_lists_leave_a_layer_visible_at_maximum_interface_size() {
        let mut rt = editor((960., 620.));
        rt.update(|s, _| {
            s.prefs.ui_scale = 1.5;
            s.with_editor(|e, db| {
                for _ in 0..5 { e.add_page(db); }
                e.add_frame(db, 200., 100., "Desktop");
                e.select(None);
            });
        });
        rt.frame(0.016);
        crate::workflow_tests::show_layers(&mut rt);
        rt.click("layers/find");
        rt.frame(0.016);
        let controls = rt.elements();
        let rect = |key: &str| controls.iter().find(|el| el.key.as_deref() == Some(key)).expect("control").rect;
        for (above, below) in [("pages", "layer-search/well"), ("layer-search/well", "layers"), ("layers", "components/resize")] {
            let [_, y, _, height] = rect(above);
            assert!(height >= super::super::LAYER_ROW, "{above} height {height}");
            assert!(y + height <= rect(below)[1] + 1., "{above} overlaps {below}");
        }
    }
}
