use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use rune::text::fonts::blob::FontBlob;
use rune::text::fonts::collection::{FaceInfo, FontCollection};
use rune::text::fonts::locale::FontStyle;

#[derive(Clone, Default)]
pub struct Family {
    pub name: String,
    pub bundled: bool,
    pub weights: Vec<u16>,
    pub styles: Vec<&'static str>,
    pub axes: BTreeMap<String, [f32; 2]>,
}

impl Family {
    fn add(&mut self, font: &FaceInfo) {
        let style = match font.style() {
            FontStyle::Normal => "normal",
            FontStyle::Italic => "italic",
            _ => "oblique",
        };
        if !self.styles.contains(&style) { self.styles.push(style); }
        let weight = font.weight().value().round() as u16;
        if !self.weights.contains(&weight) {
            self.weights.push(weight);
            self.weights.sort_unstable();
        }
        for axis in font.axes() {
            let tag = String::from_utf8_lossy(&axis.tag).into_owned();
            self.axes.insert(tag, [axis.min, axis.max]);
        }
    }

    pub fn has_weight(&self, weight: u16) -> bool {
        self.weights.contains(&weight) || self.axes.get("wght").is_some_and(|[min, max]| (*min..=*max).contains(&f32::from(weight)))
    }

    pub fn weight_label(&self) -> String {
        if let Some([min, max]) = self.axes.get("wght") {
            return format!("{min}–{max}");
        }
        self.weights.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")
    }
}

/// The browser editor lists the same families without holding their files.
#[cfg(target_arch = "wasm32")]
pub fn bundled() -> &'static [Family] {
    static FAMILIES: OnceLock<Vec<Family>> = OnceLock::new();
    FAMILIES.get_or_init(|| super::names::families())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn bundled() -> &'static [Family] {
    static FAMILIES: OnceLock<Vec<Family>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let mut collection = FontCollection::new();
        let mut families = BTreeMap::new();
        for &data in super::FACES {
            for (id, fonts) in collection.register_fonts(FontBlob::from_static(data), None) {
                let Some(name) = collection.family_name(id) else { continue };
                if name.as_ref() == super::CANVAS_INTER { continue; }
                let entry = families.entry(name.to_string()).or_insert_with(|| Family {
                    name: name.to_string(), bundled: true, ..Family::default()
                });
                for font in fonts.iter() { entry.add(font); }
            }
        }
        families.into_values().collect()
    })
}

pub fn family_info(name: &str) -> Option<Family> {
    if let Some(family) = bundled().iter().find(|f| f.name.eq_ignore_ascii_case(name)) {
        return Some(family.clone());
    }
    if name.eq_ignore_ascii_case(super::CANVAS_INTER) { return None; }
    thread_local! {
        static SYSTEM: std::cell::RefCell<HashMap<String, Option<Family>>> = Default::default();
    }
    let key = name.to_ascii_lowercase();
    SYSTEM.with_borrow_mut(|cache| {
        if let Some(found) = cache.get(&key) {
            return found.clone();
        }
        let mut collection = FontCollection::new();
        for path in rune::text::fonts::system_fonts::installed_family_files(name) {
            if let Ok(bytes) = std::fs::read(&path) {
                collection.register_fonts(FontBlob::from_vec(bytes), None);
            }
        }
        let result = collection.family_id(name).and_then(|id| collection.family(id)).map(|family| {
            let mut info = Family { name: family.name().to_owned(), ..Family::default() };
            for font in family.fonts() { info.add(font); }
            info
        });
        if cache.len() >= 128 { cache.clear(); }
        cache.insert(key, result.clone());
        result
    })
}
