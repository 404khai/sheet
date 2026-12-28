//! Tailwind out: styles become utilities where one says exactly the same thing, else arbitrary
//! values (`w-[812px]`, `bg-[var(--accent)]`, `[mix-blend-mode:multiply]`), so tokens stay
//! tokens.
//!
//! Designs made before Tailwind import was removed may still hold its stylesheets and mark;
//! the names below let exports and the cascade treat them as before.

use std::collections::BTreeMap;

use crate::Condition;

/// The attribute that marks a subtree written with Tailwind; the preflight applies inside it.
pub const MARK: &str = "data-tailwind";
/// The stylesheet holding variant and child-selector utility rules.
pub const STYLESHEET: &str = "Tailwind";
/// The stylesheet holding Tailwind's base reset, scoped to marked subtrees.
pub const BASE_STYLESHEET: &str = "Tailwind base";

const SPACING: &[f64] = &[0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 44.0, 48.0, 52.0, 56.0, 60.0, 64.0, 72.0, 80.0, 96.0];

const TEXT_SIZES: &[(&str, &str, &str)] = &[
    ("xs", "12px", "16px"),
    ("sm", "14px", "20px"),
    ("base", "16px", "24px"),
    ("lg", "18px", "28px"),
    ("xl", "20px", "28px"),
    ("2xl", "24px", "32px"),
    ("3xl", "30px", "36px"),
    ("4xl", "36px", "40px"),
    ("5xl", "48px", "1"),
    ("6xl", "60px", "1"),
    ("7xl", "72px", "1"),
    ("8xl", "96px", "1"),
    ("9xl", "128px", "1"),
];

const RADII: &[(&str, &str)] = &[("none", "0px"), ("sm", "2px"), ("", "4px"), ("md", "6px"), ("lg", "8px"), ("xl", "12px"), ("2xl", "16px"), ("3xl", "24px"), ("full", "9999px")];

const SHADOWS: &[(&str, &str)] = &[
    ("sm", "0 1px 2px 0 rgba(0, 0, 0, 0.05)"),
    ("", "0 1px 3px 0 rgba(0, 0, 0, 0.1), 0 1px 2px -1px rgba(0, 0, 0, 0.1)"),
    ("md", "0 4px 6px -1px rgba(0, 0, 0, 0.1), 0 2px 4px -2px rgba(0, 0, 0, 0.1)"),
    ("lg", "0 10px 15px -3px rgba(0, 0, 0, 0.1), 0 4px 6px -4px rgba(0, 0, 0, 0.1)"),
    ("xl", "0 20px 25px -5px rgba(0, 0, 0, 0.1), 0 8px 10px -6px rgba(0, 0, 0, 0.1)"),
    ("2xl", "0 25px 50px -12px rgba(0, 0, 0, 0.25)"),
    ("inner", "inset 0 2px 4px 0 rgba(0, 0, 0, 0.05)"),
    ("none", "none"),
];

const BLURS: &[(&str, &str)] = &[("none", "0px"), ("sm", "4px"), ("", "8px"), ("md", "12px"), ("lg", "16px"), ("xl", "24px"), ("2xl", "40px"), ("3xl", "64px")];

const MAX_WIDTHS: &[(&str, &str)] = &[("xs", "320px"), ("sm", "384px"), ("md", "448px"), ("lg", "512px"), ("xl", "576px"), ("2xl", "672px"), ("3xl", "768px"), ("4xl", "896px"), ("5xl", "1024px"), ("6xl", "1152px"), ("7xl", "1280px"), ("prose", "65ch")];

const WEIGHTS: &[(&str, &str)] = &[("thin", "100"), ("extralight", "200"), ("light", "300"), ("normal", "400"), ("medium", "500"), ("semibold", "600"), ("bold", "700"), ("extrabold", "800"), ("black", "900")];

const LEADING: &[(&str, &str)] = &[("none", "1"), ("tight", "1.25"), ("snug", "1.375"), ("normal", "1.5"), ("relaxed", "1.625"), ("loose", "2")];

const TRACKING: &[(&str, &str)] = &[("tighter", "-0.05em"), ("tight", "-0.025em"), ("normal", "0em"), ("wide", "0.025em"), ("wider", "0.05em"), ("widest", "0.1em")];

const FONTS: &[(&str, &str)] = &[("sans", "ui-sans-serif, system-ui, sans-serif"), ("serif", "ui-serif, Georgia, serif"), ("mono", "ui-monospace, SFMono-Regular, Menlo, monospace")];

const FIXED: &[(&str, &[(&str, &str)])] = &[
    ("truncate", &[("overflow", "hidden"), ("text-overflow", "ellipsis"), ("white-space", "nowrap")]),
    ("transition", &[("transition-property", "color, background-color, border-color, text-decoration-color, fill, stroke, opacity, box-shadow, transform, filter, backdrop-filter"), ("transition-timing-function", "cubic-bezier(0.4, 0, 0.2, 1)"), ("transition-duration", "150ms")]),
    ("transition-colors", &[("transition-property", "color, background-color, border-color, text-decoration-color, fill, stroke"), ("transition-timing-function", "cubic-bezier(0.4, 0, 0.2, 1)"), ("transition-duration", "150ms")]),
    ("transition-all", &[("transition-property", "all"), ("transition-timing-function", "cubic-bezier(0.4, 0, 0.2, 1)"), ("transition-duration", "150ms")]),
    ("outline-none", &[("outline", "2px solid transparent"), ("outline-offset", "2px")]),
    ("mx-auto", &[("margin-left", "auto"), ("margin-right", "auto")]),
    ("flex", &[("display", "flex")]),
    ("inline-flex", &[("display", "inline-flex")]),
    ("grid", &[("display", "grid")]),
    ("inline-grid", &[("display", "inline-grid")]),
    ("block", &[("display", "block")]),
    ("inline-block", &[("display", "inline-block")]),
    ("inline", &[("display", "inline")]),
    ("contents", &[("display", "contents")]),
    ("hidden", &[("display", "none")]),
    ("flex-row", &[("flex-direction", "row")]),
    ("flex-row-reverse", &[("flex-direction", "row-reverse")]),
    ("flex-col", &[("flex-direction", "column")]),
    ("flex-col-reverse", &[("flex-direction", "column-reverse")]),
    ("flex-wrap", &[("flex-wrap", "wrap")]),
    ("flex-nowrap", &[("flex-wrap", "nowrap")]),
    ("flex-1", &[("flex", "1 1 0%")]),
    ("flex-auto", &[("flex", "1 1 auto")]),
    ("flex-initial", &[("flex", "0 1 auto")]),
    ("flex-none", &[("flex", "none")]),
    ("grow", &[("flex-grow", "1")]),
    ("grow-0", &[("flex-grow", "0")]),
    ("shrink", &[("flex-shrink", "1")]),
    ("shrink-0", &[("flex-shrink", "0")]),
    ("items-start", &[("align-items", "flex-start")]),
    ("items-end", &[("align-items", "flex-end")]),
    ("items-center", &[("align-items", "center")]),
    ("items-baseline", &[("align-items", "baseline")]),
    ("items-stretch", &[("align-items", "stretch")]),
    ("justify-start", &[("justify-content", "flex-start")]),
    ("justify-end", &[("justify-content", "flex-end")]),
    ("justify-center", &[("justify-content", "center")]),
    ("justify-between", &[("justify-content", "space-between")]),
    ("justify-around", &[("justify-content", "space-around")]),
    ("justify-evenly", &[("justify-content", "space-evenly")]),
    ("justify-items-center", &[("justify-items", "center")]),
    ("self-auto", &[("align-self", "auto")]),
    ("self-start", &[("align-self", "flex-start")]),
    ("self-end", &[("align-self", "flex-end")]),
    ("self-center", &[("align-self", "center")]),
    ("self-stretch", &[("align-self", "stretch")]),
    ("content-center", &[("align-content", "center")]),
    ("content-between", &[("align-content", "space-between")]),
    ("place-items-center", &[("place-items", "center")]),
    ("place-content-center", &[("place-content", "center")]),
    ("grid-flow-row", &[("grid-auto-flow", "row")]),
    ("grid-flow-col", &[("grid-auto-flow", "column")]),
    ("grid-flow-dense", &[("grid-auto-flow", "dense")]),
    ("col-span-full", &[("grid-column", "1 / -1")]),
    ("static", &[("position", "static")]),
    ("relative", &[("position", "relative")]),
    ("absolute", &[("position", "absolute")]),
    ("fixed", &[("position", "fixed")]),
    ("sticky", &[("position", "sticky")]),
    ("overflow-auto", &[("overflow", "auto")]),
    ("overflow-hidden", &[("overflow", "hidden")]),
    ("overflow-clip", &[("overflow", "clip")]),
    ("overflow-visible", &[("overflow", "visible")]),
    ("overflow-scroll", &[("overflow", "scroll")]),
    ("overflow-x-auto", &[("overflow-x", "auto")]),
    ("overflow-y-auto", &[("overflow-y", "auto")]),
    ("overflow-x-hidden", &[("overflow-x", "hidden")]),
    ("overflow-y-hidden", &[("overflow-y", "hidden")]),
    ("text-left", &[("text-align", "left")]),
    ("text-center", &[("text-align", "center")]),
    ("text-right", &[("text-align", "right")]),
    ("text-justify", &[("text-align", "justify")]),
    ("uppercase", &[("text-transform", "uppercase")]),
    ("lowercase", &[("text-transform", "lowercase")]),
    ("capitalize", &[("text-transform", "capitalize")]),
    ("normal-case", &[("text-transform", "none")]),
    ("italic", &[("font-style", "italic")]),
    ("not-italic", &[("font-style", "normal")]),
    ("underline", &[("text-decoration-line", "underline")]),
    ("line-through", &[("text-decoration-line", "line-through")]),
    ("no-underline", &[("text-decoration-line", "none")]),
    ("whitespace-normal", &[("white-space", "normal")]),
    ("whitespace-nowrap", &[("white-space", "nowrap")]),
    ("whitespace-pre", &[("white-space", "pre")]),
    ("whitespace-pre-wrap", &[("white-space", "pre-wrap")]),
    ("break-words", &[("overflow-wrap", "break-word")]),
    ("break-all", &[("word-break", "break-all")]),
    ("text-ellipsis", &[("text-overflow", "ellipsis")]),
    ("antialiased", &[("-webkit-font-smoothing", "antialiased")]),
    ("tabular-nums", &[("font-variant-numeric", "tabular-nums")]),
    ("cursor-pointer", &[("cursor", "pointer")]),
    ("cursor-default", &[("cursor", "default")]),
    ("cursor-not-allowed", &[("cursor", "not-allowed")]),
    ("select-none", &[("user-select", "none")]),
    ("select-text", &[("user-select", "text")]),
    ("select-all", &[("user-select", "all")]),
    ("pointer-events-none", &[("pointer-events", "none")]),
    ("pointer-events-auto", &[("pointer-events", "auto")]),
    ("object-cover", &[("object-fit", "cover")]),
    ("object-contain", &[("object-fit", "contain")]),
    ("object-fill", &[("object-fit", "fill")]),
    ("object-center", &[("object-position", "center")]),
    ("aspect-square", &[("aspect-ratio", "1 / 1")]),
    ("aspect-video", &[("aspect-ratio", "16 / 9")]),
    ("aspect-auto", &[("aspect-ratio", "auto")]),
    ("box-border", &[("box-sizing", "border-box")]),
    ("box-content", &[("box-sizing", "content-box")]),
    ("isolate", &[("isolation", "isolate")]),
    ("visible", &[("visibility", "visible")]),
    ("invisible", &[("visibility", "hidden")]),
    ("list-none", &[("list-style-type", "none")]),
    ("list-disc", &[("list-style-type", "disc")]),
    ("list-decimal", &[("list-style-type", "decimal")]),
    ("ease-linear", &[("transition-timing-function", "linear")]),
    ("ease-in", &[("transition-timing-function", "cubic-bezier(0.4, 0, 1, 1)")]),
    ("ease-out", &[("transition-timing-function", "cubic-bezier(0, 0, 0.2, 1)")]),
    ("ease-in-out", &[("transition-timing-function", "cubic-bezier(0.4, 0, 0.2, 1)")]),
    ("border-solid", &[("border-style", "solid")]),
    ("border-dashed", &[("border-style", "dashed")]),
    ("border-dotted", &[("border-style", "dotted")]),
    ("border-none", &[("border-style", "none")]),
];

const PALETTE: &[(&str, [&str; 11])] = &[
    ("slate", ["#f8fafc", "#f1f5f9", "#e2e8f0", "#cbd5e1", "#94a3b8", "#64748b", "#475569", "#334155", "#1e293b", "#0f172a", "#020617"]),
    ("gray", ["#f9fafb", "#f3f4f6", "#e5e7eb", "#d1d5db", "#9ca3af", "#6b7280", "#4b5563", "#374151", "#1f2937", "#111827", "#030712"]),
    ("zinc", ["#fafafa", "#f4f4f5", "#e4e4e7", "#d4d4d8", "#a1a1aa", "#71717a", "#52525b", "#3f3f46", "#27272a", "#18181b", "#09090b"]),
    ("neutral", ["#fafafa", "#f5f5f5", "#e5e5e5", "#d4d4d4", "#a3a3a3", "#737373", "#525252", "#404040", "#262626", "#171717", "#0a0a0a"]),
    ("stone", ["#fafaf9", "#f5f5f4", "#e7e5e4", "#d6d3d1", "#a8a29e", "#78716c", "#57534e", "#44403c", "#292524", "#1c1917", "#0c0a09"]),
    ("red", ["#fef2f2", "#fee2e2", "#fecaca", "#fca5a5", "#f87171", "#ef4444", "#dc2626", "#b91c1c", "#991b1b", "#7f1d1d", "#450a0a"]),
    ("orange", ["#fff7ed", "#ffedd5", "#fed7aa", "#fdba74", "#fb923c", "#f97316", "#ea580c", "#c2410c", "#9a3412", "#7c2d12", "#431407"]),
    ("amber", ["#fffbeb", "#fef3c7", "#fde68a", "#fcd34d", "#fbbf24", "#f59e0b", "#d97706", "#b45309", "#92400e", "#78350f", "#451a03"]),
    ("yellow", ["#fefce8", "#fef9c3", "#fef08a", "#fde047", "#facc15", "#eab308", "#ca8a04", "#a16207", "#854d0e", "#713f12", "#422006"]),
    ("lime", ["#f7fee7", "#ecfccb", "#d9f99d", "#bef264", "#a3e635", "#84cc16", "#65a30d", "#4d7c0f", "#3f6212", "#365314", "#1a2e05"]),
    ("green", ["#f0fdf4", "#dcfce7", "#bbf7d0", "#86efac", "#4ade80", "#22c55e", "#16a34a", "#15803d", "#166534", "#14532d", "#052e16"]),
    ("emerald", ["#ecfdf5", "#d1fae5", "#a7f3d0", "#6ee7b7", "#34d399", "#10b981", "#059669", "#047857", "#065f46", "#064e3b", "#022c22"]),
    ("teal", ["#f0fdfa", "#ccfbf1", "#99f6e4", "#5eead4", "#2dd4bf", "#14b8a6", "#0d9488", "#0f766e", "#115e59", "#134e4a", "#042f2e"]),
    ("cyan", ["#ecfeff", "#cffafe", "#a5f3fc", "#67e8f9", "#22d3ee", "#06b6d4", "#0891b2", "#0e7490", "#155e75", "#164e63", "#083344"]),
    ("sky", ["#f0f9ff", "#e0f2fe", "#bae6fd", "#7dd3fc", "#38bdf8", "#0ea5e9", "#0284c7", "#0369a1", "#075985", "#0c4a6e", "#082f49"]),
    ("blue", ["#eff6ff", "#dbeafe", "#bfdbfe", "#93c5fd", "#60a5fa", "#3b82f6", "#2563eb", "#1d4ed8", "#1e40af", "#1e3a8a", "#172554"]),
    ("indigo", ["#eef2ff", "#e0e7ff", "#c7d2fe", "#a5b4fc", "#818cf8", "#6366f1", "#4f46e5", "#4338ca", "#3730a3", "#312e81", "#1e1b4b"]),
    ("violet", ["#f5f3ff", "#ede9fe", "#ddd6fe", "#c4b5fd", "#a78bfa", "#8b5cf6", "#7c3aed", "#6d28d9", "#5b21b6", "#4c1d95", "#2e1065"]),
    ("purple", ["#faf5ff", "#f3e8ff", "#e9d5ff", "#d8b4fe", "#c084fc", "#a855f7", "#9333ea", "#7e22ce", "#6b21a8", "#581c87", "#3b0764"]),
    ("fuchsia", ["#fdf4ff", "#fae8ff", "#f5d0fe", "#f0abfc", "#e879f9", "#d946ef", "#c026d3", "#a21caf", "#86198f", "#701a75", "#4a044e"]),
    ("pink", ["#fdf2f8", "#fce7f3", "#fbcfe8", "#f9a8d4", "#f472b6", "#ec4899", "#db2777", "#be185d", "#9d174d", "#831843", "#500724"]),
    ("rose", ["#fff1f2", "#ffe4e6", "#fecdd3", "#fda4af", "#fb7185", "#f43f5e", "#e11d48", "#be123c", "#9f1239", "#881337", "#4c0519"]),
];
const SHADES: [&str; 11] = ["50", "100", "200", "300", "400", "500", "600", "700", "800", "900", "950"];

fn looks_like_color(v: &str) -> bool {
    let v = v.trim().to_ascii_lowercase();
    v.starts_with('#') || ["rgb(", "rgba(", "hsl(", "hsla(", "oklch(", "oklab(", "lab(", "lch(", "color-mix(", "color(", "var("].iter().any(|p| v.starts_with(p)) || matches!(v.as_str(), "transparent" | "currentcolor" | "white" | "black" | "red" | "blue" | "green" | "inherit")
}

fn looks_like_length(v: &str) -> bool {
    let v = v.trim();
    v.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-') || v.starts_with("calc(") || v.starts_with("clamp(") || v.starts_with("min(") || v.starts_with("max(")
}

/// Import deduplication can leave a larger breakpoint's rule earlier when it was
/// imported separately. Put transform rules in breakpoint order within their slots.
pub(crate) fn order_transform_rules(rules: &mut [&crate::StyleRule]) {
    let mut transforms: Vec<_> = rules.iter().enumerate().filter_map(|(i, &rule)| {
        if !rule.declarations.contains_key("transform") || !rule.declarations.keys().any(|key| key.starts_with("--sheet-tw-transform-")) {
            return None;
        }
        let width = rule.conditions.iter().filter_map(|condition| match condition {
            Condition::Media { query } => query.strip_prefix("(min-width: ")?.strip_suffix("px)")?.parse::<u32>().ok(),
            _ => None,
        }).max().unwrap_or_default();
        Some((i, width, rule))
    }).collect();
    let slots: Vec<_> = transforms.iter().map(|&(i, _, _)| i).collect();
    transforms.sort_by_key(|&(_, width, _)| width);
    for (slot, (_, _, rule)) in slots.into_iter().zip(transforms) {
        rules[slot] = rule;
    }
}

fn spacing_class(v: &str) -> Option<String> {
    let v = v.trim();
    if v == "1px" {
        return Some("px".into());
    }
    if v == "auto" {
        return Some("auto".into());
    }
    let n: f64 = v.strip_suffix("px")?.parse().ok()?;
    let step = n / 4.0;
    SPACING.contains(&step).then(|| if step.fract() == 0.0 { format!("{}", step as i64) } else { format!("{step}") })
}

/// An arbitrary value: spaces as `_`, underscores escaped.
fn arb(v: &str) -> String {
    format!("[{}]", v.trim().replace('_', "\\_").replace(' ', "_"))
}

fn color_class(v: &str) -> String {
    let lower = v.trim().to_ascii_lowercase();
    match lower.as_str() {
        "#fff" | "#ffffff" | "white" => return "white".into(),
        "#000" | "#000000" | "black" => return "black".into(),
        "transparent" => return "transparent".into(),
        "currentcolor" => return "current".into(),
        _ => {}
    }
    for (family, shades) in PALETTE {
        if let Some(i) = shades.iter().position(|s| *s == lower) {
            return format!("{family}-{}", SHADES[i]);
        }
    }
    arb(v)
}

fn length_class(prefix: &str, v: &str, fractions: bool) -> String {
    if let Some(s) = spacing_class(v) {
        return format!("{prefix}-{s}");
    }
    let v = v.trim();
    if fractions {
        match v {
            "100%" => return format!("{prefix}-full"),
            "50%" => return format!("{prefix}-1/2"),
            _ => {}
        }
    }
    if let Some(neg) = v.strip_prefix('-').and_then(spacing_class) {
        return format!("-{prefix}-{neg}");
    }
    format!("{prefix}-{}", arb(v))
}

fn find<'a>(t: &'a [(&'a str, &'a str)], value: &str) -> Option<&'a str> {
    t.iter().find(|(_, v)| *v == value.trim()).map(|(k, _)| *k)
}

fn with_key(prefix: &str, key: &str) -> String {
    if key.is_empty() { prefix.to_owned() } else { format!("{prefix}-{key}") }
}

/// Whether any declarations overlap in a way Tailwind's fixed utility order cannot express in
/// the author's order: a shorthand and one of its longhands both appear. Callers keep such a
/// block as inline CSS instead of classes so its computed style stays the same.
pub fn ambiguous(styles: &crate::Props) -> bool {
    let names: Vec<&str> = styles.keys().map(|k| k.as_str()).collect();
    names.iter().enumerate().any(|(i, &a)| names[i + 1..].iter().any(|&b| sets(a, b) || sets(b, a)))
}

/// Whether shorthand `a` sets `b` as one of its longhands.
fn sets(a: &str, b: &str) -> bool {
    let (a, b) = (crate::standard_name(a), crate::standard_name(b));
    if a == b {
        return false;
    }
    match a {
        "container" => matches!(b, "container-name" | "container-type"),
        "margin" => b.starts_with("margin-"),
        "padding" => b.starts_with("padding-"),
        "inset" => matches!(b, "top" | "right" | "bottom" | "left") || b.starts_with("inset-"),
        "border-width" => b.ends_with("-width") && b.starts_with("border-"),
        "border-style" => b.ends_with("-style") && b.starts_with("border-"),
        "border-color" => b.ends_with("-color") && b.starts_with("border-"),
        "border" => b.starts_with("border-") && !b.ends_with("-radius"),
        "border-radius" => b.starts_with("border-") && b.ends_with("-radius"),
        "border-top" | "border-right" | "border-bottom" | "border-left" => b.starts_with(&format!("{a}-")),
        "gap" | "grid-gap" => matches!(b, "row-gap" | "column-gap"),
        "grid-row-gap" => b == "row-gap",
        "grid-column-gap" => b == "column-gap",
        "place-items" => matches!(b, "align-items" | "justify-items"),
        "place-content" => matches!(b, "align-content" | "justify-content"),
        "place-self" => matches!(b, "align-self" | "justify-self"),
        "flex-flow" => matches!(b, "flex-direction" | "flex-wrap"),
        "flex" => matches!(b, "flex-grow" | "flex-shrink" | "flex-basis"),
        "overflow" => matches!(b, "overflow-x" | "overflow-y"),
        "grid-column" => b.starts_with("grid-column-"),
        "grid-row" => b.starts_with("grid-row-"),
        "background" => b.starts_with("background-"),
        "mask" => b.starts_with("mask-"),
        "font" => b.starts_with("font-") || b == "line-height",
        "text-decoration" => b.starts_with("text-decoration-"),
        "-webkit-text-stroke" => matches!(b, "text-stroke" | "text-stroke-width" | "text-stroke-color"),
        "outline" => b.starts_with("outline-"),
        "margin-inline" | "margin-block" | "padding-inline" | "padding-block" | "inset-inline" | "inset-block" => {
            b.starts_with(a) && b.ends_with("-start") || b.starts_with(a) && b.ends_with("-end")
        }
        "border-inline" | "border-block" => b.starts_with(a),
        "border-inline-start" | "border-inline-end" | "border-block-start" | "border-block-end" => b.starts_with(&format!("{a}-")),
        "border-inline-width" | "border-inline-style" | "border-inline-color"
        | "border-block-width" | "border-block-style" | "border-block-color" => {
            let suffix = a.rsplit_once('-').map_or("", |(_, s)| s);
            b.starts_with(&a[..a.len() - suffix.len()]) && b.ends_with(&format!("-{suffix}"))
        }
        _ => false,
    }
}

/// Tailwind classes for `styles`: utilities where one says exactly the same, else arbitrary
/// values, so `var(--token)` stays a token.
pub fn classes(styles: &crate::Props) -> String {
    let mut rest: BTreeMap<String, String> = styles.iter().map(|(k, v)| (k.as_ref().to_owned(), v.trim().to_owned())).collect();
    let mut out: Vec<String> = Vec::new();
    // Fixed utilities, the ones that say the most first.
    let mut fixed: Vec<&(&str, &[(&str, &str)])> = FIXED.iter().collect();
    fixed.sort_by_key(|(_, decls)| std::cmp::Reverse(decls.len()));
    for (class, decls) in fixed {
        if decls.iter().all(|(k, v)| rest.get(*k).is_some_and(|x| x == v)) {
            for (k, _) in decls.iter() {
                rest.remove(*k);
            }
            out.push((*class).to_owned());
        }
    }
    // Text sizes come with their line height.
    if let (Some(fs), lh) = (rest.get("font-size").cloned(), rest.get("line-height").cloned())
        && let Some((name, ..)) = TEXT_SIZES.iter().find(|(_, s, l)| *s == fs && lh.as_deref() == Some(*l))
    {
        rest.remove("font-size");
        rest.remove("line-height");
        out.push(format!("text-{name}"));
    }
    // Padding and margin shorthands as their side utilities.
    for property in ["padding", "margin"] {
        let short = if property == "padding" { "p" } else { "m" };
        if let Some(v) = rest.get(property).cloned() {
            let parts: Vec<&str> = v.split_whitespace().collect();
            let (t, r, b, l) = match parts.as_slice() {
                [a] => (*a, *a, *a, *a),
                [a, b] => (*a, *b, *a, *b),
                [a, b, c] => (*a, *b, *c, *b),
                [a, b, c, d] => (*a, *b, *c, *d),
                _ => continue,
            };
            rest.remove(property);
            if t == r && r == b && b == l {
                out.push(length_class(short, t, false));
            } else if t == b && l == r {
                out.push(length_class(&format!("{short}y"), t, false));
                out.push(length_class(&format!("{short}x"), l, false));
            } else {
                for (s, val) in [("t", t), ("r", r), ("b", b), ("l", l)] {
                    out.push(length_class(&format!("{short}{s}"), val, false));
                }
            }
        }
        // Equal opposite longhands as `px` / `py`.
        for (pair, a, b) in [("x", "left", "right"), ("y", "top", "bottom")] {
            let (ka, kb) = (format!("{property}-{a}"), format!("{property}-{b}"));
            if let (Some(va), Some(vb)) = (rest.get(&ka), rest.get(&kb))
                && va == vb
            {
                let v = va.clone();
                rest.remove(&ka);
                rest.remove(&kb);
                out.push(length_class(&format!("{short}{pair}"), &v, false));
            }
        }
    }
    // Background gradient with a colour behind it.
    for (k, v) in std::mem::take(&mut rest) {
        let class = match k.as_str() {
            "padding-top" => length_class("pt", &v, false),
            "padding-right" => length_class("pr", &v, false),
            "padding-bottom" => length_class("pb", &v, false),
            "padding-left" => length_class("pl", &v, false),
            "margin-top" => length_class("mt", &v, false),
            "margin-right" => length_class("mr", &v, false),
            "margin-bottom" => length_class("mb", &v, false),
            "margin-left" => length_class("ml", &v, false),
            "gap" => length_class("gap", &v, false),
            "row-gap" => length_class("gap-y", &v, false),
            "column-gap" => length_class("gap-x", &v, false),
            "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" => {
                let p = match k.as_str() {
                    "width" => "w",
                    "height" => "h",
                    "min-width" => "min-w",
                    "min-height" => "min-h",
                    "max-width" => "max-w",
                    _ => "max-h",
                };
                match v.as_str() {
                    "fit-content" => format!("{p}-fit"),
                    "min-content" => format!("{p}-min"),
                    "max-content" => format!("{p}-max"),
                    "100vw" if p.ends_with('w') => format!("{p}-screen"),
                    "100vh" if p.ends_with('h') => format!("{p}-screen"),
                    _ if p == "max-w" && find(MAX_WIDTHS, &v).is_some() => format!("max-w-{}", find(MAX_WIDTHS, &v).unwrap_or_default()),
                    _ => length_class(p, &v, true),
                }
            }
            "top" | "right" | "bottom" | "left" => length_class(&k, &v, true),
            "background" | "background-color" if looks_like_color(&v) => format!("bg-{}", color_class(&v)),
            "background" | "background-image" => format!("bg-{}", arb(&v)),
            "color" => format!("text-{}", color_class(&v)),
            "border-color" => format!("border-{}", color_class(&v)),
            "fill" => format!("fill-{}", color_class(&v)),
            "stroke" => format!("stroke-{}", color_class(&v)),
            "font-size" => if looks_like_length(&v) && !v.starts_with("var(") { format!("text-{}", arb(&v)) } else { format!("text-[length:{}", arb(&v).trim_start_matches('[')) },
            "font-weight" => find(WEIGHTS, &v).map(|w| format!("font-{w}")).unwrap_or_else(|| format!("font-{}", arb(&v))),
            "font-family" => find(FONTS, &v).map(|f| format!("font-{f}")).unwrap_or_else(|| format!("font-{}", arb(&v))),
            "line-height" => find(LEADING, &v).map(|l| format!("leading-{l}")).unwrap_or_else(|| length_class("leading", &v, false)),
            "letter-spacing" => find(TRACKING, &v).map(|t| format!("tracking-{t}")).unwrap_or_else(|| format!("tracking-{}", arb(&v))),
            "border-radius" => find(RADII, &v).map(|r| with_key("rounded", r)).unwrap_or_else(|| format!("rounded-{}", arb(&v))),
            "box-shadow" => find(SHADOWS, &v).map(|s| with_key("shadow", s)).unwrap_or_else(|| format!("shadow-{}", arb(&v))),
            "border-width" => match v.as_str() {
                "1px" => "border".into(),
                "0px" | "0" => "border-0".into(),
                _ => v.strip_suffix("px").filter(|n| n.chars().all(|c| c.is_ascii_digit())).map(|n| format!("border-{n}")).unwrap_or_else(|| format!("border-{}", arb(&v))),
            },
            "opacity" => v.parse::<f64>().ok().filter(|o| ((o * 100.0).round() - o * 100.0).abs() < 1e-6).map(|o| format!("opacity-{}", (o * 100.0).round())).unwrap_or_else(|| format!("opacity-{}", arb(&v))),
            "z-index" => v.parse::<i64>().map(|z| if z < 0 { format!("-z-{}", -z) } else { format!("z-{z}") }).unwrap_or_else(|_| format!("z-{}", arb(&v))),
            "filter" if v.starts_with("blur(") && v.ends_with(')') && !v[5..].contains(' ') => {
                let inner = &v[5..v.len() - 1];
                find(BLURS, inner).map(|b| with_key("blur", b)).unwrap_or_else(|| format!("blur-{}", arb(inner)))
            }
            "backdrop-filter" if v.starts_with("blur(") && v.ends_with(')') && !v[5..].contains(' ') => {
                let inner = &v[5..v.len() - 1];
                find(BLURS, inner).map(|b| with_key("backdrop-blur", b)).unwrap_or_else(|| format!("backdrop-blur-{}", arb(inner)))
            }
            _ => format!("[{k}:{}]", arb(&v).trim_start_matches('[').trim_end_matches(']')),
        };
        out.push(class);
    }
    out.join(" ")
}

