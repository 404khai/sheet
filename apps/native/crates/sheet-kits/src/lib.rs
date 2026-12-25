//! UI kits: component libraries published as shadcn registries, ready to place on a canvas.
//!
//! A kit's React source runs once, in a separate process with no files or network, and what it
//! draws is kept as plain layers and CSS. Placing a component plans ordinary operations: its
//! linked components, its variables, its layers. No kit code reaches a design.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use sheet_model::PropValue;

#[cfg(not(target_arch = "wasm32"))]
pub mod engine;
#[cfg(not(target_arch = "wasm32"))]
pub mod registry;
mod plan;
#[cfg(not(target_arch = "wasm32"))]
pub mod store;
#[cfg(not(target_arch = "wasm32"))]
mod web;

pub use plan::{Place, Planned, plan, stage};

/// The kit every library starts with.
pub const DEFAULT: &str = "shadcn";
/// How much of adding a kit is downloading it.
pub const FETCH: f32 = 0.8;
/// Which kit reader drew a kit. Raise it when saved kits should be drawn again.
pub const DRAWING: u32 = 1;

/// A kit somebody added to a library, and when it was saved in milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub id: String,
    pub at: u64,
}

/// A kit in shadcn's public directory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub name: String,
    #[serde(default)]
    pub homepage: String,
    pub url: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub ranking: Option<Ranking>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ranking {
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub item_count: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kit {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub description: String,
    /// Where it was read from, to read it again.
    #[serde(default)]
    pub url: String,
    /// The [`DRAWING`] it was drawn with.
    #[serde(default)]
    pub drawing: u32,
    #[serde(default)]
    pub tokens: BTreeMap<String, Token>,
    #[serde(default)]
    pub items: Vec<Item>,
    /// Linked components by `kit/Symbol`; a kit built on shadcn keeps the shadcn ones it uses.
    #[serde(default)]
    pub atoms: BTreeMap<String, Atom>,
    /// Components that could not be drawn, with the reason.
    #[serde(default)]
    pub skipped: Vec<Skipped>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Token {
    pub light: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub group: String,
    /// The names its source exports, for JSX.
    #[serde(default)]
    pub exports: Vec<String>,
    /// Its own linked component, as a key of [`Kit::atoms`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atom: Option<String>,
    #[serde(default)]
    pub examples: Vec<Example>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Example {
    pub name: String,
    pub nodes: Vec<Layer>,
}

/// A component with variants, stored as the static TSX and CSS `import_component` reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Atom {
    pub kit: String,
    pub symbol: String,
    pub item: String,
    #[serde(default)]
    pub slot: bool,
    /// Fills the width of its parent.
    #[serde(default)]
    pub fluid: bool,
    #[serde(default)]
    pub props: Vec<Prop>,
    pub code: String,
    pub css: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prop {
    pub name: String,
    /// Empty for free text, such as a placeholder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<PropValue>,
    pub default: PropValue,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Layer {
    Text { text: String },
    El {
        tag: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        svg: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attrs: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        styles: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        states: Vec<State>,
        /// Classes an ancestor's state is read through (`group/card`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keep: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        children: Vec<Layer>,
    },
    /// An instance of a linked component.
    Use {
        symbol: String,
        #[serde(default)]
        item: String,
        /// Of this kit, rather than of the shadcn it builds on.
        #[serde(default)]
        own: bool,
        /// What it opens, and its state, for Play.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attrs: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        props: BTreeMap<String, PropValue>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        styles: BTreeMap<String, String>,
        /// What fills its slot; `None` keeps the component's default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        children: Option<Vec<Layer>>,
    },
}

/// Declarations for a state or theme; `&` in the selector is the layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub selector: String,
    pub decls: BTreeMap<String, String>,
}

impl Kit {
    /// A kit as a library packed it.
    pub fn unpack(bytes: &[u8]) -> Option<Kit> {
        unpack(bytes)
    }

    pub fn item(&self, name: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.name == name)
    }

    pub fn atom_of(&self, item: &Item) -> Option<&Atom> {
        self.atoms.get(item.atom.as_ref()?)
    }

    pub(crate) fn atom_key(&self, symbol: &str, own: bool) -> String {
        format!("{}/{symbol}", if own { &self.id } else { DEFAULT })
    }

    /// The groups its components fall in, in the order the panel lists them.
    pub fn groups(&self) -> Vec<&str> {
        const ORDER: [&str; 8] = ["Actions", "Forms", "Navigation", "Overlays", "Feedback", "Data", "Layout", "More"];
        ORDER.into_iter().filter(|g| self.items.iter().any(|i| i.group == *g)).collect()
    }

    /// What placing `item` puts on the canvas when nobody picked an example: its linked
    /// component as the examples fill it, or alone when all it holds is text, else the first
    /// example.
    pub fn standard(&self, item: &Item) -> Vec<Layer> {
        let first = || item.examples.first().map(|e| e.nodes.clone());
        let Some(atom) = self.atom_of(item) else { return first().unwrap_or_default() };
        let own = atom.kit == self.id;
        fn rich(children: &[Layer]) -> bool {
            children.iter().any(|c| !matches!(c, Layer::Text { .. }))
        }
        let mut filled = None;
        let mut used = None;
        for example in &item.examples {
            plan::walk(&example.nodes, &mut |layer| if let Layer::Use { symbol, own: theirs, children, .. } = layer
                && *symbol == atom.symbol && *theirs == own
            {
                if used.is_none() { used = Some(layer.clone()) }
                if filled.is_none() && children.as_deref().is_some_and(rich) { filled = Some(layer.clone()) }
            });
        }
        fn alone(mut layer: Layer) -> Layer {
            if let Layer::Use { attrs, styles, .. } = &mut layer {
                // What it opened in the example is not coming along.
                attrs.clear();
                styles.retain(|k, v| !k.starts_with("margin") && !(k == "width" && v.ends_with('%')));
            }
            layer
        }
        // Words alone say what a button or badge is, so those start from their own default.
        let worded = item.examples.iter().any(|e| {
            let mut found = false;
            plan::walk(&e.nodes, &mut |layer| if let Layer::Use { symbol, children: Some(children), .. } = layer {
                found |= *symbol == atom.symbol && !children.is_empty() && !rich(children);
            });
            found
        });
        match filled {
            Some(layer) if !worded => vec![alone(layer)],
            _ if worded || atom.props.iter().any(|p| p.name != "orientation") => vec![self.instance(atom, BTreeMap::new())],
            _ if used.is_some() && !atom.slot => used.into_iter().map(alone).collect(),
            _ => first().unwrap_or_else(|| vec![self.instance(atom, BTreeMap::new())]),
        }
    }

    /// The component with one option picked, filled the way the kit's examples fill it.
    pub fn variant(&self, item: &Item, prop: &str, value: &PropValue) -> Vec<Layer> {
        let Some(atom) = self.atom_of(item) else { return Vec::new() };
        // Icon sizes hold an icon, which only an example has.
        let icon = matches!(value, PropValue::Text(v) if v.starts_with("icon"));
        if icon {
            let mut found = None;
            for example in &item.examples {
                plan::walk(&example.nodes, &mut |layer| if let Layer::Use { symbol, props, children: Some(children), .. } = layer
                    && *symbol == atom.symbol && found.is_none()
                    && matches!(props.get(prop), Some(PropValue::Text(v)) if v.starts_with("icon"))
                {
                    found = Some(children.clone());
                });
            }
            if let Some(found) = found {
                let Layer::Use { symbol, item, own, attrs, styles, .. } = self.instance(atom, BTreeMap::new()) else { return Vec::new() };
                return vec![Layer::Use { symbol, item, own, attrs, styles, props: [(prop.to_owned(), value.clone())].into(), children: Some(found) }];
            }
        }
        match <[Layer; 1]>::try_from(self.standard(item)) {
            Ok([Layer::Use { symbol, item, own, attrs, mut props, styles, children }]) if symbol == atom.symbol => {
                props.insert(prop.to_owned(), value.clone());
                vec![Layer::Use { symbol, item, own, attrs, props, styles, children }]
            }
            _ => vec![self.instance(atom, [(prop.to_owned(), value.clone())].into())],
        }
    }

    pub fn instance(&self, atom: &Atom, props: BTreeMap<String, PropValue>) -> Layer {
        // A field alone on the canvas has no parent to fill.
        let vertical = matches!(props.get("orientation"), Some(PropValue::Text(o)) if o == "vertical");
        let styles = if vertical { [("height".into(), "80px".into())].into() } else { BTreeMap::new() };
        Layer::Use { symbol: atom.symbol.clone(), item: atom.item.clone(), own: atom.kit == self.id, attrs: BTreeMap::new(), props, styles, children: None }
    }
}

pub(crate) fn unpack<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    serde_json::from_slice(&miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, 128 << 20).ok()?).ok()
}

/// shadcn/ui as Sheet ships it.
pub fn shadcn() -> &'static Kit {
    static KIT: OnceLock<Kit> = OnceLock::new();
    KIT.get_or_init(|| unpack(include_bytes!("../data/shadcn.json.z")).unwrap_or_default())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
