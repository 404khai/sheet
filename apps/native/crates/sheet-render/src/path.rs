//! Shapes written as SVG path data.

/// A rectangle with per-corner radii (top-left, top-right, bottom-right, bottom-left) as path data.
pub(crate) fn rounded_path(rect: [f32; 4], r: [f32; 4]) -> String {
    crate::css_geom::rounded_rect_path(rect, r.map(|r| [r; 2]))
}

/// A number with at most two decimals and no trailing zeros.
pub(crate) fn num(v: f32) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let s = format!("{:.2}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_owned() }
}
