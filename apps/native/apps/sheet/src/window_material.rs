//! One window-sized material stays in place across Home, the editor and their overlays.

use rune::{El, MaterialParams, SystemMaterial, el};
use crate::theme::Theme;

pub(crate) const GUTTER: f32 = if cfg!(target_os = "macos") { 8. } else { 10. };
pub(crate) const HEADER: f32 = if cfg!(target_os = "macos") { 42. } else { 48. };
/// AppKit rounds the window by 16 points; the inset pane shares that centre.
#[cfg(target_os = "macos")]
pub(crate) const RADIUS: f32 = 16. - GUTTER;

pub(crate) fn window(t: &Theme, content: El) -> El {
    let screen = el().w_full().h_full();
    // Keep the content at the same depth when the user toggles vibrancy.
    let screen = if t.vibrant_window() {
        // Fading a native view mixes sharp desktop detail back into the blur.
        // Keep it at full strength and tint only the inset surfaces above it.
        let material = if t.dark { MaterialParams::new() }
            else { MaterialParams::new().macos_material(rune::MacVisualEffectMaterial::FullScreenUi) };
        let rim = el().key("window/rim").absolute(0., 0.).w_full().h_full().inert()
            .fill(t.background.alpha(0.7)).system_material_with(SystemMaterial::Sidebar, material);
        screen.child(rim)
    } else {
        screen.fill(t.background)
    };
    let screen = screen.child(content);
    #[cfg(target_os = "macos")]
    let screen = screen.child(el().key("window/drag").absolute(0., 0.).w_full().h(GUTTER + 4.).window_drag());
    screen
}

/// Clip the contents separately so the soft shadow can extend into the rim.
#[cfg(target_os = "macos")]
pub(crate) fn raised(t: &Theme, pane: El, content: El) -> El {
    pane.radius(RADIUS).continuous_corners().shadow_outside()
        .box_shadow(rune::Shadow { x: 0., y: 3., blur: 12., spread: -2., color: t.shadow, inset: false })
        .child(content.w_full().h_full().radius(RADIUS).continuous_corners().clip_rounded(RADIUS))
}

// The traffic lights stay in the same place when switching screens. AppKit
// takes physical window points while the rest of the header scales with the UI.
#[cfg(target_os = "macos")]
pub(crate) const LIGHT_CENTER_X: f32 = GUTTER + 23.;

#[cfg(target_os = "macos")]
pub(crate) fn titlebar(scale: f32, center_y: f32) -> rune::Titlebar {
    let light = rune::Chrome::TRAFFIC_LIGHT;
    let x = (LIGHT_CENTER_X * scale - light / 2.).round();
    let y = (center_y * scale - light / 2.).round();
    rune::Titlebar::new(2. * y + light).traffic_lights(x, y)
}

/// Reserve the lights' width immediately, even on the first frame after
/// leaving the editor, when the previous frame's chrome insets can be zero.
#[cfg(target_os = "macos")]
pub(crate) fn page_header(cx: &mut rune::Cx<crate::App>, scale: f32) -> f32 {
    cx.set_titlebar(titlebar(scale, GUTTER + HEADER / 2.));
    if cx.is_full_screen() { return 0.; }
    LIGHT_CENTER_X - GUTTER + (2. * rune::Chrome::TRAFFIC_PITCH + rune::Chrome::TRAFFIC_LIGHT / 2.) / scale
}
