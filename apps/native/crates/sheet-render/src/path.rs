//! Shapes written as SVG path data.

/// A rectangle with per-corner radii (top-left, top-right, bottom-right, bottom-left) as path data.
pub(crate) fn rounded_path([x, y, w, h]: [f32; 4], r: [f32; 4]) -> String {
    let max = (w.min(h) / 2.0).max(0.0);
    let [tl, tr, br, bl] = r.map(|r| r.clamp(0.0, max));
    if tl + tr + br + bl <= 0.0 {
        return format!("M{} {}h{}v{}h{}Z", num(x), num(y), num(w), num(h), num(-w));
    }
    format!(
        "M{} {}H{}A{tr} {tr} 0 0 1 {} {}V{}A{br} {br} 0 0 1 {} {}H{}A{bl} {bl} 0 0 1 {} {}V{}A{tl} {tl} 0 0 1 {} {}Z",
        num(x + tl), num(y), num(x + w - tr), num(x + w), num(y + tr), num(y + h - br), num(x + w - br), num(y + h),
        num(x + bl), num(x), num(y + h - bl), num(y + tl), num(x + tl), num(y),
        tl = num(tl), tr = num(tr), br = num(br), bl = num(bl)
    )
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
