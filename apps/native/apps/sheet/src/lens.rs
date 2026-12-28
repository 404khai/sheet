//! Liquid glass inside the window (macOS). Native `NSGlassEffectView` only sees what is behind
//! the window, so chrome floating over Sheet's own content (the canvas toolbar, menus, the
//! palette, slider and segmented knobs) is drawn here instead: each glass slot
//! becomes a rune-fx lens that refracts, frosts and rims what Rune drew beneath it.
//!
//! An element opts in with [`glass_layer`] as its first child; the slot's data says how frosted
//! the glass is, how much it leans toward its own shade (so text on it stays readable) and
//! which grey that shade is. Other platforms never mount a slot and keep their flat chrome.

use rune::{El, el};

/// How a piece of chrome wears its glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    /// 0 clear (the backdrop refracts sharp) to 1 frosted.
    pub frost: f32,
    /// 0..1: how far the body leans toward its shade, so labels read over busy content.
    pub veil: f32,
    /// The grey the body leans toward: 1 white (light appearance) down to a smoked grey in
    /// dark. Each role has its own, so a knob reads lighter than the track under it and a menu
    /// stays dark enough for its text.
    pub shade: f32,
    /// The rim's width in points: thicker glass bends more at its edge.
    pub bevel: f32,
}

impl Glass {
    /// Toolbars and pills over the canvas: clear glass the design bends through, with a smoked
    /// body just deep enough for the icons on it to read over busy content.
    pub fn chrome(dark: bool) -> Glass {
        if dark { Glass { frost: 0.0, veil: 0.32, shade: 0.1, bevel: 14.0 } } else { Glass { frost: 0.0, veil: 0.4, shade: 1.0, bevel: 14.0 } }
    }

    /// Menus and toasts: frosted, with more body, as text sits on them.
    pub fn panel(dark: bool) -> Glass {
        if dark { Glass { frost: 0.8, veil: 0.72, shade: 0.12, bevel: 10.0 } } else { Glass { frost: 0.8, veil: 0.72, shade: 1.0, bevel: 10.0 } }
    }

    /// Small knobs (the chosen segment, a slider's pill): a drop of glass a shade brighter
    /// than its track, so the choice reads.
    pub fn knob(dark: bool) -> Glass {
        if dark { Glass { frost: 0.0, veil: 0.14, shade: 0.75, bevel: 8.0 } } else { Glass { frost: 0.0, veil: 0.9, shade: 1.0, bevel: 8.0 } }
    }

    /// Tracks, capsules and buttons on the window's vibrancy (segmented tabs, the search
    /// field, ghost buttons): clear glass, the vibrancy showing through with only a whisper of
    /// body and a lit rim.
    pub fn clear(dark: bool) -> Glass {
        if dark { Glass { frost: 0.0, veil: 0.06, shade: 0.6, bevel: 10.0 } } else { Glass { frost: 0.0, veil: 0.22, shade: 0.86, bevel: 10.0 } }
    }

    /// A knob while it is held: a clear drop with a deep rim, so the track bends through it.
    pub fn drop(dark: bool) -> Glass {
        if dark { Glass { frost: 0.0, veil: 0.04, shade: 0.6, bevel: 12.0 } } else { Glass { frost: 0.0, veil: 0.06, shade: 1.0, bevel: 12.0 } }
    }
}

/// Whether in-window glass is drawn: macOS only.
pub const ON: bool = cfg!(target_os = "macos");

/// The glass slot to put first inside an element: it fills the element's box (and corner
/// radius) and draws the lens there, under the element's other children.
pub fn glass_layer(g: Glass, radius: f32) -> El {
    sheet_render::glass::chrome(el().absolute(0.0, 0.0).w_full().h_full().radius(radius), [g.frost, g.veil, g.shade, g.bevel])
}
