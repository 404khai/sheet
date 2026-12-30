use crate::{color::parse_color, length::{Units, parse_length}, paint, selector::{Pseudo, Selector}, style, tokens};

pub fn supports_matches(query: &str) -> bool {
    fn condition(s: &str, depth: u8) -> Option<bool> {
        if depth >= 32 { return None; }
        let term = |part: &str| {
            if let Some((name, body)) = tokens::function(part) {
                return Some(name == "selector" && crate::selector::parse_list(body).is_some_and(|list| {
                    list.len() == 1 && list.iter().all(supported_selector)
                }));
            }
            let inner = part.strip_prefix('(')?.strip_suffix(')')?.trim();
            if let Some((property, value)) = tokens::split_once_top(inner, ':') {
                return Some(supports_declaration(property, value));
            }
            condition(inner, depth + 1)
        };
        let parts = tokens::split_ws(s);
        if let [not, part] = parts.as_slice() && not.eq_ignore_ascii_case("not") {
            return Some(!term(part)?);
        }
        let mut result = term(parts.first()?)?;
        let mut join = None;
        for pair in parts[1..].chunks(2) {
            let [operator, value] = pair else { return None };
            let and = operator.eq_ignore_ascii_case("and");
            if !and && !operator.eq_ignore_ascii_case("or") || join.is_some_and(|prev| prev != and) { return None; }
            join = Some(and);
            let right = term(value)?;
            result = if and { result && right } else { result || right };
        }
        Some(result)
    }
    balanced(query) && condition(query, 0) == Some(true)
}

fn balanced(s: &str) -> bool {
    let mut depth = 0;
    let mut quote = None;
    let mut escaped = false;
    for c in s.chars() {
        if std::mem::take(&mut escaped) { continue; }
        if c == '\\' { escaped = true; continue; }
        if let Some(q) = quote {
            if q == c { quote = None; }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if !(0..=32).contains(&depth) { return false; }
        }
    }
    !escaped && quote.is_none() && depth == 0
}

fn supported_selector(selector: &Selector) -> bool {
    selector.parts.iter().all(|(part, _)| part.pseudos.iter().all(|pseudo| match pseudo {
        Pseudo::Never | Pseudo::Has => false,
        Pseudo::Not(list) | Pseudo::Is(list) | Pseudo::Where(list) | Pseudo::NthChild { of: Some(list), .. } => list.iter().all(supported_selector),
        _ => true,
    }))
}

pub fn supports_declaration(property: &str, value: &str) -> bool {
    let name = property.trim().to_ascii_lowercase();
    let value = value.trim().to_ascii_lowercase();
    let v = value.as_str();
    if v.is_empty() || !balanced(v) || tokens::split_once_top(v, ';').is_some() || v.ends_with("!important") { return false; }
    if name.starts_with("--") { return name.len() > 2 && !name.contains(char::is_whitespace); }
    let units = Units { em: 16., rem: 16., vw: 1280., vh: 720. };
    let numeric = |s: &str| s.parse::<f32>().ok().filter(|n| n.is_finite());
    let size = |s: &str| parse_length(s, &units).and_then(|l| l.resolve(100.)).is_some_and(f32::is_finite);
    let wide = matches!(v, "initial" | "inherit" | "unset" | "revert")
        || v.contains("var(") && v.match_indices("var(").all(|(at, _)| {
            v[at + 4..].trim_start().starts_with("--") && !v[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        });
    let supported = match name.as_str() {
        "display" => style::display(v).is_some(),
        "position" => matches!(v, "absolute" | "fixed" | "sticky" | "relative" | "static" | "-webkit-sticky"),
        "color" | "background-color" | "-webkit-text-fill-color" | "fill" | "stroke" => parse_color(v).is_some(),
        "background" | "background-image" | "mask-image" | "-webkit-mask-image" => name == "background" && parse_color(v).is_some()
            || tokens::split_top(v, ',').iter().all(|s| *s == "none" || paint::parse_image(s, &units).is_some()),
        "background-position" | "mask-position" | "-webkit-mask-position" => tokens::split_top(v, ',').into_iter().all(|s| paint::is_position(s, &units)),
        "background-size" | "mask-size" | "-webkit-mask-size" => tokens::split_top(v, ',').into_iter().all(|s| paint::TileSize::parse(s, &units).is_some()),
        "background-origin" => tokens::split_top(v, ',').into_iter().all(|s| paint::BoxArea::parse(s).is_some()),
        "background-clip" | "-webkit-background-clip" => tokens::split_top(v, ',').into_iter().all(|s| paint::BackgroundClip::parse(s).is_some()),
        "filter" => v == "none" || tokens::split_ws(v).into_iter().all(|f| paint::filter_op(f, &units).is_some()),
        "backdrop-filter" | "-webkit-backdrop-filter" => v == "none" || tokens::split_ws(v).into_iter().all(|f| {
            matches!(paint::filter_op(f, &units), Some(paint::FilterOp::Blur(_) | paint::FilterOp::Color(_)))
        }),
        crate::effects::PROPERTY => crate::effects::parse(v).is_some(),
        sheet_model::material::PROPERTY => v == "none" || sheet_model::material::Material::parse(v).is_some(),
        "mix-blend-mode" => v == "normal" || paint::parse_blend(v) != paint::Blend::Normal,
        "background-blend-mode" => tokens::split_top(v, ',').into_iter()
            .all(|s| s == "normal" || paint::parse_blend(s) != paint::Blend::Normal),
        "clip-path" | "-webkit-clip-path" => v == "none" || paint::parse_clip(v, &units).is_some(),
        "outline-width" => matches!(v, "thin" | "medium" | "thick") || (!v.starts_with('-') && size(v)),
        "outline-style" => matches!(v, "none" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" | "auto"),
        "outline-color" => parse_color(v).is_some(),
        "accent-color" => v == "auto" || parse_color(v).is_some(),
        "appearance" | "-webkit-appearance" => matches!(v, "none" | "auto" | "button" | "checkbox" | "listbox" | "menulist"
            | "menulist-button" | "meter" | "progress-bar" | "radio" | "searchfield" | "textarea" | "textfield"),
        "outline-offset" | "text-indent" => size(v),
        "word-spacing" => v == "normal" || size(v),
        "writing-mode" => matches!(v, "horizontal-tb" | "vertical-rl" | "vertical-lr" | "sideways-rl" | "sideways-lr"),
        "overflow-wrap" | "word-wrap" => matches!(v, "normal" | "break-word" | "anywhere"),
        "background-repeat" | "mask-repeat" | "-webkit-mask-repeat" => tokens::split_top(v, ',').into_iter().all(|s| style::BackgroundRepeat::parse(s).is_some()),
        "box-sizing" => matches!(v, "border-box" | "content-box"),
        "box-shadow" | "text-shadow" => v == "none" || !paint::parse_shadows(v, &units).is_empty(),
        "transform" => v == "none" || !paint::parse_transforms(v, &units).is_empty(),
        "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" | "flex-basis" =>
            (v == "none" && name.starts_with("max-")) || parse_length(v, &units).is_some(),
        "top" | "right" | "bottom" | "left" | "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => v == "auto" || size(v),
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" | "row-gap" | "column-gap" =>
            v == "normal" && name.ends_with("gap") || !v.starts_with('-') && size(v),
        "flex-direction" => matches!(v, "column" | "row" | "column-reverse" | "row-reverse"),
        "flex-wrap" => matches!(v, "nowrap" | "wrap" | "wrap-reverse"),
        "flex-grow" | "flex-shrink" => numeric(v).is_some_and(|n| n >= 0.),
        "align-items" | "justify-content" | "align-self" | "align-content" | "justify-items" | "justify-self" => style::align(v).is_some(),
        "grid-template-columns" | "grid-template-rows" => style::track_list(v, &units).is_some(),
        "grid-auto-flow" => matches!(v, "row" | "column"),
        "overflow-x" | "overflow-y" => matches!(v, "visible" | "hidden" | "clip" | "scroll" | "auto"),
        "visibility" => matches!(v, "visible" | "hidden" | "collapse"),
        "opacity" => numeric(v.strip_suffix('%').unwrap_or(v)).is_some(),
        "z-index" | "order" => v.parse::<i32>().is_ok() || name == "z-index" && v == "auto",
        "aspect-ratio" => v == "auto" || {
            let ratio = v.strip_prefix("auto").filter(|r| r.starts_with(char::is_whitespace))
                .or_else(|| v.strip_suffix("auto").filter(|r| r.ends_with(char::is_whitespace)))
                .unwrap_or(v);
            let part = |x: &str| numeric(x.trim()).is_some_and(|n| n >= 0.);
            match tokens::split_top(ratio, '/').as_slice() {
                [a] => part(a),
                [a, b] => part(a) && part(b),
                _ => false,
            }
        },
        "object-fit" => matches!(v, "contain" | "cover" | "fill" | "none" | "scale-down"),
        "object-position" => paint::is_position(v, &units),
        "font-family" => tokens::split_top(v, ',').iter().all(|f| !f.is_empty()),
        "font-size" => style::font_size(v, 16., 16., &units).is_some_and(|n| n >= 0.),
        "font-weight" => matches!(v, "normal" | "bold" | "bolder" | "lighter") || numeric(v).is_some_and(|n| (1.0..=1000.0).contains(&n)),
        "font-style" => matches!(v, "italic" | "oblique" | "normal"),
        "white-space" => matches!(v, "normal" | "nowrap" | "pre" | "pre-wrap" | "pre-line" | "break-spaces"),
        "text-align" => matches!(v, "left" | "right" | "start" | "end" | "center" | "justify"),
        "text-transform" => matches!(v, "none" | "uppercase" | "lowercase" | "capitalize"),
        "line-height" => v == "normal" || size(v) || numeric(v).is_some_and(|n| n >= 0.),
        "letter-spacing" => v == "normal" || size(v),
        "font-variant-numeric" => style::NumericVariant::parse(v).is_some(),
        "font-feature-settings" => v == "normal" || style::parse_features(v).is_some(),
        "text-overflow" => matches!(v, "clip" | "ellipsis"),
        "line-clamp" | "-webkit-line-clamp" => v.parse::<u32>().is_ok_and(|n| n > 0),
        "container-type" => matches!(v, "normal" | "size" | "inline-size"),
        "gap" | "padding" | "margin" | "inset" | "overflow" | "flex" | "flex-flow" | "border-radius"
        | "border-width" | "border-style" | "border-color" => {
            let expanded = crate::shorthand::expand(&name, v);
            !expanded.is_empty() && expanded.iter().all(|(k, v)| k != &name && supports_declaration(k, v))
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "border-inline" | "border-block"
        | "border-inline-start" | "border-inline-end" | "border-block-start" | "border-block-end" => {
            let parts = tokens::split_ws(v);
            let (mut w, mut s, mut c) = (false, false, false);
            !parts.is_empty() && parts.into_iter().all(|t| {
                if !s && matches!(t, "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset") {
                    s = true; true
                } else if !w && (matches!(t, "thin" | "medium" | "thick") || (!crate::length::negative_literal(t) && size(t))) {
                    w = true; true
                } else if !c && parse_color(t).is_some() {
                    c = true; true
                } else {
                    false
                }
            })
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" =>
            matches!(v, "thin" | "medium" | "thick") || (!crate::length::negative_literal(v) && size(v)),
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" =>
            matches!(v, "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset"),
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" =>
            parse_color(v).is_some(),
        "border-top-left-radius" | "border-top-right-radius" | "border-bottom-left-radius" | "border-bottom-right-radius" =>
            tokens::split_ws(v).len() <= 2 && tokens::split_ws(v).into_iter().all(|r| !crate::length::negative_literal(r) && size(r)),
        "direction" => matches!(v, "ltr" | "rtl"),
        "unicode-bidi" => matches!(v, "normal" | "embed" | "isolate" | "bidi-override" | "isolate-override" | "plaintext"),
        "margin-inline" | "margin-block" | "padding-inline" | "padding-block" | "inset-inline" | "inset-block"
        | "border-inline-width" | "border-inline-style" | "border-inline-color" | "border-block-width" | "border-block-style" | "border-block-color" => {
            let expanded = crate::shorthand::expand(&name, v);
            !expanded.is_empty() && expanded.iter().all(|(k, v)| k != &name && supports_declaration(k, v))
        }
        logical => match style::physical_property(logical, style::Direction::Ltr) {
            Some(physical) => supports_declaration(&physical, v),
            None => return false,
        },
    };
    wide || supported
}
