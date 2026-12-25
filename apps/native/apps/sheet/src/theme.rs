//! Sheet's palette, light and dark, as Rune colours. Dark: #1C1C1C ground, #E5E5E5 text,
//! #A1A1A1 subtle text.

use rune::Color;
use rune::TextStyle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub canvas: Color,
    pub dot: Color,
    pub ink: Color,
    pub accent: Color,
    pub accent_fill: Color,
    pub accent_fg: Color,
    pub background: Color,
    pub surface: Color,
    pub surface_2: Color,
    pub well: Color,
    pub secondary: Color,
    pub muted_fg: Color,
    pub hover: Color,
    pub border: Color,
    pub line: Color,
    pub edge: Color,
    pub input: Color,
    pub destructive: Color,
    pub destructive_fill: Color,
    pub selection: Color,
    /// Components and their instances: layer rows, canvas outlines, the component panel.
    pub component: Color,
    /// Whether the interface can use translucent materials.
    pub vibrancy: bool,
    /// Tint over the macOS window material.
    pub vibrancy_tint: Color,
    /// The raised content card the canvas and lists sit in.
    pub card: Color,
    /// Floating chrome over the canvas: toolbars, popovers, toasts.
    pub float: Color,
    pub shadow: Color,
    pub success: Color,
    /// Input wells: a soft tint with no outline, so forms read as one calm surface.
    pub field: Color,
    /// The well's edge: transparent at rest (kept so wells keep their shape on focus).
    pub field_edge: Color,
    /// Liquid glass on floating chrome and controls.
    pub liquid: bool,
}

fn hex(s: &str) -> Color {
    rune::color::hex(s).unwrap_or(Color::BLACK)
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            dark: false,
            canvas: hex("#efefed"),
            dot: hex("#d9d9d5"),
            ink: hex("#171717"),
            accent: hex("#171717"),
            accent_fill: hex("#171717"),
            accent_fg: hex("#ffffff"),
            background: hex("#f3f3f2"),
            surface: hex("#ffffff"),
            surface_2: hex("#f7f7f6"),
            well: hex("#efefee"),
            secondary: hex("#ececea"),
            // A shade deeper than a plain white surface needs: much of it sits on the window's
            // full-screen UI material, a mid grey.
            muted_fg: hex("#5c5c59"),
            hover: hex("#171717").alpha(0.045),
            border: hex("#e5e5e3"),
            line: hex("#e8e8e6"),
            edge: hex("#171717").alpha(0.08),
            input: hex("#dcdcd9"),
            destructive: hex("#dc2626"),
            destructive_fill: hex("#e01f28"),
            selection: hex("#2563eb"),
            component: hex("#a33ee0"),
            vibrancy: true,
            vibrancy_tint: hex("#ffffff").alpha(0.72),
            card: hex("#ffffff"),
            float: hex("#ffffff"),
            shadow: Color::BLACK.alpha(0.08),
            success: hex("#16a34a"),
            field: hex("#171717").alpha(0.045),
            field_edge: Color::TRANSPARENT,
            liquid: true,
        }
    }

    pub fn dark() -> Theme {
        Theme {
            dark: true,
            canvas: hex("#141414"),
            dot: hex("#262626"),
            ink: hex("#e5e5e5"),
            accent: hex("#e5e5e5"),
            accent_fill: hex("#e5e5e5"),
            accent_fg: hex("#1c1c1c"),
            background: hex("#1c1c1c"),
            surface: hex("#212121"),
            surface_2: hex("#272727"),
            well: hex("#181818"),
            secondary: hex("#262626"),
            muted_fg: hex("#a1a1a1"),
            hover: Color::WHITE.alpha(0.06),
            border: hex("#2e2e2e"),
            line: hex("#2a2a2a"),
            edge: Color::WHITE.alpha(0.08),
            input: hex("#363636"),
            destructive: hex("#f87171"),
            destructive_fill: hex("#e01f28"),
            selection: hex("#4d8dff"),
            component: hex("#c77dff"),
            vibrancy: true,
            vibrancy_tint: hex("#1c1c1c").alpha(0.6),
            card: hex("#212121"),
            float: hex("#262626"),
            shadow: Color::BLACK.alpha(0.4),
            success: hex("#4ade80"),
            field: Color::WHITE.alpha(0.06),
            field_edge: Color::TRANSPARENT,
            liquid: true,
        }
    }

    pub fn of(dark: bool) -> Theme {
        if dark { Theme::dark() } else { Theme::light() }
    }

    /// The palette with `accent` spent on selection, focus and whatever is live.
    pub fn with_accent(mut self, accent: Accent) -> Theme {
        let (light, dark, dark_ink) = accent.colors();
        self.accent = hex(if self.dark { dark } else { light });
        self.accent_fill = accent.swatch(self.dark);
        self.accent_fg = if self.dark { hex(dark_ink) } else { Color::WHITE };
        if accent != Accent::Mono {
            self.selection = self.accent;
        }
        self
    }

    pub fn with_materials(mut self, vibrancy: bool, liquid: bool) -> Theme {
        self.vibrancy = vibrancy;
        self.liquid = vibrancy && liquid;
        self
    }

    pub fn vibrant_window(&self) -> bool {
        cfg!(target_os = "macos") && self.vibrancy
    }

    /// Clear panes let the native window material show through.
    pub fn pane(&self, solid: Color) -> Color {
        if self.vibrant_window() { Color::TRANSPARENT } else { solid }
    }

    /// Whether floating chrome draws the refracting liquid-glass lens.
    pub fn lens(&self) -> bool {
        crate::lens::ON && self.liquid
    }
}

/// Tooltips: a small raised chip in the float colour with an edge, a top highlight and a
/// soft two-layer shadow. They show almost at once, and at once along a toolbar.
pub fn help_look(t: &Theme) -> rune::HelpLook {
    rune::HelpLook::system(t.dark)
        .fill(t.float)
        .ink(t.ink)
        .ring(1.0, t.edge)
        .radius(8.0)
        .padding(8.0, 5.0)
        .font(ty::SM)
        .gap(8.0)
        .delay(0.15)
        .skip_delay(0.8)
        .fade(0.08, 0.05, 0.97)
        .keycaps(t.well, t.muted_fg, ty::MONO_XS, false)
        .shadows(elevation(t))
}

/// The lift every floating surface shares: a light catching the top edge, a tight contact
/// shadow and a wide ambient one.
pub fn elevation(t: &Theme) -> [rune::Shadow; 3] {
    let highlight = if t.dark { Color::WHITE.alpha(0.06) } else { Color::WHITE.alpha(0.7) };
    [
        rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: highlight, inset: true },
        rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: t.shadow, inset: false },
        rune::Shadow { x: 0.0, y: 10.0, blur: 28.0, spread: -8.0, color: t.shadow.alpha(if t.dark { 0.55 } else { 0.16 }), inset: false },
    ]
}

/// Floating chrome over Sheet's own content. On macOS it is liquid glass (a refracting rune-fx
/// lens, see `lens.rs`) added as `e`'s first child, so call this before adding `e`'s content;
/// `radius` is `e`'s corner radius. Elsewhere it is the frosted slab below.
pub fn glass(t: &Theme, e: rune::El, radius: f32, g: crate::lens::Glass) -> rune::El {
    if t.lens() {
        // No box shadow: Rune fills shadows under the whole box, which reads as a haze through
        // clear glass.
        return e.child(crate::lens::glass_layer(g, radius));
    }
    if !t.liquid {
        return vibrant_chrome(t, e);
    }
    frosted(t, e)
}

/// A faint tint of the window's vibrancy: tracks and chrome with Liquid Glass off.
pub fn wash(t: &Theme) -> Color {
    if t.dark { Color::WHITE.alpha(0.06) } else { Color::BLACK.alpha(0.05) }
}

/// Chrome with Liquid Glass off on macOS: a hairline-edged slab of the window's vibrancy.
/// The system material only blurs what is behind the window, not Sheet's own content (the
/// canvas under the toolbar), so this blurs that content and tints it like the window, with
/// the faint wash on top. No box shadows: Rune fills them under the box, which reads as a haze.
/// Elsewhere there is no vibrancy, so it is the solid slab.
pub fn vibrant_chrome(t: &Theme, e: rune::El) -> rune::El {
    if t.vibrant_window() { vibrant_fill(t, e).border(1.0, t.edge) } else { solid(t, e) }
}

/// The window's vibrancy redrawn on `e` over Sheet's own content: what is under it blurred,
/// under the vibrancy tint made opaque enough to read on, plus the faint wash.
pub fn vibrant_fill(t: &Theme, e: rune::El) -> rune::El {
    let wash = if t.dark { Color::WHITE } else { Color::BLACK };
    // Light stays translucent: the window's material reads through, and the blur still keeps
    // canvas content under it quiet.
    e.fill(t.vibrancy_tint.mix(wash, if t.dark { 0.06 } else { 0.04 }).alpha(if t.dark { 0.86 } else { 0.3 })).backdrop_blur(30.0)
}

/// Floating chrome with liquid glass off: an opaque float slab, edged and lifted.
pub fn solid(t: &Theme, e: rune::El) -> rune::El {
    let [lit, contact, ambient] = elevation(t);
    e.fill(t.float)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: if t.dark { Color::WHITE.alpha(0.08) } else { Color::BLACK.alpha(0.07) }, inset: false })
        .box_shadow(lit)
        .box_shadow(contact)
        .box_shadow(ambient)
}

/// The frosted slab other platforms use for floating chrome: the backdrop blurred through a
/// translucent float tint, edged by a hairline and lit along the top.
pub fn frosted(t: &Theme, e: rune::El) -> rune::El {
    let [_, contact, ambient] = elevation(t);
    // Liquid glass: brighter where light enters at the top, clearer below; a bright specular
    // rim along the top edge, a faint one along the bottom (light leaving the slab), a
    // hairline edge, and the lift.
    let (top, bottom) = if t.dark { (t.float.mix(Color::WHITE, 0.10).alpha(0.70), t.float.alpha(0.58)) } else { (Color::WHITE.alpha(0.82), Color::WHITE.alpha(0.58)) };
    e.fill(bottom)
        .gradient(top, bottom)
        .backdrop_blur(22.0)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: if t.dark { Color::WHITE.alpha(0.09) } else { Color::BLACK.alpha(0.07) }, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: Color::WHITE.alpha(if t.dark { 0.22 } else { 0.95 }), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: -1.0, blur: 0.0, spread: 0.0, color: Color::WHITE.alpha(if t.dark { 0.06 } else { 0.5 }), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 6.0, spread: 0.0, color: Color::WHITE.alpha(if t.dark { 0.05 } else { 0.35 }), inset: true })
        .box_shadow(contact)
        .box_shadow(ambient)
}

/// A lit one-point edge. Inset shadows, not `border_linear_gradient`: Rune triangulates
/// that ring again on every frame, which was most of the interface's paint time.
fn lit_edge(e: rune::El, top: Color, ring: Color, bottom: Color) -> rune::El {
    let line = |y, spread, color| rune::Shadow { x: 0., y, blur: 0., spread, color, inset: true };
    e.box_shadow(line(0., 1., ring)).box_shadow(line(1., 0., top)).box_shadow(line(-1., 0., bottom))
}

pub fn rim(t: &Theme, e: rune::El) -> rune::El {
    if t.dark {
        lit_edge(e, Color::WHITE.alpha(0.09), Color::WHITE.alpha(0.07), Color::TRANSPARENT)
    } else {
        lit_edge(e, Color::WHITE, Color::BLACK.alpha(0.06), Color::BLACK.alpha(0.05))
    }
}

pub fn control(t: &Theme, e: rune::El, radius: f32) -> rune::El {
    let face = if t.vibrancy { t.float.alpha(0.96) } else { t.float };
    rim(t, e.radius(radius).continuous_corners().fill(face))
        .box_shadow(rune::Shadow { x: 0., y: 0., blur: 0., spread: 0.75, color: if t.dark { Color::WHITE.alpha(0.022) } else { Color::BLACK.alpha(0.045) }, inset: false })
        .box_shadow(rune::Shadow { x: 0., y: 2., blur: 6., spread: -1., color: t.shadow, inset: false })
}

pub fn gloss(t: &Theme, base: Color, e: rune::El) -> rune::El {
    lit_edge(e, Color::WHITE.alpha(0.46), Color::WHITE.alpha(0.09), Color::BLACK.alpha(0.24)).fill(base)
        .linear_gradient(std::f32::consts::PI, [
            (0., base.mix(Color::WHITE, 0.10)), (0.18, base.mix(Color::WHITE, 0.012)),
            (0.44, base), (1., base.mix(Color::BLACK, 0.18)),
        ])
        .box_shadow(rune::Shadow { x: 0., y: 1., blur: 2., spread: 0., color: Color::BLACK.alpha(if t.dark { 0.32 } else { 0.12 }), inset: false })
        .box_shadow(rune::Shadow { x: 0., y: 2., blur: 6., spread: -1., color: base.alpha(0.32), inset: false })
}

/// The raised side panels on platforms without the macOS window material.
#[cfg(not(target_os = "macos"))]
pub fn island(t: &Theme, e: rune::El) -> rune::El {
    let [_, contact, _] = elevation(t);
    let e = e.radius(18.0).continuous_corners().clip_rounded(18.0)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: if t.dark { Color::WHITE.alpha(0.07) } else { Color::BLACK.alpha(0.06) }, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: Color::WHITE.alpha(if t.dark { 0.10 } else { 0.9 }), inset: true })
        .box_shadow(contact)
        .box_shadow(rune::Shadow { x: 0.0, y: 8.0, blur: 24.0, spread: -10.0, color: Color::BLACK.alpha(if t.dark { 0.5 } else { 0.14 }), inset: false });
    e.fill(t.surface)
}

/// The accent hues on offer, as `@sheet/shell/lib/accent` has them. Mono is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent {
    #[default]
    Mono,
    Orange,
    Blue,
    Violet,
    Green,
    Pink,
    Teal,
}

impl Accent {
    pub const ALL: [Accent; 7] = [Accent::Mono, Accent::Orange, Accent::Blue, Accent::Violet, Accent::Green, Accent::Pink, Accent::Teal];

    pub fn id(self) -> &'static str {
        match self {
            Accent::Mono => "mono",
            Accent::Orange => "orange",
            Accent::Blue => "blue",
            Accent::Violet => "violet",
            Accent::Green => "green",
            Accent::Pink => "pink",
            Accent::Teal => "teal",
        }
    }

    pub fn parse(id: &str) -> Option<Accent> {
        Accent::ALL.into_iter().find(|a| a.id() == id)
    }

    /// Light fill, dark fill, and the ink that reads on the dark fill.
    fn colors(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Accent::Mono => ("#171717", "#e5e5e5", "#1c1c1c"),
            Accent::Orange => ("#f0541a", "#ff6a2b", "#ffffff"),
            Accent::Blue => ("#2563eb", "#4d8dff", "#ffffff"),
            Accent::Violet => ("#7c3aed", "#9a77ff", "#ffffff"),
            Accent::Green => ("#0f9d58", "#1fb86b", "#ffffff"),
            Accent::Pink => ("#db2777", "#f0549b", "#ffffff"),
            Accent::Teal => ("#0d8f86", "#14a89d", "#ffffff"),
        }
    }

    /// The fill and the ink on it as the web version's page writes them, for what shows before the app does.
    #[cfg(target_arch = "wasm32")]
    pub fn css(self) -> String {
        let ink = self.colors().2;
        format!("light-dark(#{:06x}, #{:06x});light-dark(#ffffff, {ink})", self.fill(false), self.fill(true))
    }

    /// The swatch shown in Settings.
    pub fn swatch(self, dark: bool) -> Color {
        Color::srgb(self.fill(dark))
    }

    fn fill(self, dark: bool) -> u32 {
        match self {
            Accent::Mono => if dark { 0xe5e5e5 } else { 0x171717 },
            Accent::Orange => 0xce4604,
            Accent::Blue => 0x0b5fff,
            Accent::Violet => 0x7638ee,
            Accent::Green => 0x008349,
            Accent::Pink => 0xd31570,
            Accent::Teal => 0x007f75,
        }
    }
}

/// The interface type scale: Allo Variable at -0.15 pt tracking, and Geist Mono where text is code
/// or a key (CSS values, shortcuts, sizes).
pub mod ty {
    use super::TextStyle;
    use rune::Family;
    // Every listed family is loaded whole: installed SF Pro Text alone is 18 files, 112 MB.
    #[cfg(not(target_arch = "wasm32"))]
    const UI: Family = Family::Named("Allo Variable, Geist, Helvetica Neue");
    // The same face at its usual roundness, which makes it a far smaller download.
    #[cfg(target_arch = "wasm32")]
    const UI: Family = Family::Named("Allo Interface, Geist");
    const CODE: Family = Family::Named("Geist Mono, Menlo");
    const TRACK: f32 = -0.15;
    pub const XS: TextStyle = TextStyle::new(11.0, 400.0).family(UI).tracking(TRACK);
    pub const SM: TextStyle = TextStyle::new(12.0, 400.0).family(UI).tracking(TRACK);
    pub const MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).family(UI).tracking(TRACK);
    /// Section captions ("Layers", "Pages"): small and quiet, so content leads.
    pub const LABEL: TextStyle = TextStyle::new(11.0, 550.0).family(UI).tracking(0.0);
    pub const TITLE: TextStyle = TextStyle::new(17.0, 600.0).family(UI).tracking(-0.3);
    /// A screen's one headline (the file browser's "Recent").
    pub const HEADING: TextStyle = TextStyle::new(24.0, 600.0).family(UI).tracking(-0.6);
    pub const MONO_XS: TextStyle = TextStyle::new(11.0, 400.0).family(CODE).tracking(TRACK);
    pub const MONO_SM: TextStyle = TextStyle::new(12.0, 400.0).family(CODE).tracking(TRACK);
}

/// Motion, after Emil Kowalski's rules: ease-out for what enters, under 300 ms, a 0.97 press,
/// nothing on keyboard actions or on what people do hundreds of times an hour (selection,
/// hover outlines, typing). Rune turns these off under Reduce Motion.
pub mod mo {
    use rune::{Curve, Easing, Spring};
    // Everything else lands at once: the window root sets `instant_changes`, so layout,
    // text and mounts never spring or fade on their own. Only menus, dialogs and toasts opt
    // back in (`animated_changes`) for their short entrance and exit.
    /// Strong ease-out (`cubic-bezier(0.23, 1, 0.32, 1)`): fast start, gentle landing.
    pub const OUT: Easing = Easing::cubic(0.23, 1.0, 0.32, 1.0);
    /// Hover and pressed fills: quick enough to feel immediate.
    pub const HOVER: Spring = Spring::new(0.14, 0.0);
    /// Popovers, menus and dialogs coming in, and going out faster than they came.
    pub const ENTER: Curve = Curve::tween(0.2, OUT);
    pub const EXIT: Curve = Curve::tween(0.13, Easing::EASE_IN);
    /// Dialogs: a short fade and nothing else, so opening one never feels like a wait.
    pub const FADE_IN: Curve = Curve::tween(0.12, OUT);
    pub const FADE_OUT: Curve = Curve::tween(0.08, Easing::EASE_IN);
    /// Menus: quicker than a popover, so a pick never waits on the panel.
    pub const MENU_IN: Curve = Curve::tween(0.12, OUT);
    pub const MENU_OUT: Curve = Curve::tween(0.07, Easing::EASE_IN);
    /// A file tile rising toward the pointer, and settling back.
    pub const LIFT: Spring = Spring::new(0.3, 0.0);
    /// A thumbnail leaning in under the pointer: slower than the lift, so it reads as depth.
    pub const LEAN: Spring = Spring::new(0.55, 0.0);
    /// A held knob swelling into a drop of glass and settling back, with a little give.
    pub const GROW: Spring = Spring::new(0.32, 0.28);
    /// A pressed button's scale.
    pub const PRESS: f32 = 0.97;
}
