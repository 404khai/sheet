//! One frosted window behind the drawing surface. The sidebars tint that
//! same material and fade into the rim around the canvas corners.

use std::f32::consts::FRAC_PI_2;
use rune::{Color, Cx, El, Pixels, Tx, col, el, row};

use super::{GUTTER, RULER, Sidebar, sidebars::{self, Layout, MIN_CANVAS}};
use crate::App;
use crate::editor::{Editor, LeftTab, RightTab};
use crate::theme::{Theme, control, mo};
use crate::widgets::Felt;
use crate::window_material::{self, HEADER};

pub(super) const CONTROL: f32 = 34.;
const INSET: f32 = 10.;
const GAP: f32 = 8.;
const PILL: f32 = 30.;
/// Height of the Design and Live switch.
const MODE: f32 = 32.;
pub(super) const SLIDE: rune::Curve = rune::Curve::tween(0.23, rune::Easing::cubic(0.22, 0.72, 0.22, 1.));

/// Focus already compensates for the sidebar offset in window coordinates.
/// A second slide on an ancestor would move the frame twice.
pub(super) fn canvas_slide(ed: &Editor) -> rune::Anim {
    if ed.focus_motion.is_some() { rune::Anim::INSTANT } else { rune::Anim::new(SLIDE) }
}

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
    if ed.presenting() || ed.stage_rgba().is_some() || (ed.pixel_grid && ed.zoom >= super::PIXEL_GRID_ZOOM) {
        return None;
    }
    // The scale stays between 1/√2 and √2. A tile and a half before the
    // origin and 1.5 viewports after it cover the live offset at every zoom.
    Some(DOT.with(|dot| el().key("canvas/dots").absolute(0., 0.).w_frac(1.5).h_frac(1.5)
        .live_offset(&ed.dot_offset).live_scale(&ed.dot_scale).origin(0., 0.).inert().a11y_hidden()
        .child(el().pin(Some(-36.), Some(-36.), Some(0.), Some(0.)).pixels_tile(dot, [24.; 2]).pixels_tint(t.dot))))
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
        let underlay = el().key("panel/tint").pin(left, edge, right, edge).inert().linear_gradient(angle, [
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

fn sidebar_button(t: &Theme, side: Sidebar, open: bool, help: &str) -> El {
    let icon = rune::icon(&crate::icons::solid::SIDEBAR, 18.).color(if open { t.selection } else { t.ink });
    let (key, icon) = match side {
        Sidebar::Layers => ("panel/left", icon),
        Sidebar::Inspector => (if open { "panel/close" } else { "panel/right" }, icon.scale_xy(-1., 1.)),
    };
    let button = el().key(key).size(CONTROL, CONTROL).center().label(help).help(help)
        .checked(open).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .child(icon);
    control(t, button, 10.).hover_brightness(1.12)
}

fn inspector_button(t: &Theme, ed: &Editor, open: bool) -> El {
    let waiting = !open && super::comments_label(ed).1;
    let help = if open { tr!("Hide inspector") } else if waiting { tr!("Show inspector · Comments need a reply") } else { tr!("Show inspector") };
    sidebar_button(t, Sidebar::Inspector, open, help)
        .children(waiting.then(|| el().absolute(24., 4.).size(6., 6.).radius(3.).fill(t.selection)))
        .on_press(move |s: &mut App| {
            if open { close_inspector(s); } else { super::open_right(s, RightTab::Design); }
        })
}

/// The Design and Live switch drops to a row of its own where the title and zoom need the first.
fn mode_stacks(ed: &Editor, layout: &Layout) -> bool {
    (ed.live_canvas || ed.has_playable_frames())
        && layout.canvas < (if layout.layers.is_none() { 350. } else { 210. }) + super::preview::MODE_WIDTH + crate::agent_motion::badges_width(ed)
}

pub(super) fn canvas_controls(t: &Theme, s: &App, ed: &Editor, layout: &Layout, center: El) -> El {
    let top = (HEADER - CONTROL) * 0.5 + if ed.rulers { RULER } else { 0. };
    let mode = super::preview::mode_switch(t, ed);
    let stack = mode_stacks(ed, layout);
    let available = layout.canvas - 190. - if mode.is_some() && !stack { super::preview::MODE_WIDTH + GAP } else { 0. }
        - if layout.layers.is_none() { 120. } else { 0. };
    let mut tools = row().key("canvas/controls").pin(None, Some(top), Some(INSET), None).frame_motion(SLIDE)
        .gap(GAP).items_center();
    let mut center = center;
    if stack {
        center = center.children(mode.map(|button| button.pin(None, Some(top + CONTROL + GAP), Some(INSET), None)));
    } else {
        tools = tools.children(mode);
    }
    let tools = tools
        .children(crate::agent_motion::badges(t, ed, available))
        .child(super::zoom_pill(t, ed, &s.prefs.shortcuts))
        .children(layout.inspector.is_none().then(|| inspector_button(t, ed, layout.floating.is_some())));
    center.child(tools)
        .children(layout.floating.map(|width| inspector_card(t, s, ed, width, layout.canvas, top + CONTROL + GAP + if stack { MODE + GAP } else { 0. })))
}

/// Keep the tool strip centred on the window until a sidebar would cover it.
pub(super) fn dock(dock: El, layout: &Layout) -> El {
    let side = |width: Option<f32>| width.map_or(0., |w| w + GUTTER);
    let room = (layout.canvas - MIN_CANVAS).max(0.);
    let inset = (side(layout.inspector) - side(layout.layers)).clamp(-room, room);
    dock.pl(GAP + inset.max(0.)).pr(GAP + (-inset).max(0.))
}

fn inspector_tabs(t: &Theme, ed: &Editor) -> El {
    let mut buttons = sidebars::tabs("right-tabs", tr!("Inspector"));
    for (tab, key, name, glyph) in [
        (RightTab::Design, "right-tabs/design", tr!("Design"), "sliders"),
        (RightTab::Comments, "right-tabs/comments", tr!("Comments"), "comment"),
        (RightTab::History, "right-tabs/history", tr!("History"), "history"),
        (RightTab::Export, "right-tabs/export", tr!("Export"), "arrow-up-right"),
    ] {
        if tab == RightTab::Export && !ed.can_export_selection() { continue; }
        let on = ed.right == tab;
        let mut button = sidebars::tab(t, "right-tabs/pill", key, glyph, name, on);
        if tab == RightTab::Comments && !on {
            let (title, waiting) = super::comments_label(ed);
            button = button.label(title.clone()).help(title)
                .children(waiting.then(|| el().pin(None, Some(3.), Some(4.), None).size(5., 5.).radius(2.5).fill(t.selection)));
        }
        buttons = buttons.child(button.on_press(move |s: &mut App| {
            if !on { super::open_right(s, tab); }
        }));
    }
    buttons
}

fn inspector_card(t: &Theme, s: &App, ed: &Editor, width: f32, canvas: f32, top: f32) -> El {
    let card = col().key("right-island").w_full().shrink().min_h(0.).pt(9.).pb(5.).hit().clip_rounded(24.)
        .animated_changes().motion(rune::Spring::NONE).frame_motion(sidebars::SWITCH)
        .transition(rune::Transition::offset(0., -5.).combined(rune::Transition::opacity()))
        .transition_motion(sidebars::SWITCH, mo::FADE_OUT).enter_in_instant()
        .child(inspector_tabs(t, ed).w_full().px(9.))
        .child(super::right_content(t, ed, &s.prefs.shortcuts))
        .child(Sidebar::Inspector.divider(t, width, canvas - width).absolute(0., 0.));
    col().key("inspector-card").pin(None, Some(top), Some(INSET), Some(76.)).w(width)
        .child(control(t, card, 24.).fill(t.float.mix(t.canvas, 0.42)))
}

pub(super) fn inspector(t: &Theme, ed: &Editor, width: f32, content: El) -> El {
    let header = row().w_full().h(HEADER).pl(10.).pr(INSET).items_center().gap(GAP).window_drag()
        .child(inspector_tabs(t, ed).grow(1.).min_w(0.))
        .child(inspector_button(t, ed, true));
    panel(t, Sidebar::Inspector, width, col().child(header).child(content))
}

fn layers(t: &Theme, s: &App, ed: &Editor, width: f32, layout: &Layout, blur_allowed: bool) -> El {
    // Leave the leading part of the header to the native window controls.
    let header = row().w_full().h(HEADER).pr(8.).gap(4.).items_center().window_drag()
        .child(el().grow(1.))
        .child(super::home_button(t));
    let page = super::page_button(t, ed, layout.floating.is_none())
        .unwrap_or_else(|| el().size(28., 28.).center().child(crate::icons::icon("file", 14., t.muted_fg)));
    let body = col()
        .child(header)
        .child(el().w_full().min_h(0.).grow(1.).child(super::left_panel(t, s, ed, width, Some(page), blur_allowed)));
    panel(t, Sidebar::Layers, width, body)
}

fn toggle_layers(s: &mut App, tx: &mut Tx, open: bool) {
    let Some(ed) = s.editor_mut() else { return };
    ed.left_open = !open;
    ed.prefer_layers = !open;
    if open {
        ed.sync_shaders();
    } else if ed.left != LeftTab::Chat {
        ed.set_left(LeftTab::Layers);
        if let Some(id) = ed.selected.clone() { super::navigation::reveal_row(ed, &id, tx); }
    }
}

/// Where the sidebar toggle and the path go, in window points.
struct Corner {
    fullscreen: bool,
    /// Top of the traffic lights and the path beside them.
    top: f32,
    button: [f32; 2],
    path: [f32; 2],
    /// Room for the path.
    available: f32,
    /// The path has a row of its own under the traffic lights.
    wrap: bool,
}

impl Corner {
    fn new(ed: &Editor, cx: &Cx<App>, layout: &Layout, scale: f32) -> Self {
        let origin = window_material::LIGHT_CENTER_X - PILL / 2.;
        let open = layout.layers.is_some();
        let fullscreen = cx.is_full_screen();
        let top = GUTTER + (HEADER - PILL) * 0.5;
        let top = if open { top } else { top.max(cx.full_screen_top_inset() + GAP) };
        // The tab picker follows the corner onto the canvas when Layers is open.
        // Wrap beneath the traffic lights if the zoom controls would crowd it.
        let lights = PILL + 2. * rune::Chrome::TRAFFIC_PITCH / scale;
        let button_x = if fullscreen { origin } else { origin + lights + GAP };
        let canvas_x = GUTTER + layout.layers.map_or(0., |w| w + GUTTER);
        let leading = if open { canvas_x + GAP } else { button_x + CONTROL + GAP };
        let agents = crate::agent_motion::badges_width(ed);
        let available = canvas_x + layout.canvas - leading - 182. - if ed.live_canvas || ed.has_playable_frames() { super::preview::MODE_WIDTH + GAP } else { 0. }
            - if agents > 0. { agents + GAP } else { 0. };
        let wrap = available < 156.;
        // The switch between Design and Live can be on that row too.
        let row = if mode_stacks(ed, layout) { layout.canvas - INSET - super::preview::MODE_WIDTH - 2. * GAP } else { f32::INFINITY };
        Self {
            fullscreen, top, wrap,
            button: [button_x, top + (PILL - CONTROL) * 0.5],
            path: if wrap { [canvas_x + GAP, top + PILL + GAP + 4.] } else { [leading, top] },
            available: if wrap { row.min(176.) } else { available },
        }
    }
}

/// How far down the canvas its top controls reach, the path included while it is hidden.
pub(super) fn controls_bottom(ed: &Editor, cx: &Cx<App>, layout: &Layout, scale: f32) -> f32 {
    let tools = (HEADER - CONTROL) * 0.5 + CONTROL + if ed.rulers { RULER } else { 0. }
        + if mode_stacks(ed, layout) { GAP + MODE } else { 0. };
    tools.max(Corner::new(ed, cx, layout, scale).path[1] + PILL - GUTTER)
}

/// The hot area stays mounted over the corner without capturing canvas presses.
/// AppKit owns the traffic lights, including their hit targets and fullscreen behaviour.
fn window_controls(t: &Theme, s: &App, ed: &Editor, cx: &mut Cx<App>, layout: &Layout) -> El {
    let open = layout.layers.is_some();
    let playing = ed.presenting();
    let scale = s.prefs.ui_scale;
    let origin = window_material::LIGHT_CENTER_X - PILL / 2.;
    let Corner { fullscreen, top, button: [button_x, button_y], path: [tab_x, tab_y], available, wrap } = Corner::new(ed, cx, layout, scale);
    let picking = s.prefs.always_show_title_bar || s.editor_corner_hovered || crate::breadcrumb::picking(s) || ed.name_edit.is_some();
    let show = open || picking || playing;
    let width = PILL + 2. * rune::Chrome::TRAFFIC_PITCH / scale;
    cx.set_titlebar(window_material::titlebar(scale, top + PILL / 2.).controls(show || fullscreen));

    let path = crate::breadcrumb::Fit::new(s, ed, available);
    // Cover the entire top-left control strip (traffic lights, sidebar button, and tab picker)
    // so hovering any control's resting position reveals the strip without reaching deep into
    // the canvas. When narrow windows wrap the tab picker onto a second row, keep the resting
    // hot zone on the top row and expand downward only while already revealed.
    let (hot_w, hot_h) = if playing {
        (origin + width, top + PILL)
    } else if wrap && !picking {
        ((button_x + CONTROL).max(tab_x + path.width), button_y + CONTROL)
    } else {
        (tab_x + path.width, (tab_y + PILL).max(button_y + CONTROL))
    };
    let mut corner = el().key("editor/corner").absolute(0., 0.)
        // The hover zone overlaps the top ruler. Let wheels reach the canvas below both.
        .size(hot_w + GAP, hot_h + 12.).wheel_passes_below()
        .on_hover_change(|s: &mut App, inside, _| s.editor_corner_hovered = inside);
    if !show { return corner; }
    if !fullscreen {
        let mut lights = el().key("editor/lights").absolute(origin, top).size(width, PILL).window_drag().a11y_hidden()
            .animated_changes().transition(rune::Transition::opacity()).transition_motion(mo::FADE_IN, mo::FADE_OUT);
        // AppKit supplies these in a real window. Its buttons stay the same size at every UI zoom.
        if s.headless {
            let size = rune::Chrome::TRAFFIC_LIGHT / scale;
            let inset = (PILL - size) / 2.;
            let buttons = [("lights/close", 0xff5f57), ("lights/minimize", 0xfebc2e), ("lights/zoom", 0x28c840)];
            for (i, (key, rgb)) in buttons.into_iter().enumerate() {
                let x = inset + i as f32 * rune::Chrome::TRAFFIC_PITCH / scale;
                lights = lights.child(el().key(key).absolute(x, inset).size(size, size)
                    .radius(size / 2.).fill(Color::srgb(rgb)).inert());
            }
        }
        corner = corner.child(control(t, lights, PILL / 2.));
    }
    if playing { return corner; }
    let help = if open { tr!("Hide layers") } else { tr!("Show layers") };
    let button = sidebar_button(t, Sidebar::Layers, open, help).absolute(button_x, button_y)
        .animated_changes().transition(rune::Transition::opacity()).transition_motion(mo::FADE_IN, mo::FADE_OUT)
        .on_press(move |s: &mut App, tx: &mut Tx| toggle_layers(s, tx, open));
    corner.child(button)
        .children(picking.then(|| {
            let pill = row().absolute(tab_x, tab_y).h(PILL).items_center()
                .animated_changes().frame_motion(SLIDE)
                .transition(rune::Transition::offset(0., -4.).combined(rune::Transition::opacity()))
                .transition_motion(mo::ENTER, mo::FADE_OUT).enter_in_instant();
            crate::breadcrumb::view(t, s, ed, control(t, pill, PILL / 2.), &path)
        }))
}

pub(super) fn workspace(t: &Theme, s: &App, ed: &Editor, cx: &mut Cx<App>, layout: &Layout, center: El) -> El {
    let controls = window_controls(t, s, ed, cx, layout);
    let pane = el().key("canvas-island").grow(1.).min_w(0.).h_full().fill(t.canvas)
        .animated_changes().motion(rune::Spring::NONE).frame_motion(canvas_slide(ed)).paint_order(1);
    let center = window_material::raised(t, pane, center.frame_motion(canvas_slide(ed)));
    let mut panels = row().key("editor-panels").w_full().h_full().padding(GUTTER);
    if let Some(width) = layout.layers {
        panels = panels.child(layers(t, s, ed, width, layout, super::blur_allowed(cx)))
            .child(Sidebar::Layers.divider(t, width, layout.canvas));
    }
    panels = panels.child(center);
    if let Some(width) = layout.inspector {
        panels = panels.child(Sidebar::Inspector.divider(t, width, layout.canvas))
            .child(super::right_panel(t, ed, &s.prefs.shortcuts, width));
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
    fn active_and_background_designs_and_their_pages_show_live_work() {
        use sheet_server::{Agent, AgentKind, presence::{Intent, Target}};
        let mut rt = editor((1160., 800.));
        let first = rt.state.editor().expect("first tab").design.id.clone();
        rt.update(|app, _| {
            app.create();
            app.with_editor(|ed, db| {
                ed.add_page(db);
                ed.set_page(None);
                ed.pages_expanded = true;
                ed.left_open = true;
            });
        });
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        let ed = rt.state.editor().expect("second tab");
        let current = ed.design.id.clone();
        let page = ed.doc.pages()[1].id.clone().expect("second page");
        let presence = rt.state.presence.clone();
        let agent = Agent { chat: None, session: "c".into(), kind: AgentKind::Claude, name: "Claude".into() };
        presence.begin(&current, &agent, "writeHtml", &[], Some(Intent {
            page: Some(page.clone()), target: Target::Canvas,
        }));
        rt.frame(0.016);
        rt.frame(0.25);
        assert!(rt.find(&format!("dither/tab/{current}")).is_some());
        assert!(rt.find(&format!("dither/page/{page}")).is_some());
        assert!(rt.find("dither/page/main").is_none());
        rt.click("tabs/picker");
        rt.frame(0.25);
        assert!(rt.find(&format!("dither/picker/{current}")).is_some());
        let other = format!("dither/picker/{first}");
        assert!(rt.find(&other).is_none());
        presence.begin(&first, &agent, "createFrame", &[], None);
        rt.frame(0.016);
        assert!(rt.find(&other).is_some());
        presence.finish(&first, &agent.session);
        rt.frame(0.016);
        assert!(rt.find(&other).is_none());
        assert_eq!(rt.state.editor().expect("still active").design.id, current);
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
    fn editor_title_bar_starts_visible_and_remembers_hover_mode() {
        let dir = tempfile::tempdir().expect("settings folder");
        let prefs = dir.path().join("settings.json");
        std::fs::write(&prefs, r#"{"theme":"dark"}"#).expect("existing preferences");
        let mut app = App::init_at(dir.path().join("sheet.db"), true);
        app.create();
        assert!(app.prefs.always_show_title_bar);
        let mut rt = rune::Runtime::new(app, crate::view, (1200., 900.), rune::Env::default());
        rt.frame(0.);
        rt.pointer_move(600., 400.);
        rt.frame(0.016);
        for key in ["editor/lights", "panel/left", "tabs/picker"] {
            assert!(rt.find(key).is_some(), "{key}");
        }
        rt.update(|s, _| s.open_settings());
        rt.frame(0.016);
        rt.click("settings/title-bar");
        rt.click("settings/close");
        rt.frame(0.25);
        assert!(!crate::settings::Prefs::load_at(&prefs).always_show_title_bar);
        assert!(rt.find("tabs/picker").is_none());
        assert!(rt.find("zoom").is_some());
        rt.pointer_move(140., 30.);
        rt.frame(0.016);
        assert!(rt.find("tabs/picker").is_some());
    }

    #[test]
    fn corner_reveals_native_controls_and_docks_layers_without_a_title_row() {
        let mut rt = editor((1200., 800.));
        rt.update(|s, _| s.prefs.always_show_title_bar = false);
        rt.frame(0.25);
        let view = |rt: &rune::Runtime<App>| rt.state.editor().expect("editor").viewport;
        let initial = view(&rt);
        assert_eq!(initial, [GUTTER, GUTTER, 1200. - GUTTER * 2., 800. - GUTTER * 2.]);
        for key in ["panel/left", "left-island", "right-island", "tabs/picker", "commit/open"] {
            assert!(rt.find(key).is_none(), "{key}");
        }
        assert_eq!(rt.chrome_insets().leading, 0.);
        let (zoom, top) = rt.find("zoom").expect("zoom");
        let (inspector, y) = rt.find("panel/right").expect("inspector");
        assert!(zoom > 1000. && zoom < inspector && top == y && top < 60.);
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
        let controls = rt.elements();
        let button = |key: &str| controls.iter().find(|el| el.key.as_deref() == Some(key)).expect("sidebar toggle");
        let (left, right) = (button("panel/left"), button("panel/right"));
        assert_eq!(left.radius, right.radius);
        assert!(left.radius < left.rect[2] / 2.);
        assert_eq!(left.rect[1..], right.rect[1..]);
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
        rt.click("panel/right");
        rt.frame(0.25);
        assert!(rt.find("page-settings").is_some());
        assert_eq!(rt.presented("window/rim"), Some(rim));
        rt.click("right-tabs/comments");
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
    fn cpu_only_mac_can_insert_a_shader_and_return_home_to_a_thumbnail() {
        // Exercise Rune's CPU-only path without changing the other tests' environment.
        if std::env::var("RUNE_CPU_FIRST").as_deref() != Ok("only") {
            let status = std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args(["--exact", std::thread::current().name().expect("test name")])
                .env("RUNE_CPU_FIRST", "only")
                .status().expect("run the CPU-only test");
            assert!(status.success());
            return;
        }

        let dir = tempfile::tempdir().expect("library");
        let mut app = App::init_at(dir.path().join("designs.db"), true);
        app.with_home(|home, _| home.on_previews_ready(|| {}));
        app.create();
        app.with_editor(|ed, db| ed.add_rect(db, [0., 0., 100., 100.]));
        let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
        rt.frame(0.);
        crate::workflow_tests::show_layers(&mut rt);
        rt.click("left-tabs/shaders");
        rt.frame(0.25);
        assert!(rt.state.editor().expect("editor").shader_frames.is_empty());
        rt.click("shader/mesh-gradient");
        rt.frame(0.25);
        let ed = rt.state.editor().expect("editor");
        let id = ed.design.id.clone();
        assert!(sheet_shaders::is_shader(ed.selected.as_ref().and_then(|id| ed.doc.nodes.get(id))));
        assert!(ed.shader_frames.is_empty());

        rt.click("titlebar/home");
        rt.frame(0.25);
        let crate::Screen::Home(home) = &mut rt.state.screen else { panic!("expected Home") };
        home.settle_previews(rt.state.db.as_ref().expect("library"));
        let Some(crate::home::Preview::Image(pixels)) = home.previews[&id].preview.as_deref() else { panic!("expected thumbnail") };
        assert!(pixels.rgba().chunks_exact(4).any(|p| p[3] > 0));
        assert!(sheet_shaders::gpu::offscreen_gpu().is_err());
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
            for (key, [left, top, w, h]) in ["lights/close", "lights/minimize", "lights/zoom"].into_iter().zip(lights) {
                assert!(left >= x + 4. && top >= y + 4.);
                assert!(left + w <= x + width - 4. && top + h <= y + height - 4.);
                let [sx, sy, sw, sh] = rect(key);
                assert!((sx - left).abs() < 1. && (sy - top).abs() < 1., "{key} at scale {scale}");
                assert!((sw - w).abs() < 1. && (sh - h).abs() < 1.);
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
        rt.click("panel/right");
        rt.frame(0.25);
        assert_eq!(camera(&rt), original);
        rt.click("right-tabs/comments");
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
        rt.click("panel/right");
        rt.frame(0.25);
        assert_eq!(camera(&rt), manual);
        rt.click("right-tabs/comments");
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
            let viewport = rt.state.editor().expect("editor").viewport;
            rt.click("panel/right");
            rt.frame(0.25);
            assert_eq!(rt.state.editor().expect("editor").viewport, viewport);
            assert!(rt.find("page-settings").is_some() && rt.find("comments").is_none());
            let ([x, y, w, h], _) = rt.presented("right-island").expect("page inspector");
            assert!(x > size.0 / 2. && x + w < size.0 && y > CONTROL && y + h < size.1 - 64.);
            rt.click("right-tabs/comments");
            rt.frame(0.016);
            assert!(rt.find("comments").is_some());
            assert_eq!(rt.state.editor().expect("editor").tool, Tool::Select);
            rt.click("panel/close");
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
                rt.click("panel/right");
                rt.frame(0.25);
                assert!(rt.find("selection-settings").is_some() && rt.find("page-settings").is_none());
                rt.click("panel/close");
                rt.frame(0.25);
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
    fn page_controls_follow_the_visible_inspector_and_tabs_respect_reduced_motion() {
        for size in [(640., 413.), (1440., 900.)] {
            let mut rt = editor(size);
            rt.set_system_reduced_motion(true);
            rt.click("panel/right");
            rt.frame(0.016);
            assert!(rt.find("page-settings").is_some());
            crate::workflow_tests::show_layers(&mut rt);
            let wide = size.0 > 1000.;
            assert_eq!(rt.find("page-settings").is_some(), wide);
            rt.click("titlebar/page");
            rt.frame(0.016);
            assert_eq!(rt.find("page-settings").is_some(), !wide);
            if wide {
                rt.click("titlebar/page");
                rt.frame(0.016);
            }
            let (original, _) = rt.presented("right-tabs").expect("inspector tabs");
            assert!(rt.find("right-tabs/export").is_none());
            for tab in ["comments", "history", "design"] {
                let key = format!("right-tabs/{tab}");
                rt.click(&key);
                rt.frame(0.016);
                let (tabs, _) = rt.presented("right-tabs").expect("inspector tabs");
                assert_eq!(tabs, original);
                let (pill, opacity) = rt.presented("right-tabs/pill").expect("selected tab");
                let (button, _) = rt.presented(&key).expect("tab");
                assert_eq!(pill, button);
                assert_eq!(opacity, 1.);
                if tab == "comments" {
                    assert!(rt.presented("comments").expect("comments body").0[3] > 60.);
                }
            }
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
        for (above, below) in [("pages", "layer-search/well"), ("layer-search/well", "layers"), ("layers", "components/open")] {
            let [_, y, _, height] = rect(above);
            assert!(height >= super::super::LAYER_ROW, "{above} height {height}");
            assert!(y + height <= rect(below)[1] + 1., "{above} overlaps {below}");
        }
    }
}
