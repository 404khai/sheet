//! Lower one selected TSX function to static, editable data. No imports are loaded
//! and no JavaScript is executed.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

mod expr;
#[cfg(not(target_arch = "wasm32"))]
mod lower;
#[cfg(not(target_arch = "wasm32"))]
mod props;
mod source;
#[cfg(not(target_arch = "wasm32"))]
mod syntax;
#[cfg(target_arch = "wasm32")]
mod unparsed;

pub use expr::{Expr, Value, attribute_prop, identifier, prop_local};
pub use source::{Parameters, StyleValue, Usage, VariantParameter};
#[cfg(not(target_arch = "wasm32"))]
pub use lower::parse;
#[cfg(not(target_arch = "wasm32"))]
pub use props::{locals, parameters, variant_parameter};
#[cfg(not(target_arch = "wasm32"))]
pub use syntax::{function_range, single_component_name, usage};
#[cfg(target_arch = "wasm32")]
pub use unparsed::{function_range, locals, parameters, parse, single_component_name, usage, variant_parameter};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub props: Vec<Prop>,
    pub body: Vec<Child>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prop {
    pub name: String,
    pub kind: Kind,
    pub default: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    Bool,
    Options(Vec<Value>),
    Slot,
    Auto,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Child {
    Element(Element),
    Text(Expr),
    Slot {
        name: String,
        fallback: Vec<Child>,
    },
    If {
        condition: Expr,
        yes: Vec<Child>,
        no: Vec<Child>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub tag: String,
    pub attrs: BTreeMap<String, Expr>,
    pub styles: BTreeMap<String, Expr>,
    pub children: Vec<Child>,
    pub location: Usage,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
