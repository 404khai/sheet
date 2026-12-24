use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Number;

use crate::source::MAX_SOURCE;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Text(String),
    Number(Number),
    Bool(bool),
    Null,
}

impl Value {
    pub fn truthy(&self) -> bool {
        match self {
            Self::Text(s) => !s.is_empty(),
            Self::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
            Self::Bool(b) => *b,
            Self::Null => false,
        }
    }

    fn equals(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.as_f64() == b.as_f64(),
            _ => self == other,
        }
    }

    pub(super) fn string(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |n| n.to_string()),
            Self::Bool(b) => b.to_string(),
            Self::Null => "null".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Expr {
    Literal(Value),
    Prop(String),
    Not(Box<Expr>),
    Equal(Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Concat(Vec<Expr>),
    Coalesce(Box<Expr>, Box<Expr>),
}

impl Expr {
    pub fn eval(&self, props: &BTreeMap<String, Value>) -> Value {
        match self {
            Self::Literal(v) => v.clone(),
            Self::Prop(name) => props.get(name).cloned().unwrap_or(Value::Null),
            Self::Not(e) => Value::Bool(!e.eval(props).truthy()),
            Self::Equal(a, b) => Value::Bool(a.eval(props).equals(&b.eval(props))),
            Self::If(c, yes, no) => if c.eval(props).truthy() { yes } else { no }.eval(props),
            Self::Concat(parts) => {
                let mut text = String::new();
                for part in parts {
                    let value = part.eval(props).string();
                    if text.len() + value.len() > MAX_SOURCE {
                        return Value::Null;
                    }
                    text.push_str(&value);
                }
                Value::Text(text)
            }
            Self::Coalesce(a, b) => match a.eval(props) {
                Value::Null => b.eval(props),
                v => v,
            },
        }
    }

    /// A JSX expression, not including the surrounding `{}`. Never splice untrusted
    /// identifiers or unescaped strings from a stored document into source.
    pub fn jsx(&self) -> String {
        self.jsx_with(&BTreeMap::new())
    }

    /// [`Self::jsx`] reading each prop through `locals` (prop → source local name), so a
    /// patch to the original function keeps its own `'aria-label': label` bindings.
    pub fn jsx_with(&self, locals: &BTreeMap<String, String>) -> String {
        match self {
            Self::Literal(v) => serde_json::to_string(v).unwrap_or_else(|_| "null".into()),
            Self::Prop(name) if locals.get(name).is_some_and(|l| identifier(l)) => locals[name].clone(),
            Self::Prop(name) if identifier(name) => name.clone(),
            Self::Prop(name) if attribute_prop(name) => prop_local(name),
            Self::Prop(_) => "null".into(),
            Self::Not(e) => format!("!({})", e.jsx_with(locals)),
            Self::Equal(a, b) => format!("({} === {})", a.jsx_with(locals), b.jsx_with(locals)),
            Self::If(c, yes, no) => format!("({} ? {} : {})", c.jsx_with(locals), yes.jsx_with(locals), no.jsx_with(locals)),
            Self::Concat(parts) => {
                let mut out = String::from("`");
                for part in parts {
                    out.push_str("${");
                    out.push_str(&part.jsx_with(locals));
                    out.push('}');
                }
                out.push('`');
                out
            }
            Self::Coalesce(a, b) => format!("({} ?? {})", a.jsx_with(locals), b.jsx_with(locals)),
        }
    }

    pub fn optional_jsx(&self) -> String {
        self.optional_jsx_with(&BTreeMap::new())
    }

    pub fn optional_jsx_with(&self, locals: &BTreeMap<String, String>) -> String {
        match self {
            Self::Literal(Value::Null) => "undefined".into(),
            Self::If(c, yes, no) => format!(
                "({} ? {} : {})",
                c.jsx_with(locals),
                yes.optional_jsx_with(locals),
                no.optional_jsx_with(locals)
            ),
            Self::Coalesce(a, b) => format!("({} ?? {})", a.jsx_with(locals), b.optional_jsx_with(locals)),
            _ => self.jsx_with(locals),
        }
    }
}

/// A hyphenated attribute prop such as `aria-label` or `data-testid`, passed as
/// `'aria-label': ariaLabel` because it can't be a local name.
pub fn attribute_prop(s: &str) -> bool {
    (s.starts_with("aria-") || s.starts_with("data-"))
        && s.len() <= 48
        && s.split('-').all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
}

/// The local name generated code reads a prop through: `aria-label` → `ariaLabel`.
pub fn prop_local(name: &str) -> String {
    if !attribute_prop(name) {
        return name.to_owned();
    }
    let mut out = String::with_capacity(name.len());
    let mut upper = false;
    for c in name.chars() {
        if c == '-' {
            upper = true;
        } else if upper {
            out.push(c.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

pub fn identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '$' | '_'))
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '$' | '_'))
        && !matches!(
            s,
            "arguments"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "eval"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "return"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "with"
                | "yield"
        )
}
