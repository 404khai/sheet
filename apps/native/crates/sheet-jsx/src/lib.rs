//! Lower one selected TSX function to static, editable data. No imports are loaded
//! and no JavaScript is executed.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

mod expr;
mod lower;
mod props;
mod syntax;

pub use expr::{Expr, Value, attribute_prop, identifier, prop_local};
pub use lower::parse;
pub use props::{Parameters, VariantParameter, locals, parameters, variant_parameter};
pub use syntax::{StyleValue, Usage, function_range, single_component_name, usage};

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

#[cfg(test)]
mod tests;
