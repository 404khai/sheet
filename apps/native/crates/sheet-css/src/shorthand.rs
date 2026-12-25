//! Shorthands into longhands, after `var()` substitution.

use std::borrow::Cow;

use crate::color::parse_color;
use crate::length::{Length, Units, parse_length};
use crate::paint::BoxArea;
use crate::tokens::{corner_radii, four, function, split_top, split_ws};

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

/// The longhands of a `border-radius`: one radius for a round corner, two for an elliptical one.
fn corner_longhands(v: &str) -> Option<[(&'static str, Cow<'_, str>); 4]> {
    let names = ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"];
    let radii = corner_radii(v)?;
    Some(std::array::from_fn(|i| {
        let [x, y] = radii[i];
        (names[i], if x == y { Cow::Borrowed(x) } else { Cow::Owned(format!("{x} {y}")) })
    }))
}

fn is_border_style(s: &str) -> bool {
    matches!(s, "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset")
}

fn is_repeat_keyword(s: &str) -> bool {
    matches!(s, "repeat" | "no-repeat" | "repeat-x" | "repeat-y" | "space" | "round")
}

fn is_width(s: &str) -> bool {
    matches!(s, "thin" | "medium" | "thick") || s.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-') || s.starts_with("calc(")
}

/// `1px solid red` → (width, style, color), each defaulting as CSS does.
fn border_parts(v: &str) -> (String, String, String) {
    let mut width = "medium".to_owned();
    let mut style = "none".to_owned();
    let mut color = "currentcolor".to_owned();
    for p in split_ws(v) {
        let l = p.to_ascii_lowercase();
        if is_border_style(&l) {
            style = l;
        } else if parse_color(p).is_some() {
            color = p.to_owned();
        } else if is_width(&l) {
            width = p.to_owned();
        }
    }
    (width, style, color)
}

fn is_shorthand(name: &str) -> bool {
    matches!(
        name,
        "container"
            | "margin"
            | "padding"
            | "inset"
            | "border-width"
            | "border-style"
            | "border-color"
            | "border"
            | "border-top"
            | "border-right"
            | "border-bottom"
            | "border-left"
            | "border-radius"
            | "gap"
            | "grid-gap"
            | "grid-row-gap"
            | "grid-column-gap"
            | "place-items"
            | "place-content"
            | "place-self"
            | "flex-flow"
            | "flex"
            | "overflow"
            | "grid-column"
            | "grid-row"
            | "background"
            | "mask"
            | "font"
            | "text-decoration"
            | "-webkit-text-stroke"
            | "outline"
            | "margin-inline"
            | "margin-block"
            | "padding-inline"
            | "padding-block"
            | "inset-inline"
            | "inset-block"
            | "border-inline"
            | "border-block"
            | "border-inline-start"
            | "border-inline-end"
            | "border-block-start"
            | "border-block-end"
            | "border-inline-width"
            | "border-inline-style"
            | "border-inline-color"
            | "border-block-width"
            | "border-block-style"
            | "border-block-color"
    )
}

/// The property `name` is another name for: the prefixed ones a shorthand sets go by the standard
/// one, so the shorthand and the longhand reset each other.
fn standard_name(name: &str) -> &str {
    let standard = name.strip_prefix("-webkit-");
    standard.filter(|n| matches!(*n, "background-clip" | "mask" | "mask-image" | "mask-position" | "mask-size" | "mask-repeat")).unwrap_or(name)
}

/// Where the declaration of `name` goes in a block. Blocks are kept by name, which puts
/// `border-bottom-left-radius` ahead of `border-radius`; a longhand beside its shorthand counts
/// over it, so every shorthand goes first.
pub fn declaration_order(name: &str) -> (bool, &str) {
    let name = standard_name(name);
    (!is_shorthand(name), name)
}

/// Expands `name: value` into `emit(longhand, value)` with zero allocations for non-shorthands.
pub fn expand_into(name: &str, value: &str, mut emit: impl FnMut(&str, &str)) {
    let (name, v) = (standard_name(name), value.trim());
    if !is_shorthand(name) {
        emit(name, v);
        return;
    }
    match name {
        "grid-row-gap" => {
            emit("row-gap", v);
            return;
        }
        "grid-column-gap" => {
            emit("column-gap", v);
            return;
        }
        "gap" | "grid-gap" => {
            let p = split_ws(v);
            match p.len() {
                1 => {
                    emit("row-gap", p[0]);
                    emit("column-gap", p[0]);
                }
                2 => {
                    emit("row-gap", p[0]);
                    emit("column-gap", p[1]);
                }
                _ => {}
            }
            return;
        }
        "overflow" => {
            let p = split_ws(v);
            match p.len() {
                1 => {
                    emit("overflow-x", p[0]);
                    emit("overflow-y", p[0]);
                }
                2 => {
                    emit("overflow-x", p[0]);
                    emit("overflow-y", p[1]);
                }
                _ => {}
            }
            return;
        }
        "margin" | "padding" | "inset" => {
            let keys = match name {
                "margin" => ["margin-top", "margin-right", "margin-bottom", "margin-left"],
                "padding" => ["padding-top", "padding-right", "padding-bottom", "padding-left"],
                _ => ["top", "right", "bottom", "left"],
            };
            if v.eq_ignore_ascii_case("inherit")
                || v.eq_ignore_ascii_case("initial")
                || v.eq_ignore_ascii_case("unset")
                || v.eq_ignore_ascii_case("revert")
            {
                for k in keys {
                    emit(k, v);
                }
                return;
            }
            for (k, val) in keys.into_iter().zip(four(&split_ws(v)).into_iter().flatten()) {
                emit(k, val);
            }
            return;
        }
        "border-radius" => {
            for (k, val) in corner_longhands(v).into_iter().flatten() {
                emit(k, &val);
            }
            return;
        }
        _ => {}
    }
    for (k, val) in expand(name, v) {
        emit(&k, &val);
    }
}

/// Expands `name: value` into longhands; anything that is not a shorthand passes through.
pub fn expand(name: &str, value: &str) -> Vec<(String, String)> {
    let (name, v) = (standard_name(name), value.trim());
    let one = |n: &str, v: &str| vec![(n.to_owned(), v.to_owned())];
    let lower = v.to_ascii_lowercase();
    let global = matches!(lower.as_str(), "inherit" | "initial" | "unset" | "revert");
    let sides = |prefix: &str, suffix: &str| -> Vec<(String, String)> {
        if global {
            return SIDES.iter().map(|s| (format!("{prefix}{s}{suffix}"), v.to_owned())).collect();
        }
        match four(&split_ws(v)) {
            Some(vals) => SIDES.iter().zip(vals).map(|(s, x)| (format!("{prefix}{s}{suffix}"), x.to_owned())).collect(),
            None => Vec::new(),
        }
    };
    match name {
        "container" => {
            let (name, kind) = if global { (v, v) } else {
                v.split_once('/').map_or((v, "normal"), |(n, t)| (n.trim(), t.trim()))
            };
            vec![("container-name".into(), name.into()), ("container-type".into(), kind.into())]
        }
        "margin" => sides("margin-", ""),
        "padding" => sides("padding-", ""),
        "inset" => sides("", ""),
        "border-width" => sides("border-", "-width"),
        "border-style" => sides("border-", "-style"),
        "border-color" => sides("border-", "-color"),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let targets: Vec<&str> = if name == "border" { SIDES.to_vec() } else { vec![&name[7..]] };
            let (w, s, c) = if global { (v.to_owned(), v.to_owned(), v.to_owned()) } else { border_parts(v) };
            targets
                .into_iter()
                .flat_map(|side| {
                    [
                        (format!("border-{side}-width"), w.clone()),
                        (format!("border-{side}-style"), s.clone()),
                        (format!("border-{side}-color"), c.clone()),
                    ]
                })
                .collect()
        }
        "border-radius" => corner_longhands(v).into_iter().flatten().map(|(k, v)| (k.to_owned(), v.into_owned())).collect(),
        "gap" | "grid-gap" => {
            let p = split_ws(v);
            match p.len() {
                1 => vec![("row-gap".into(), p[0].into()), ("column-gap".into(), p[0].into())],
                2 => vec![("row-gap".into(), p[0].into()), ("column-gap".into(), p[1].into())],
                _ => Vec::new(),
            }
        }
        "grid-row-gap" => one("row-gap", v),
        "grid-column-gap" => one("column-gap", v),
        "place-items" | "place-content" | "place-self" => {
            let what = &name[6..];
            let p = split_ws(v);
            let (a, j) = match p.len() {
                1 => (p[0], p[0]),
                2 => (p[0], p[1]),
                _ => return Vec::new(),
            };
            vec![(format!("align-{what}"), a.into()), (format!("justify-{what}"), j.into())]
        }
        "flex-flow" => {
            let mut out = Vec::new();
            for p in split_ws(v) {
                if p.contains("wrap") {
                    out.push(("flex-wrap".into(), p.into()));
                } else {
                    out.push(("flex-direction".into(), p.into()));
                }
            }
            out
        }
        "flex" => {
            let (g, s, b) = match lower.as_str() {
                "none" => ("0", "0", "auto"),
                "auto" => ("1", "1", "auto"),
                "initial" => ("0", "1", "auto"),
                _ => {
                    let p = split_ws(v);
                    let num = |x: &str| x.parse::<f32>().is_ok();
                    match p.as_slice() {
                        [a] if num(a) => (*a, "1", "0%"),
                        [a] => ("1", "1", *a),
                        [a, b] if num(b) => (*a, *b, "0%"),
                        [a, b] => (*a, "1", *b),
                        [a, b, c] => (*a, *b, *c),
                        _ => return Vec::new(),
                    }
                }
            };
            vec![("flex-grow".into(), g.into()), ("flex-shrink".into(), s.into()), ("flex-basis".into(), b.into())]
        }
        "overflow" => {
            let p = split_ws(v);
            let (x, y) = match p.len() {
                1 => (p[0], p[0]),
                2 => (p[0], p[1]),
                _ => return Vec::new(),
            };
            vec![("overflow-x".into(), x.into()), ("overflow-y".into(), y.into())]
        }
        "grid-column" | "grid-row" => {
            let p = split_top(v, '/');
            let start = p.first().copied().unwrap_or("auto");
            let end = p.get(1).copied().unwrap_or("auto");
            vec![(format!("{name}-start"), start.into()), (format!("{name}-end"), end.into())]
        }
        "background" if global => ["color", "image", "position", "repeat", "size", "origin", "clip"].map(|part| (format!("background-{part}"), v.to_owned())).to_vec(),
        "background" => background(v),
        "mask" if global => ["image", "position", "size", "repeat"].map(|part| (format!("mask-{part}"), v.to_owned())).to_vec(),
        "-webkit-text-stroke" if global => ["width", "color"].map(|part| (format!("-webkit-text-stroke-{part}"), v.to_owned())).to_vec(),
        "mask" => {
            background(v).into_iter().filter_map(|(k, v)| {
                let part = k.strip_prefix("background-").filter(|part| !matches!(*part, "color" | "origin" | "clip"))?;
                Some((format!("mask-{part}"), v))
            }).collect()
        }
        "font" => font(v),
        "text-decoration" => {
            let line = split_ws(v).into_iter().filter(|p| matches!(p.to_ascii_lowercase().as_str(), "underline" | "overline" | "line-through" | "none")).collect::<Vec<_>>().join(" ");
            let color = split_ws(v).into_iter().find(|p| parse_color(p).is_some() && !matches!(p.to_ascii_lowercase().as_str(), "none"));
            let parts = split_ws(v);
            let style = parts.iter().find(|p| matches!(p.to_ascii_lowercase().as_str(), "solid" | "double" | "dotted" | "dashed" | "wavy"));
            let thickness = parts.iter().find(|p| p.starts_with(|c: char| c.is_ascii_digit() || c == '.') || p.starts_with("calc("));
            vec![
                ("text-decoration-line".to_owned(), if line.is_empty() { "none".into() } else { line }),
                ("text-decoration-style".into(), style.copied().unwrap_or("solid").into()),
                ("text-decoration-color".into(), color.unwrap_or("currentcolor").into()),
                ("text-decoration-thickness".into(), thickness.copied().unwrap_or("auto").into()),
            ]
        }
        "-webkit-text-stroke" => {
            let parts = split_ws(v);
            let color = parts.iter().find(|p| parse_color(p).is_some());
            let width = parts.iter().find(|p| Some(*p) != color);
            vec![
                ("-webkit-text-stroke-width".into(), width.copied().unwrap_or("0").into()),
                ("-webkit-text-stroke-color".into(), color.copied().unwrap_or("currentcolor").into()),
            ]
        }
        "outline" => {
            let (w, s, c) = border_parts(v);
            vec![("outline-width".into(), w), ("outline-style".into(), s), ("outline-color".into(), c)]
        }
        "margin-inline" | "margin-block" | "padding-inline" | "padding-block" | "inset-inline" | "inset-block" => {
            let p = split_ws(v);
            let (a, b) = match p.len() {
                1 => (p[0], p[0]),
                2 => (p[0], p[1]),
                _ => return Vec::new(),
            };
            vec![(format!("{name}-start"), a.into()), (format!("{name}-end"), b.into())]
        }
        "border-inline-width" | "border-inline-style" | "border-inline-color" | "border-block-width" | "border-block-style" | "border-block-color" => {
            let (axis, part) = name[7..].split_once('-').unwrap_or(("inline", "width"));
            let p = split_ws(v);
            let (a, b) = match p.len() {
                1 => (p[0], p[0]),
                2 => (p[0], p[1]),
                _ => return Vec::new(),
            };
            vec![(format!("border-{axis}-start-{part}"), a.into()), (format!("border-{axis}-end-{part}"), b.into())]
        }
        "border-inline" | "border-block" | "border-inline-start" | "border-inline-end" | "border-block-start" | "border-block-end" => {
            let targets: Vec<String> = if matches!(name, "border-inline" | "border-block") {
                vec![format!("{name}-start"), format!("{name}-end")]
            } else {
                vec![name.to_owned()]
            };
            let (w, s, c) = if global { (v.to_owned(), v.to_owned(), v.to_owned()) } else { border_parts(v) };
            targets
                .into_iter()
                .flat_map(|t| [(format!("{t}-width"), w.clone()), (format!("{t}-style"), s.clone()), (format!("{t}-color"), c.clone())])
                .collect()
        }
        "-webkit-text-fill-color" => one("-webkit-text-fill-color", v),
        _ => one(name, v),
    }
}

/// The words of one background layer; `0 0/20px` needs no spaces around its slash.
fn layer_parts(layer: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    for part in split_ws(layer) {
        for (k, piece) in split_top(part, '/').into_iter().enumerate() {
            parts.extend((k > 0).then_some("/"));
            parts.extend((!piece.is_empty()).then_some(piece));
        }
    }
    parts
}

/// Whether `v` is a `background` value. CSS drops the whole declaration when any part of it is not.
pub(crate) fn valid_background(v: &str) -> bool {
    let lower = v.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "inherit" | "initial" | "unset" | "revert") {
        return true;
    }
    let units = Units { em: 16.0, rem: 16.0, vw: 1280.0, vh: 720.0 };
    let length = |p: &str| matches!(parse_length(p, &units), Some(Length::Calc { .. }));
    let layers = split_top(&lower, ',');
    let last = layers.len() - 1;
    layers.iter().enumerate().all(|(i, layer)| {
        let parts = layer_parts(layer);
        let (mut images, mut colors, mut positions, mut repeats, mut boxes, mut attachments, mut sized) = (0, 0, 0, 0, 0, 0, false);
        let mut after_position = false;
        let mut j = 0;
        while j < parts.len() {
            let p = parts[j];
            let positioned = std::mem::take(&mut after_position);
            j += 1;
            if p == "/" {
                let sizes = parts[j..].iter().take(2).take_while(|p| matches!(**p, "auto" | "cover" | "contain") || length(p)).count();
                if !positioned || sized || sizes == 0 {
                    return false;
                }
                sized = true;
                j += sizes;
            } else if matches!(p, "left" | "right" | "top" | "bottom" | "center") || length(p) {
                positions += 1;
                after_position = true;
            } else if is_repeat_keyword(p) {
                repeats += 1;
            } else if matches!(p, "border-box" | "padding-box" | "content-box" | "text") {
                boxes += 1;
            } else if matches!(p, "scroll" | "fixed" | "local") {
                attachments += 1;
            } else if parse_color(p).is_some() {
                colors += 1;
            } else {
                match function(p) {
                    // Real CSS this renderer doesn't draw must not take the rest of the value with it.
                    Some((name, _)) if matches!(name.as_str(), "lab" | "lch" | "oklab" | "hwb" | "color" | "light-dark") => colors += 1,
                    Some((name, _)) if name == "url" || name.ends_with("gradient") || name.ends_with("image-set") || name.ends_with("cross-fade") => images += 1,
                    None if p == "none" => images += 1,
                    _ => return false,
                }
            }
        }
        !parts.is_empty() && images <= 1 && positions <= 4 && repeats <= 2 && boxes <= 2 && attachments <= 1 && colors <= usize::from(i == last)
    })
}

fn background(v: &str) -> Vec<(String, String)> {
    let layers = split_top(v, ',');
    let mut images = Vec::new();
    let mut sizes = Vec::new();
    let mut positions = Vec::new();
    let mut repeats = Vec::new();
    let mut origins = Vec::new();
    let mut clips = Vec::new();
    let mut color: Option<String> = None;
    for (i, layer) in layers.iter().enumerate() {
        let mut image = "none".to_owned();
        let mut size = "auto".to_owned();
        let mut position = Vec::new();
        let mut repeat = Vec::new();
        let mut boxes = Vec::new();
        let mut text = false;
        let parts = layer_parts(layer);
        let mut j = 0;
        while j < parts.len() {
            let p = parts[j];
            let pl = p.to_ascii_lowercase();
            if pl.contains("gradient(") || pl.starts_with("url(") {
                image = p.to_owned();
            } else if p == "/" {
                // position / size
                let mut s = Vec::new();
                while j + 1 < parts.len() && s.len() < 2 && (is_width(parts[j + 1]) || matches!(parts[j + 1], "auto" | "cover" | "contain")) {
                    s.push(parts[j + 1]);
                    j += 1;
                }
                if !s.is_empty() {
                    size = s.join(" ");
                }
            } else if matches!(pl.as_str(), "left" | "right" | "top" | "bottom" | "center") || is_width(p) || p.ends_with('%') {
                position.push(p);
            } else if is_repeat_keyword(&pl) && repeat.len() < 2 {
                repeat.push(pl);
            } else if BoxArea::parse(&pl).is_some() && boxes.len() < 2 {
                boxes.push(pl);
            } else if pl == "text" {
                text = true;
            } else if i + 1 == layers.len() && parse_color(p).is_some() {
                color = Some(p.to_owned());
            }
            j += 1;
        }
        images.push(image);
        sizes.push(size);
        positions.push(if position.is_empty() { "0% 0%".to_owned() } else { position.join(" ") });
        repeats.push(if repeat.is_empty() { "repeat".to_owned() } else { repeat.join(" ") });
        // One box is both where the layer starts and where it ends; two are one of each.
        origins.push(boxes.first().map_or("padding-box", String::as_str).to_owned());
        clips.push(if text { "text" } else { boxes.last().map_or("border-box", String::as_str) }.to_owned());
    }
    // Every longhand, so that what the shorthand leaves out goes back to its initial value.
    vec![
        ("background-color".to_owned(), color.unwrap_or_else(|| "transparent".into())),
        ("background-image".to_owned(), images.join(", ")),
        ("background-position".to_owned(), positions.join(", ")),
        ("background-repeat".to_owned(), repeats.join(", ")),
        ("background-size".to_owned(), sizes.join(", ")),
        ("background-origin".to_owned(), origins.join(", ")),
        ("background-clip".to_owned(), clips.join(", ")),
    ]
}

fn font(v: &str) -> Vec<(String, String)> {
    let parts = split_ws(v);
    // The size is the first token that parses as one, optionally `size/line-height`.
    let Some(size_at) = parts.iter().position(|p| {
        let s = p.split('/').next().unwrap_or("");
        // A bare number is a weight; a size has a unit.
        let sized = crate::length::split_number(s).is_some_and(|(_, unit)| !unit.is_empty());
        sized || matches!(s, "small" | "medium" | "large" | "x-large" | "xx-large" | "smaller" | "larger")
    }) else {
        return Vec::new();
    };
    let mut out = vec![
        ("font-style".to_owned(), "normal".to_owned()),
        ("font-weight".to_owned(), "normal".to_owned()),
        ("line-height".to_owned(), "normal".to_owned()),
        // Reset by the shorthand, which has no syntax to set them.
        ("font-variant-numeric".to_owned(), "normal".to_owned()),
        ("font-feature-settings".to_owned(), "normal".to_owned()),
    ];
    for p in &parts[..size_at] {
        let l = p.to_ascii_lowercase();
        if l == "italic" || l == "oblique" {
            out[0].1 = l;
        } else if l == "bold" || l == "bolder" || l == "lighter" || l.parse::<f32>().is_ok() {
            out[1].1 = l;
        }
    }
    let size = parts[size_at];
    let (size, lh) = match size.split_once('/') {
        Some((s, l)) => (s, Some(l)),
        None => (size, None),
    };
    out.push(("font-size".into(), size.into()));
    let mut rest = &parts[size_at + 1..];
    let mut lh = lh.map(str::to_owned);
    if lh.is_none() && rest.first() == Some(&"/") && rest.len() > 1 {
        lh = Some(rest[1].to_owned());
        rest = &rest[2..];
    }
    if let Some(l) = lh {
        out[2].1 = l;
    }
    if !rest.is_empty() {
        out.push(("font-family".into(), rest.join(" ")));
    }
    out
}
