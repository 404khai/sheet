//! The desktop editor's palette, so a shared link reads like Sheet.
use rune::{Color, El, Family, Shadow, TextStyle};

const UI: Family = Family::Named("Geist, Helvetica Neue");
pub const SM: TextStyle = TextStyle::new(12.0, 400.0).family(UI).tracking(-0.15);
pub const MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).family(UI).tracking(-0.15);
pub const LABEL: TextStyle = TextStyle::new(11.0, 550.0).family(UI);
pub const TITLE: TextStyle = TextStyle::new(17.0, 600.0).family(UI).tracking(-0.3);

pub struct Theme {
    pub dark: bool,
    pub window: Color,
    pub canvas: Color,
    pub float: Color,
    pub ink: Color,
    pub muted: Color,
    pub hover: Color,
    pub edge: Color,
    pub shadow: Color,
    pub accent_fill: Color,
    pub accent_ink: Color,
    pub selection: Color,
}

fn hex(s: &str) -> Color {
    rune::color::hex(s).unwrap_or(Color::BLACK)
}

impl Theme {
    pub fn new(dark: bool, accent: &str) -> Theme {
        // Light and dark tone, the fill in each, and the ink on it in the dark.
        let (light, night, fill, fill_night, ink) = match accent {
            "orange" => ("#f0541a", "#ff6a2b", "#ce4604", "#ce4604", "#ffffff"),
            "blue" => ("#2563eb", "#4d8dff", "#0b5fff", "#0b5fff", "#ffffff"),
            "violet" => ("#7c3aed", "#9a77ff", "#7638ee", "#7638ee", "#ffffff"),
            "green" => ("#0f9d58", "#1fb86b", "#008349", "#008349", "#ffffff"),
            "pink" => ("#db2777", "#f0549b", "#d31570", "#d31570", "#ffffff"),
            "teal" => ("#0d8f86", "#14a89d", "#007f75", "#007f75", "#ffffff"),
            // Mono spends its accent on controls only; selection keeps Sheet's blue.
            _ => ("#2563eb", "#4d8dff", "#171717", "#e5e5e5", "#1c1c1c"),
        };
        let pick = |a, b| hex(if dark { b } else { a });
        Theme {
            dark,
            window: pick("#eeeef1", "#111114"),
            canvas: pick("#f8f8f9", "#161618"),
            float: pick("#ffffff", "#29292d"),
            ink: pick("#171717", "#e5e5e5"),
            muted: pick("#5c5c59", "#a1a1a1"),
            hover: if dark { Color::WHITE.alpha(0.06) } else { hex("#171717").alpha(0.043) },
            edge: if dark { Color::WHITE.alpha(0.08) } else { hex("#171717").alpha(0.08) },
            shadow: Color::BLACK.alpha(if dark { 0.4 } else { 0.08 }),
            accent_fill: pick(fill, fill_night),
            accent_ink: if dark { hex(ink) } else { Color::WHITE },
            selection: pick(light, night),
        }
    }
}

fn cast(y: f32, blur: f32, spread: f32, color: Color, inset: bool) -> Shadow {
    Shadow { x: 0.0, y, blur, spread, color, inset }
}

fn lit_edge(e: El, top: Color, ring: Color, bottom: Color) -> El {
    e.box_shadow(cast(0.0, 0.0, 1.0, ring, true)).box_shadow(cast(1.0, 0.0, 0.0, top, true)).box_shadow(cast(-1.0, 0.0, 0.0, bottom, true))
}

/// Raised chrome, as the editor's toolbars are drawn.
pub fn control(t: &Theme, e: El, radius: f32) -> El {
    let e = e.radius(radius).continuous_corners().fill(t.float);
    let e = if t.dark {
        lit_edge(e, Color::WHITE.alpha(0.09), Color::WHITE.alpha(0.07), Color::TRANSPARENT)
    } else {
        lit_edge(e, Color::WHITE, Color::BLACK.alpha(0.06), Color::BLACK.alpha(0.05))
    };
    e.box_shadow(cast(0.0, 0.0, 0.75, if t.dark { Color::WHITE.alpha(0.022) } else { Color::BLACK.alpha(0.045) }, false))
        .box_shadow(cast(2.0, 6.0, -1.0, t.shadow, false))
}

pub fn gloss(t: &Theme, e: El) -> El {
    let base = t.accent_fill;
    lit_edge(e, Color::WHITE.alpha(0.46), Color::WHITE.alpha(0.09), Color::BLACK.alpha(0.24)).fill(base)
        .linear_gradient(std::f32::consts::PI, [
            (0.0, base.mix(Color::WHITE, 0.10)), (0.18, base.mix(Color::WHITE, 0.012)),
            (0.44, base), (1.0, base.mix(Color::BLACK, 0.18)),
        ])
        .box_shadow(cast(1.0, 2.0, 0.0, Color::BLACK.alpha(if t.dark { 0.32 } else { 0.12 }), false))
        .box_shadow(cast(2.0, 6.0, -1.0, base.alpha(0.32), false))
}
