//! The bundled fonts (Allo Variable, Archivo, DM Sans, Fira Code, Geist, Geist Mono, IBM Plex
//! Sans and Mono, Inter, JetBrains Mono, Lora, Manrope, Outfit, Paper Mono, Playfair Display,
//! Roboto Mono, Space Grotesk, Space Mono, Spline Sans Mono), so designs that name them draw in
//! them here, in the editor and in captures alike. Plex, Lora, Playfair Display and Space Mono
//! use the full upstream TTF files. Other families may have only Latin coverage.

use std::collections::HashMap;
use std::sync::Once;
use rune::text::fonts::blob::FontBlob;
use rune::text::fonts::collection::FontCollection;
use rune::text::fonts::locale::FontStyle;

mod catalog;
#[cfg(any(target_arch = "wasm32", test))]
mod names;
pub use catalog::{Family, bundled, family_info};

pub const CANVAS_INTER: &str = "Sheet Canvas Sans";

/// The faces compiled into the app, which a browser page fetches one by one instead.
#[cfg(not(target_arch = "wasm32"))]
mod embedded;
#[cfg(not(target_arch = "wasm32"))]
pub use embedded::{WEB_FACES, WEB_FONT_LICENSE, WebFace, file};
#[cfg(test)]
pub(crate) use embedded::INTER;
#[cfg(not(target_arch = "wasm32"))]
use embedded::FACES;
#[cfg(target_arch = "wasm32")]
#[path = "fonts/embedded_web.rs"]
mod embedded;
#[cfg(target_arch = "wasm32")]
pub use embedded::{WEB_FACES, WEB_FONT_LICENSE, WebFace};

/// A bundled face as the browser viewer fetches it: the family name inside the file,
/// and the file's name.
pub struct FaceFile {
    pub family: &'static str,
    pub file: &'static str,
}

/// Every bundled face, in the order they are embedded.
pub static FACE_FILES: &[FaceFile] = &[
    FaceFile { family: "Allo Variable", file: "allo-variable.ttf" },
    FaceFile { family: "Archivo SemiBold", file: "archivo-latin.ttf" },
    FaceFile { family: "DM Sans 9pt", file: "dm-sans-latin.ttf" },
    FaceFile { family: "Fira Code Light", file: "fira-code-latin.ttf" },
    FaceFile { family: "Geist Mono", file: "geist-mono-latin.ttf" },
    FaceFile { family: "Geist", file: "geist-latin.ttf" },
    FaceFile { family: "IBM Plex Mono", file: "ibm-plex-mono-latin.ttf" },
    FaceFile { family: "IBM Plex Mono", file: "IBMPlexMono-Regular.ttf" },
    FaceFile { family: "IBM Plex Mono", file: "IBMPlexMono-Medium.ttf" },
    FaceFile { family: "IBM Plex Sans", file: "ibm-plex-sans-latin.ttf" },
    FaceFile { family: "Inter", file: "inter-latin.ttf" },
    FaceFile { family: "Sheet Canvas Sans", file: "sheet-canvas-sans.ttf" },
    FaceFile { family: "JetBrains Mono", file: "jetbrains-mono-latin.ttf" },
    FaceFile { family: "Lora", file: "lora-latin.ttf" },
    FaceFile { family: "Manrope ExtraLight", file: "manrope-latin.ttf" },
    FaceFile { family: "Outfit Thin", file: "outfit-latin.ttf" },
    FaceFile { family: "Paper Mono", file: "paper-mono.ttf" },
    FaceFile { family: "Playfair Display", file: "playfair-display-latin.ttf" },
    FaceFile { family: "Roboto Mono", file: "roboto-mono-latin.ttf" },
    FaceFile { family: "Space Grotesk Light", file: "space-grotesk-latin.ttf" },
    FaceFile { family: "Space Mono", file: "space-mono-latin.ttf" },
    FaceFile { family: "Space Mono", file: "SpaceMono-Regular.ttf" },
    FaceFile { family: "Spline Sans Mono", file: "spline-sans-mono-latin.ttf" },
];

/// Registers every bundled face with Rune's text system, once per process. The faces are read
/// in place from the binary (no heap copy), so a family no design names is never paged in.
pub fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        #[cfg(not(target_arch = "wasm32"))]
        for face in FACES {
            rune::text::add_static_font(face);
        }
    });
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedFont {
    pub family: String,
    pub weight: f32,
    pub substituted: bool,
}

#[derive(Clone)]
struct Face {
    family: String,
    weight: f32,
    range: Option<(f32, f32)>,
    italic: bool,
}

fn metadata(data: &FontBlob, index: u32) -> Option<Face> {
    thread_local! {
        static FACES: std::cell::RefCell<HashMap<(u64, u32), Face>> = Default::default();
    }
    FACES.with_borrow_mut(|cache| {
        let key = (data.id(), index);
        if let Some(face) = cache.get(&key) { return Some(face.clone()); }
        let mut collection = FontCollection::new();
        for (family, fonts) in collection.register_fonts(data.clone(), None) {
            let Some(font) = fonts.iter().find(|f| f.index() == index) else { continue };
            let name = collection.family_name(family)?;
            let face = Face {
                family: if name.as_ref() == CANVAS_INTER { "Inter" } else { name.as_ref() }.to_owned(),
                weight: font.weight().value(),
                range: font.axes().iter().find(|a| a.tag == *b"wght").map(|a| (a.min, a.max)),
                italic: font.style() != FontStyle::Normal,
            };
            if cache.len() >= 128 { cache.clear(); }
            cache.insert(key, face.clone());
            return Some(face);
        }
        None
    })
}

pub fn for_element(doc: &sheet_model::Document, id: &str, inspection: &sheet_css::cascade::Inspection) -> Vec<ResolvedFont> {
    if doc.hidden_by(id).is_some() { return Vec::new(); }
    let Some(family) = inspection.effective.get("font-family") else { return Vec::new() };
    let weight = inspection.effective.get("font-weight").and_then(|v| v.parse().ok()).unwrap_or(400.);
    let size = inspection.effective.get("font-size").and_then(|v| v.strip_suffix("px")?.parse().ok()).unwrap_or(16.);
    let italic = inspection.effective.get("font-style").is_some_and(|v| v == "italic");
    let index = doc.index();
    let texts = index.children(id).iter().filter_map(|child| match doc.nodes.get(child) {
        Some(sheet_model::Node::Text(t)) if !doc.layer_state(child).hidden => Some(t.text.as_str()),
        _ => None,
    });
    resolve(texts, family, weight, size, italic)
}

pub fn for_text(text: &str, style: &sheet_css::ComputedStyle) -> Vec<ResolvedFont> {
    resolve([text], &style.font_family, style.font_weight, style.font_size, style.italic)
}

/// The font file `text` is drawn with, and the family it names itself.
pub(crate) fn face(text: &str, s: &sheet_css::ComputedStyle) -> Option<(String, Vec<u8>)> {
    let mut style = rune::TextStyle::new(s.font_size, s.font_weight).family(crate::text_host::family(&s.font_family));
    if s.italic { style = style.italic(); }
    crate::text_host::with_system(|system| {
        let layout = system.layout_rich(if text.trim().is_empty() { "x" } else { text }, &[], style, 1.0, None);
        let font = layout.lines().next()?.runs().next()?.font().clone();
        let mut collection = FontCollection::new();
        let (family, _) = collection.register_fonts(font.blob.clone(), None).into_iter().next()?;
        Some((collection.family_name(family)?.to_string(), font.blob.as_ref().to_vec()))
    })
}

/// The fonts an SVG file's text may be drawn with. The first also stands in for the families
/// Sheet doesn't have.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn for_svg(svg: &str) -> Vec<Vec<u8>> {
    const MOST: usize = 32;
    const MOST_BYTES: usize = 48 << 20;
    if !svg.contains("<text") {
        return Vec::new();
    }
    let svg = svg.replace("&quot;", "'");
    // Every value `name` has, as an attribute or in a style.
    let values = |name: &str| -> Vec<String> {
        svg.match_indices(name).filter_map(|(at, _)| {
            let value = svg[at + name.len()..].trim_start().strip_prefix(['=', ':'])?.trim_start();
            let value = value.strip_prefix(['"', '\'']).unwrap_or(value).trim_start_matches(['"', '\'']);
            Some(value.split(['"', '\'', ';', ',', '}', '<', '>', '!']).next()?.trim().to_owned())
        }).collect()
    };
    let mut families = vec!["sans-serif".to_owned()];
    families.extend(values("font-family"));
    let mut weights = vec![400.0];
    weights.extend(values("font-weight").iter().filter_map(|v| if v == "bold" { Some(700.0) } else { v.parse::<f32>().ok() }));
    let mut words = String::new();
    for part in svg.split('<').filter_map(|part| part.split_once('>')) {
        words.push_str(part.1);
    }
    let scripts: String = words.chars().filter(|c| c.is_alphabetic() && !c.is_ascii()).collect();
    // Each family, weight and slant once, however many elements ask for it.
    let mut seen = std::collections::HashSet::new();
    families.retain(|family| seen.insert(family.clone()));
    weights.sort_by(f32::total_cmp);
    weights.dedup();
    families.truncate(MOST);
    weights.truncate(9);
    let italics = if svg.contains("italic") || svg.contains("oblique") { &[false, true][..] } else { &[false] };
    let mut fonts: Vec<Vec<u8>> = Vec::new();
    let mut bytes = 0;
    for family in &families {
        for &font_weight in &weights {
            for &italic in italics {
                let style = sheet_css::ComputedStyle { font_family: family.as_str().into(), font_weight, italic, ..sheet_css::ComputedStyle::root() };
                for text in ["x", &scripts] {
                    let Some((_, font)) = face(text, &style) else { continue };
                    if fonts.len() < MOST && bytes + font.len() <= MOST_BYTES && !fonts.contains(&font) {
                        bytes += font.len();
                        fonts.push(font);
                    }
                }
            }
        }
    }
    fonts
}

pub fn sample(family: &str, weight: u16, italic: bool, text: &str) -> Vec<ResolvedFont> {
    register();
    resolve([text], family, weight.into(), 16., italic)
}

/// The width of `text` on one line in the font Sheet draws it with.
pub fn line_width(text: &str, family: &str, weight: f32, size: f32, italic: bool, letter_spacing: f32) -> f32 {
    let mut style = rune::TextStyle::new(size, weight).family(crate::text_host::family(family)).tracking(letter_spacing);
    if italic { style = style.italic(); }
    crate::text_host::with_system(|system| system.layout_rich(text, &[], style, 1.0, None).full_width())
}

/// Where the letters of a one-line `text` stand, from the top of a line `height` tall.
pub fn baseline(text: &str, family: &str, weight: f32, size: f32, height: f32) -> Option<f32> {
    let style = rune::TextStyle::new(size, weight).family(crate::text_host::family(family)).lh(height);
    crate::text_host::with_system(|system| system.layout_rich(text, &[], style, 1.0, None).lines().next().map(|line| line.baseline()))
}

/// The first family in a CSS list Sheet can draw. Sites rename the fonts they serve
/// (`Inter Variable`, `__Inter_d65c78`, `plexMono`), so a bundled face is also found by those names.
pub fn available(list: &str) -> Option<String> {
    let plain = |name: &str| -> String { name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_lowercase() };
    for part in sheet_css::tokens::split_top(list, ',') {
        let name = part.trim().trim_matches(['"', '\'']).trim();
        if name.is_empty() { continue; }
        if crate::text_host::system_family(name).is_some() { return Some(name.to_owned()); }
        let hashed = name.strip_prefix("__").and_then(|n| n.rsplit_once('_')).map_or(name, |(n, _)| n);
        let plain_name = plain(hashed);
        let short = ["variable", "vf", "var"].iter().find_map(|end| plain_name.strip_suffix(end)).unwrap_or(&plain_name);
        let same = |family: &str| {
            let known = plain(family);
            let known = known.strip_suffix("variable").unwrap_or(&known);
            known == short || known.strip_prefix("ibm") == Some(short) || short.strip_suffix("sans") == Some(known)
        };
        if let Some(family) = bundled().iter().find(|family| same(&family.name)) { return Some(family.name.clone()); }
        if resolve(["a"], name, 400., 16., false).iter().any(|font| font.family.eq_ignore_ascii_case(name)) {
            return Some(name.to_owned());
        }
    }
    None
}

fn resolve<'a>(texts: impl IntoIterator<Item = &'a str>, family: &str, weight: f32, size: f32, italic: bool) -> Vec<ResolvedFont> {
    let requested = sheet_css::tokens::split_top(family, ',').into_iter().next().unwrap_or("").trim().trim_matches(['"', '\'']);
    let mut style = rune::TextStyle::new(size, weight).family(crate::text_host::family(family));
    if italic { style = style.italic(); }
    let mut choices = Vec::new();
    for text in texts {
        if text.trim().is_empty() { continue; }
        crate::text_host::with_system(|system| {
            let layout = system.layout_rich(text, &[], style, 1.0, None);
            for line in layout.lines() {
                for run in line.runs() {
                    let font = run.font();
                    let Some(face) = metadata(&font.blob, font.index) else { continue };
                    let actual = match face.range {
                        Some((min, max)) => run.synthesis().variation_settings().iter()
                            .find(|(tag, _)| *tag == *b"wght").map_or(face.weight, |(_, v)| v.clamp(min, max)),
                        None => face.weight,
                    };
                    let changed_family = crate::text_host::system_family(requested).is_none()
                        && !face.family.eq_ignore_ascii_case(requested);
                    let font = ResolvedFont {
                        family: face.family, weight: actual,
                        substituted: changed_family || (weight - actual).abs() > 0.01 || italic != face.italic,
                    };
                    if !choices.contains(&font) { choices.push(font); }
                }
            }
        });
    }
    choices
}
