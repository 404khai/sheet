use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use rune::text::parley::fontique::{Blob, Collection, CollectionOptions, FontInfo, FontStyle};

#[derive(Clone, Default)]
pub struct Family {
    pub name: String,
    pub bundled: bool,
    pub weights: Vec<u16>,
    pub styles: Vec<&'static str>,
    pub axes: BTreeMap<String, [f32; 2]>,
}

impl Family {
    fn add(&mut self, font: &FontInfo) {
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
            let tag = String::from_utf8_lossy(&axis.tag.to_be_bytes()).into_owned();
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

pub fn bundled() -> &'static [Family] {
    static FAMILIES: OnceLock<Vec<Family>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        let mut families = BTreeMap::new();
        for &data in super::FACES {
            for (id, fonts) in collection.register_fonts(Blob::new(Arc::new(data)), None) {
                let Some(name) = collection.family_name(id) else { continue };
                if name == super::CANVAS_INTER { continue; }
                let entry = families.entry(name.to_owned()).or_insert_with(|| Family {
                    name: name.to_owned(), bundled: true, ..Family::default()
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
        static SYSTEM: std::cell::RefCell<Collection> = std::cell::RefCell::new(Collection::new(CollectionOptions::default()));
    }
    SYSTEM.with_borrow_mut(|fonts| {
        let family = fonts.family_by_name(name)?;
        let mut result = Family { name: family.name().to_owned(), ..Family::default() };
        for font in family.fonts() { result.add(font); }
        Some(result)
    })
}
