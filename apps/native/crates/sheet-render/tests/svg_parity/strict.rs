//! What makes a file strict SVG 1.1, checked on the file alone.

use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::{Document, Node};

const SVG: &str = "http://www.w3.org/2000/svg";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// Every element of SVG 1.1 a static picture has a use for, without those left out on purpose:
/// `pattern` and `marker`, which design tools read badly.
const ELEMENTS: &[&str] = &[
    "a", "circle", "clipPath", "defs", "ellipse", "feBlend", "feColorMatrix", "feComponentTransfer", "feComposite", "feConvolveMatrix",
    "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feFlood", "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur",
    "feImage", "feMerge", "feMergeNode", "feMorphology", "feOffset", "fePointLight", "feSpecularLighting", "feSpotLight", "feTile",
    "feTurbulence", "filter", "g", "image", "line", "linearGradient", "mask", "path", "polygon", "polyline", "radialGradient", "rect", "stop",
    "svg", "switch", "symbol", "text", "textPath", "title", "tref", "tspan", "use", "view",
];

/// Every attribute of SVG 1.1 a static picture has a use for, from the attribute index of the
/// specification: without those of markers, patterns, fonts, scripts, animations and style sheets.
const ATTRIBUTES: &[&str] = &[
    "alignment-baseline", "amplitude", "azimuth", "baseFrequency", "baseline-shift", "bias", "clip", "clip-path", "clip-rule", "clipPathUnits",
    "color", "color-interpolation", "color-interpolation-filters", "color-rendering", "cx", "cy", "d", "diffuseConstant", "direction", "display",
    "divisor", "dominant-baseline", "dx", "dy", "edgeMode", "elevation", "exponent", "fill", "fill-opacity", "fill-rule", "filter", "filterRes",
    "filterUnits", "flood-color", "flood-opacity", "font-family", "font-size", "font-size-adjust", "font-stretch", "font-style", "font-variant",
    "font-weight", "fx", "fy", "glyph-orientation-horizontal", "glyph-orientation-vertical", "gradientTransform", "gradientUnits", "height", "id",
    "image-rendering", "in", "in2", "intercept", "k1", "k2", "k3", "k4", "kernelMatrix", "kernelUnitLength", "kerning", "lengthAdjust",
    "letter-spacing", "lighting-color", "limitingConeAngle", "mask", "maskContentUnits", "maskUnits", "method", "mode", "numOctaves", "offset",
    "opacity", "operator", "order", "overflow", "pathLength", "points", "pointsAtX", "pointsAtY", "pointsAtZ", "preserveAlpha",
    "preserveAspectRatio", "primitiveUnits", "r", "radius", "requiredExtensions", "requiredFeatures", "result", "rotate", "rx", "ry", "scale",
    "seed", "shape-rendering", "slope", "spacing", "specularConstant", "specularExponent", "spreadMethod", "startOffset", "stdDeviation",
    "stitchTiles", "stop-color", "stop-opacity", "stroke", "stroke-dasharray", "stroke-dashoffset", "stroke-linecap", "stroke-linejoin",
    "stroke-miterlimit", "stroke-opacity", "stroke-width", "style", "surfaceScale", "systemLanguage", "tableValues", "targetX", "targetY",
    "text-anchor", "text-decoration", "text-rendering", "textLength", "transform", "type", "unicode-bidi", "values", "version", "viewBox",
    "visibility", "width", "word-spacing", "writing-mode", "x", "x1", "x2", "xChannelSelector", "y", "y1", "y2", "yChannelSelector", "z",
];

/// Whether SVG 1.1 has an attribute on an element. Some went to more of them later on.
fn has(tag: &str, name: &str) -> bool {
    ATTRIBUTES.contains(&name) && match name {
        "pathLength" => tag == "path",
        "transform" => !matches!(tag, "svg" | "symbol"),
        "x" | "y" | "width" | "height" => tag != "symbol",
        _ => true,
    }
}

/// What a clip path can hold, next to a `use` that points right at one of these.
const CUTS: &[&str] = &["path", "rect", "circle", "ellipse", "line", "polyline", "polygon", "text"];

const PAINTS: &[&str] = &["fill", "stroke", "stop-color", "flood-color", "lighting-color", "color"];
const NUMBERS: &[&str] = &[
    "x", "y", "width", "height", "rx", "ry", "cx", "cy", "r", "fx", "fy", "x1", "y1", "x2", "y2", "dx", "dy", "stdDeviation", "offset",
    "opacity", "fill-opacity", "stroke-opacity", "stop-opacity", "flood-opacity", "stroke-width", "stroke-dasharray", "stroke-dashoffset",
    "font-size", "letter-spacing", "word-spacing", "viewBox", "values",
];

pub fn is_ncname(name: &str) -> bool {
    let starts = |c: char| {
        c == '_' || c.is_ascii_alphabetic()
            || matches!(c, '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}'
                | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}'
                | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
    };
    let goes_on = |c: char| {
        starts(c) || c.is_ascii_digit() || matches!(c, '-' | '.' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
    };
    name.chars().next().is_some_and(starts) && name.chars().skip(1).all(goes_on)
}

/// The ids a value points at as `url(#id)`.
fn targets(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).map(|rest| rest.split(')').next().unwrap_or_default().trim_matches(['"', '\'']).trim_start_matches('#'))
}

/// Everything wrong with `svg`, which is nothing in a strict file.
pub fn faults(svg: &str) -> Vec<String> {
    let mut out = Vec::new();
    for c in svg.chars() {
        let allowed = matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..);
        if !allowed {
            out.push(format!("a character XML 1.0 has no place for: {c:?}"));
        }
    }
    // This also refuses an attribute that is there twice, and an element that isn't closed.
    let doc = match Document::parse(svg) {
        Ok(doc) => doc,
        Err(e) => {
            out.push(format!("malformed: {e}"));
            return out;
        }
    };
    let root = doc.root_element();
    if root.tag_name().name() != "svg" || root.attribute("version") != Some("1.1") {
        out.push("the root is no SVG 1.1".into());
    }
    let (w, h) = (root.attribute("width").unwrap_or_default(), root.attribute("height").unwrap_or_default());
    if root.attribute("viewBox") != Some(format!("0 0 {w} {h}").as_str()) {
        out.push("the view box isn't the size".into());
    }
    let mut ids: HashMap<&str, Node> = HashMap::new();
    for node in doc.descendants().filter(Node::is_element) {
        if let Some(id) = node.attribute("id") {
            if ids.insert(id, node).is_some() {
                out.push(format!("two elements are called {id:?}"));
            }
            if !is_ncname(id) {
                out.push(format!("{id:?} is no name in XML"));
            }
            let defined = node.ancestors().skip(1).any(|up| up.has_tag_name("defs") && up.parent() == Some(root));
            if id.starts_with("__sh_") && !defined && !id.starts_with("__sh_s") {
                out.push(format!("a layer is called {id:?}, which only definitions are"));
            }
        }
    }
    for node in doc.descendants().filter(Node::is_element) {
        out.extend(element_faults(&node, root, &ids).into_iter().map(|fault| format!("<{}>: {fault}", node.tag_name().name())));
    }
    out
}

fn element_faults<'a>(node: &Node<'a, 'a>, root: Node<'a, 'a>, ids: &HashMap<&'a str, Node<'a, 'a>>) -> Vec<String> {
    let mut out = Vec::new();
    let tag = node.tag_name().name();
    if node.tag_name().namespace() != Some(SVG) || !ELEMENTS.contains(&tag) {
        out.push("isn't an element of SVG 1.1 this writes".into());
    }
    if tag == "title" && node.parent() != Some(root) {
        out.push("would show as a tooltip".into());
    }
    if node.parent_element().is_some_and(|up| up.has_tag_name("clipPath")) {
        let used = node.attribute((XLINK, "href")).and_then(|v| v.strip_prefix('#')).and_then(|id| ids.get(id)).filter(|_| tag == "use");
        if !CUTS.contains(&used.map_or(tag, |used| used.tag_name().name())) {
            out.push("can't be in a clip path".into());
        }
    }
    let own = node.attribute("id").unwrap_or_default();
    // What came with an inline SVG keeps its own units.
    let made = own.starts_with("__sh_") && !own.starts_with("__sh_s");
    if made && tag == "filter" {
        let sized = ["x", "y", "width", "height"].iter().all(|name| node.has_attribute(*name));
        if node.attribute("filterUnits") != Some("userSpaceOnUse") || node.attribute("color-interpolation-filters") != Some("sRGB") || !sized {
            out.push("doesn't say where and in which colors it works".into());
        }
    }
    if made && tag == "mask" && node.attribute("maskUnits") != Some("userSpaceOnUse") {
        out.push("doesn't say where it works".into());
    }
    for attribute in node.attributes() {
        let (name, value) = (attribute.name(), attribute.value());
        match attribute.namespace() {
            None => {
                if !has(tag, name) {
                    out.push(format!("SVG 1.1 has no {name}"));
                }
            }
            Some(XLINK) if name == "href" => {
                match value.strip_prefix('#') {
                    Some(target) if !ids.contains_key(target) => out.push(format!("nothing is called {target:?}")),
                    Some(_) => {}
                    None if tag == "image" && value.starts_with("data:image/") => {}
                    None => out.push(format!("points outside of the file: {value:.40}")),
                }
            }
            Some(XML) if name == "space" => {}
            other => out.push(format!("{name} is in {other:?}")),
        }
        if ["rgba(", "rgb(", "hsl", "var(", "NaN", "inf"].iter().any(|bad| value.contains(bad)) && attribute.namespace().is_none() && name != "id" && name != "font-family" {
            out.push(format!("{name} is {value:.60}"));
        }
        if PAINTS.contains(&name) {
            let hex = value.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
            if !hex && value != "none" && targets(value).next().is_none() {
                out.push(format!("{name} is {value:?}"));
            }
        }
        if NUMBERS.contains(&name) && !value.ends_with('%') {
            let numbers = value.split([' ', ',']).filter(|v| !v.is_empty());
            if value.is_empty() || numbers.map(|v| v.trim_end_matches("px")).any(|v| !v.parse::<f64>().is_ok_and(f64::is_finite) || v == "-0") {
                out.push(format!("{name} is no number: {value:?}"));
            }
        }
        if name == "style" {
            for declaration in value.split(';') {
                let property = declaration.split(':').next().unwrap_or_default();
                if !["mix-blend-mode", "isolation", "font-feature-settings"].contains(&property) {
                    out.push(format!("style has {declaration:?}"));
                }
            }
        }
        if attribute.namespace().is_none() && name != "id" && name != "font-family" {
            for target in targets(value) {
                let wanted: &[&str] = match name {
                    "clip-path" => &["clipPath"],
                    "mask" => &["mask"],
                    "filter" => &["filter"],
                    _ => &["linearGradient", "radialGradient"],
                };
                match ids.get(target) {
                    None => out.push(format!("{name} points at {target:?}, which isn't there")),
                    Some(found) if !wanted.contains(&found.tag_name().name()) => out.push(format!("{name} points at a {}", found.tag_name().name())),
                    Some(_) => {}
                }
            }
        }
    }
    out
}

pub fn check(svg: &str) {
    let faults = faults(svg);
    assert!(faults.is_empty(), "{faults:#?}\n{svg:.4000}");
}

mod tests {
    use super::*;
    use crate::render::{document, export, images, node, options};
    use sheet_model::Document as Design;
    use sheet_render::vector::{SvgOptions, svg_with};
    use std::sync::Arc;

    const HOSTILE: &[&str] = &[
        "Card", "Card", "Card", "two words", "tab\there", "line\nbreak", "\"quoted\"", "it's", "<b>&amp;</b>", "a & b", "]]>", "<!--", "--> x",
        "1st", "9", "-dash", ".dot", "", " ", "\u{0}nul", "vertical\u{b}tab", "form\u{c}feed", "bell\u{7}", "escape\u{1b}[0m", "\u{fffe}", "\u{ffff}",
        "名前", "Größe", "😀", "e\u{301}", "\u{301}first", "a:b", "clip1", "__sh_1", "__sh_clip1", "__sh_gradient1", "__sh_s1_a", "__sh_", "url(#x)",
        "a#b", "a/b", "x_2", "x", "x", "\u{202e}rtl", "\u{feff}bom", "\u{a0}", "~", "%20", "svg", "xml", "xmlns", "NaN", "rgba(0,0,0,.5)",
    ];

    /// Pages Rust can't write as HTML: the names and texts go straight into the document.
    fn renamed(html: &str, names: impl Fn(usize) -> String) -> Arc<Design> {
        let mut doc = (*document(html)).clone();
        // In the order of the page: an import gives out ids at random, and would order them anew each time.
        let index = doc.index();
        let ids: Vec<String> = doc.roots.iter().flat_map(|root| std::iter::once(root.clone()).chain(doc.descendants(&index, root))).collect();
        for (i, id) in ids.iter().enumerate() {
            match doc.nodes.get_mut(id) {
                Some(sheet_model::Node::Element(e)) => {
                    e.attributes.insert(sheet_model::NAME_ATTRIBUTE.into(), names(i));
                    if e.attributes.contains_key("id") {
                        e.attributes.insert("id".into(), names(i + 1));
                    }
                }
                Some(sheet_model::Node::Text(text)) => text.text = format!("{}.{}", names(i), names(i + 2)),
                _ => {}
            }
        }
        Arc::new(doc)
    }

    fn everything(count: usize) -> String {
        (0..count).map(|i| format!("<div style='position:absolute;left:{}px;top:{}px;width:40px;height:20px;border-radius:4px;overflow:hidden;\
            background:linear-gradient(red,blue);box-shadow:0 1px 2px #0008;mask-image:linear-gradient(#000,transparent);clip-path:circle(18px)'>\
            <p style='margin:0;font-family:\"A &amp; B\",serif'>some <b>text</b></p>\
            <svg viewBox='0 0 9 9' width='9' height='9'><defs><linearGradient id='g'><stop offset='0' stop-color='red'/></linearGradient></defs><rect width='9' height='9' fill='url(#g)'/></svg>\
            </div>", i % 10 * 50, i / 10 * 30)).collect()
    }

    #[test]
    fn hostile_names_and_texts_stay_strict() {
        let doc = renamed(&everything(HOSTILE.len()), |i| HOSTILE[i % HOSTILE.len()].to_owned());
        for outline_text in [false, true] {
            let out = svg_with(doc.clone(), &options(None), &SvgOptions { outline_text, ..SvgOptions::default() }).expect("export");
            check(&out.svg);
            for own in [r#" id="Card""#, r#" id="two_words""#, r#" id="_1st""#, r#" id="___sh_clip1""#, " id=\"名前\""] {
                assert_eq!(out.svg.matches(own).count(), 1, "{own}");
            }
        }
    }

    #[test]
    fn random_names_and_texts_stay_strict() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        const MARKS: &[char] = &['<', '>', '&', '"', '\'', '#', ')', '(', ';', ':', '=', '/', ' ', '\t', '\n', '\r', '\0', '\u{1}', '\u{b}', '\u{1f}', '\u{7f}', '\u{85}', '\u{fffe}', '_', '-', '.', '0', 'a', '😀', 'é'];
        for _ in 0..24 {
            let names: Vec<String> = (0..97).map(|_| (0..next() % 7).map(|_| {
                let pick = next();
                if pick % 5 == 0 { char::from_u32((pick >> 8) as u32 % 0x11_0000).unwrap_or('_') } else { MARKS[(pick >> 8) as usize % MARKS.len()] }
            }).collect()).collect();
            let doc = renamed(&everything(12), |i| names[i % names.len()].clone());
            let out = svg_with(doc, &options(None), &SvgOptions::default()).expect("export");
            check(&out.svg);
        }
    }

    #[test]
    fn ids_of_inline_svgs_never_meet_those_of_layers_or_definitions() {
        let icon = |id: &str, color: &str| format!("<svg viewBox='0 0 20 20' width='20' height='20'>\
            <defs><linearGradient id='{id}'><stop offset='0' stop-color='{color}'/></linearGradient><path id='p' d='M0 0h9v9z'/></defs>\
            <rect width='20' height='20' fill='url(#{id})'/><use href='#p'/></svg>");
        let html = format!("<div data-t='root' style='width:200px;height:60px;border-radius:9px;overflow:hidden'>{}{}{}{}</div>",
            icon("clip1", "#ff0000"), icon("clip1", "#00ff00"), icon("__sh_clip1", "#0000ff"), icon("__sh_1", "#ff00ff"));
        let doc = document(&html);
        let out = export(&doc, &[&node(&doc, "root")], false);
        check(&out.svg);
        let parsed = Document::parse(&out.svg).expect("XML");
        let of: BTreeMap<&str, &str> = parsed.descendants().filter(|n| n.has_tag_name("linearGradient"))
            .filter_map(|n| Some((n.attribute("id")?, n.first_element_child()?.attribute("stop-color")?))).collect();
        let used: Vec<&str> = parsed.descendants().filter(|n| n.has_tag_name("rect")).filter_map(|n| n.attribute("fill")).flat_map(targets).map(|id| of[id]).collect();
        assert_eq!(used, ["#ff0000", "#00ff00", "#0000ff", "#ff00ff"], "each rectangle keeps its own gradient");
        assert_eq!(parsed.descendants().filter(|n| n.has_tag_name("use")).filter_map(|n| n.attribute((XLINK, "href"))).collect::<HashSet<_>>().len(), 4);
    }

    #[test]
    fn a_name_is_on_the_file_and_nowhere_else() {
        let doc = renamed("<div style='width:20px;height:20px;background:red'></div>", |_| "Layer".into());
        let out = svg_with(doc, &options(None), &SvgOptions::default()).expect("export");
        let parsed = Document::parse(&out.svg).expect("XML");
        let titles: Vec<_> = parsed.descendants().filter(|n| n.has_tag_name("title")).map(|n| (n.parent() == Some(parsed.root_element()), n.text())).collect();
        assert_eq!(titles, [(true, Some("Parity"))]);
        assert!(out.svg.contains(r#"id="Layer""#), "{}", out.svg);
        let nameless = Design::empty("x", "  ", 0.0);
        let nameless = nameless.apply(&sheet_model::Transaction::new("x", nameless.import_html("<p>hi</p>", sheet_model::html::Target::Append { parent: None }).expect("markup").operations)).expect("insert").document;
        let out = svg_with(Arc::new(nameless), &sheet_render::CaptureOptions { images: images(), ..options(None) }, &SvgOptions::default()).expect("export");
        assert!(!out.svg.contains("<title"), "{}", out.svg);
    }

    /// SVG 1.1 has no groups in a clip path, and letters as outlines are one.
    #[test]
    fn text_that_cuts_stays_one_shape() {
        let word = |id: &str| format!("<text id='{id}' x='9' y='40'>Word</text>");
        for (inside, kept) in [
            (format!("<clipPath id='c'>{}</clipPath>", word("t")), 1),
            (format!("<clipPath id='c'><rect width='9' height='9'/><text x='9' y='40'>One <tspan>word</tspan></text></clipPath>{}", word("t")), 1),
            // What a clip path uses has to be a shape in its own place too.
            (format!("<defs>{}</defs><clipPath id='c'><use href='#t'/></clipPath>", word("t")), 1),
            (format!("{}<clipPath id='c'><rect width='90' height='90'/></clipPath><use href='#t'/>", word("t")), 0),
        ] {
            let doc = document(&format!("<svg viewBox='0 0 200 100' width='200' height='100' font-family='Inter'>{inside}<rect width='200' height='100' fill='#1450c8' clip-path='url(#c)'/></svg>"));
            let out = svg_with(doc, &options(None), &SvgOptions { outline_text: true, ..SvgOptions::default() }).expect("export");
            check(&out.svg);
            assert_eq!(out.svg.matches("<text").count(), kept, "{inside}: {}", out.svg);
            assert!(out.notes.len() == kept && out.notes.iter().all(|note| note.contains("kept as text")), "{inside}: {:?}", out.notes);
        }
    }

    /// The checker itself: each of these has one thing wrong.
    #[test]
    fn the_checker_finds_what_is_wrong() {
        let file = |inside: &str| format!(r#"<svg xmlns="{SVG}" xmlns:xlink="{XLINK}" version="1.1" width="9" height="9" viewBox="0 0 9 9">{inside}</svg>"#);
        assert_eq!(faults(&file(r##"<defs><clipPath id="__sh_a"><rect width="1" height="1"/></clipPath></defs><g clip-path="url(#__sh_a)"/>"##)), [""; 0]);
        assert_eq!(faults(&file(r##"<text id="a"/><clipPath><path d=""/><text/><use xlink:href="#a"/></clipPath>"##)), [""; 0]);
        for bad in [
            r#"<g id="a"/><g id="a"/>"#, r#"<g id="a" id="b"/>"#, r#"<g id="1a"/>"#, r#"<g id="a b"/>"#, r#"<g id=""/>"#, "<g>", "<g/></g>", "a & b", "\u{b}",
            r##"<g clip-path="url(#gone)"/>"##, r##"<use xlink:href="#gone"/>"##, r##"<g id="a"/><use href="#a"/>"##, r#"<pattern/>"#, r#"<marker/>"#,
            r#"<filter><feDropShadow/></filter>"#, r#"<rect fill="rgba(0,0,0,.5)"/>"#, r#"<rect fill="red"/>"#, r#"<rect x="NaN"/>"#, r#"<rect x="-0"/>"#, r#"<rect width=""/>"#,
            r#"<g><title>tip</title></g>"#, r#"<g id="__sh_a"/>"#, r#"<defs><filter id="__sh_a" x="0" y="0" width="1" height="1"/></defs>"#,
            r#"<defs><mask id="__sh_a"/></defs>"#, r##"<defs><mask id="__sh_a" maskUnits="userSpaceOnUse"/></defs><g clip-path="url(#__sh_a)"/>"##,
            r#"<image xlink:href="https://example.com/a.png"/>"#, r#"<g style="fill:red"/>"#, r#"<path marker-end="none"/>"#, r#"<g onclick="x"/>"#, r#"<script/>"#,
            r#"<path vector-effect="non-scaling-stroke"/>"#, r#"<rect paint-order="stroke"/>"#, r#"<mask mask-type="alpha"/>"#, r#"<g transform-origin="0 0"/>"#,
            r#"<clipPath><g><rect width="1" height="1"/></g></clipPath>"#, r#"<clipPath><image xlink:href="data:image/png;base64,"/></clipPath>"#,
            r##"<g id="a"/><clipPath><use xlink:href="#a"/></clipPath>"##, r##"<rect id="a"/><use id="b" xlink:href="#a"/><clipPath><use xlink:href="#b"/></clipPath>"##,
            r#"<radialGradient fr="1"/>"#, r#"<rect pathLength="1"/>"#, r#"<symbol width="1"/>"#, r#"<svg transform="scale(2)"/>"#, r#"<g viewbox="0 0 1 1"/>"#, r#"<g p-id="1"/>"#,
        ] {
            assert!(!faults(&file(bad)).is_empty(), "{bad}");
        }
        assert!(!faults(&file("").replace("1.1", "2")).is_empty());
        assert!(!faults(&file("").replace("0 0 9 9", "0 0 9 8")).is_empty());
    }
}
