use std::collections::BTreeMap;

use tree_sitter::Node;

use crate::expr::identifier;
use crate::props::{Inputs, inputs};
use crate::syntax::{
    MAX_DEPTH, attributes, children, error, field, first, function, jsx_name, literal, location,
    opening, text, tree, unescape, unwrap_expr,
};
use crate::{Child, Definition, Element, Expr, Kind, Value};

pub fn parse(source: &str, symbol: &str) -> Result<Definition, String> {
    let tree = tree(source)?;
    let root = tree.root_node();
    let node = function(source, root, symbol)?.node;
    if node.child(0).is_some_and(|n| n.kind() == "async") {
        return Err(error(
            node,
            "Use a synchronous function; async components cannot be imported",
        ));
    }
    let inputs = inputs(source, root, node)?;
    let defaults = inputs
        .props
        .iter()
        .filter_map(|p| Some((p.name.clone(), p.default.clone()?)))
        .collect();
    let mut lower = Lower {
        source,
        inputs,
        defaults,
        constants: BTreeMap::new(),
        remaining: 8 * 1024 * 1024,
    };
    for fallback in lower.inputs.fallbacks.values().copied().collect::<Vec<_>>() {
        lower.render(fallback, 0)?;
    }
    let body = field(node, "body")?;
    let body = if body.kind() == "statement_block" {
        let statements: Vec<_> = children(body).collect();
        let mut rest = statements.as_slice();
        while let Some((statement, tail)) = rest.split_first() {
            if statement.kind() != "lexical_declaration" {
                break;
            }
            lower.bind(*statement)?;
            rest = tail;
        }
        lower.sequence(rest, 0)?
    } else {
        lower.render(body, 0)?
    };
    Ok(Definition {
        props: lower.inputs.props,
        body,
    })
}

struct Lower<'t> {
    source: &'t str,
    inputs: Inputs<'t>,
    defaults: BTreeMap<String, Value>,
    constants: BTreeMap<&'t str, Node<'t>>,
    remaining: usize,
}

impl<'t> Lower<'t> {
    fn charge(&mut self, node: Node<'_>, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err(error(
                node,
                "Nesting limit exceeded; simplify this expression or component",
            ));
        }
        self.remaining = self
            .remaining
            .checked_sub(256 + node.byte_range().len())
            .ok_or_else(|| {
                error(
                    node,
                    "Expanded JSX limit exceeded; reduce repeated expressions or slot defaults",
                )
            })?;
        Ok(())
    }

    fn bind(&mut self, declaration: Node<'t>) -> Result<(), String> {
        if field(declaration, "kind")?.kind() != "const" {
            return Err(error(
                declaration,
                "Only immutable const expressions are supported",
            ));
        }
        for binding in children(declaration) {
            let value = field(binding, "value")?;
            self.expr(value, 0)?;
            let name = text(self.source, field(binding, "name")?);
            if !identifier(name)
                || self.inputs.kind(name).is_some()
                || self.constants.insert(name, value).is_some()
            {
                return Err(error(
                    binding,
                    "Use a unique identifier for each derived const",
                ));
            }
        }
        Ok(())
    }

    fn branch(&mut self, node: Node<'t>, depth: usize) -> Result<Vec<Child>, String> {
        if node.kind() == "statement_block" {
            self.sequence(&children(node).collect::<Vec<_>>(), depth)
        } else {
            self.sequence(&[node], depth)
        }
    }

    fn sequence(&mut self, statements: &[Node<'t>], depth: usize) -> Result<Vec<Child>, String> {
        let Some((&statement, rest)) = statements.split_first() else {
            return Err("Return JSX or null from every component branch".into());
        };
        self.charge(statement, depth)?;
        match statement.kind() {
            "return_statement" if rest.is_empty() => self.render(first(statement)?, depth + 1),
            "if_statement" => {
                let condition = self.expr(field(statement, "condition")?, 0)?;
                let yes = self.branch(field(statement, "consequence")?, depth + 1)?;
                let no = if let Some(otherwise) = statement.child_by_field_name("alternative") {
                    if !rest.is_empty() {
                        return Err(error(
                            rest[0],
                            "Remove statements after the returning if/else",
                        ));
                    }
                    self.branch(first(otherwise)?, depth + 1)?
                } else {
                    self.sequence(rest, depth + 1)?
                };
                Ok(vec![Child::If { condition, yes, no }])
            }
            _ => Err(error(
                statement,
                "Use simple const expressions followed by if/return or JSX; loops, hooks and side effects cannot be imported",
            )),
        }
    }

    fn expr(&mut self, node: Node<'t>, depth: usize) -> Result<Expr, String> {
        self.charge(node, depth)?;
        let node = unwrap_expr(node)?;
        let next = depth + 1;
        match node.kind() {
            "string" | "number" | "true" | "false" | "null" | "undefined" => {
                Ok(Expr::Literal(literal(self.source, node)?))
            }
            "identifier" | "shorthand_property_identifier" => {
                let name = text(self.source, node);
                if self.inputs.kind(name).is_some() {
                    Ok(Expr::Prop(name.into()))
                } else if let Some(value) = self.constants.get(name) {
                    self.expr(*value, next)
                } else {
                    Err(error(
                        node,
                        format!(
                            "Unknown value {name}; pass it as a prop or define a simple local const"
                        ),
                    ))
                }
            }
            "unary_expression" if field(node, "operator")?.kind() == "!" => Ok(Expr::Not(
                Box::new(self.expr(field(node, "argument")?, next)?),
            )),
            "unary_expression" => Ok(Expr::Literal(literal(self.source, node)?)),
            "binary_expression" => {
                let left = field(node, "left")?;
                let a = Box::new(self.expr(left, next)?);
                let b = Box::new(self.expr(field(node, "right")?, next)?);
                match field(node, "operator")?.kind() {
                    "===" => Ok(Expr::Equal(a, b)),
                    "!==" => Ok(Expr::Not(Box::new(Expr::Equal(a, b)))),
                    "??" => Ok(Expr::Coalesce(a, b)),
                    "&&" => Ok(Expr::If(a, b, Box::new(self.expr(left, next)?))),
                    "||" => Ok(Expr::If(a, Box::new(self.expr(left, next)?), b)),
                    _ => Err(error(
                        node,
                        "Unsupported calculation; use a prop, a strict comparison, or a template string instead",
                    )),
                }
            }
            "ternary_expression" => Ok(Expr::If(
                Box::new(self.expr(field(node, "condition")?, next)?),
                Box::new(self.expr(field(node, "consequence")?, next)?),
                Box::new(self.expr(field(node, "alternative")?, next)?),
            )),
            "template_string" => {
                let mut parts = Vec::new();
                let mut start = node.start_byte() + 1;
                for sub in children(node).filter(|n| n.kind() == "template_substitution") {
                    if sub.start_byte() != start {
                        parts.push(Expr::Literal(Value::Text(unescape(
                            node,
                            &self.source[start..sub.start_byte()],
                        )?)));
                    }
                    parts.push(self.expr(first(sub)?, next)?);
                    start = sub.end_byte();
                }
                if parts.is_empty() {
                    return Ok(Expr::Literal(literal(self.source, node)?));
                }
                if start != node.end_byte() - 1 {
                    parts.push(Expr::Literal(Value::Text(unescape(
                        node,
                        &self.source[start..node.end_byte() - 1],
                    )?)));
                }
                Ok(Expr::Concat(parts))
            }
            "call_expression" | "new_expression" => Err(error(
                node,
                "Calls, hooks and map loops cannot be run; pass a result as a prop or use a slot",
            )),
            _ => Err(error(
                node,
                format!(
                    "Unsupported {}; use a literal, prop or conditional expression",
                    node.kind()
                ),
            )),
        }
    }

    fn slot(&self, node: Node<'_>) -> Option<&'t str> {
        let name = text(self.source, node);
        (node.kind() == "identifier" && self.inputs.kind(name) == Some(&Kind::Slot)).then_some(name)
    }

    fn render(&mut self, node: Node<'t>, depth: usize) -> Result<Vec<Child>, String> {
        self.charge(node, depth)?;
        let node = unwrap_expr(node)?;
        let next = depth + 1;
        let child = match node.kind() {
            "jsx_element" | "jsx_self_closing_element" => {
                let open = opening(node);
                let Some(tag) = open.child_by_field_name("name") else {
                    return self.content(node, next);
                };
                let tag = text(self.source, tag);
                if !jsx_name(tag)
                    || matches!(
                        tag.to_ascii_lowercase().as_str(),
                        "script"
                            | "iframe"
                            | "embed"
                            | "object"
                            | "base"
                            | "meta"
                            | "link"
                            | "style"
                    )
                {
                    return Err(error(
                        open,
                        "Use a safe HTML/SVG tag or a named component, not an active or computed tag",
                    ));
                }
                let (location, _) = location(self.source, node)?;
                let mut element = Element {
                    tag: tag.into(),
                    attrs: BTreeMap::new(),
                    styles: BTreeMap::new(),
                    children: Vec::new(),
                    location,
                };
                for attr in attributes(open) {
                    self.attribute(attr, &mut element)?;
                }
                if node.kind() == "jsx_element" {
                    element.children = self.content(node, next)?;
                }
                Child::Element(element)
            }
            "ternary_expression" => Child::If {
                condition: self.expr(field(node, "condition")?, 0)?,
                yes: self.render(field(node, "consequence")?, next)?,
                no: self.render(field(node, "alternative")?, next)?,
            },
            "binary_expression" if field(node, "operator")?.kind() == "&&" => Child::If {
                condition: self.expr(field(node, "left")?, 0)?,
                yes: self.render(field(node, "right")?, next)?,
                no: Vec::new(),
            },
            "binary_expression" if matches!(field(node, "operator")?.kind(), "??" | "||") => {
                if let Some(name) = self.slot(unwrap_expr(field(node, "left")?)?) {
                    Child::Slot {
                        name: name.into(),
                        fallback: self.render(field(node, "right")?, next)?,
                    }
                } else {
                    Child::Text(self.expr(node, 0)?)
                }
            }
            "true" | "false" | "null" | "undefined" => return Ok(Vec::new()),
            _ => {
                if let Some(name) = self.slot(node) {
                    let fallback = match self.inputs.fallbacks.get(name) {
                        Some(&value) => self.render(value, next)?,
                        None => Vec::new(),
                    };
                    Child::Slot {
                        name: name.into(),
                        fallback,
                    }
                } else {
                    Child::Text(self.expr(node, 0)?)
                }
            }
        };
        Ok(vec![child])
    }

    fn content(&mut self, node: Node<'t>, depth: usize) -> Result<Vec<Child>, String> {
        let mut out = Vec::new();
        let mut content = children(node).peekable();
        while let Some(child) = content.next() {
            match child.kind() {
                "jsx_opening_element" | "jsx_closing_element" => {}
                "jsx_text" | "html_character_reference" => {
                    let mut end = child.end_byte();
                    while let Some(next) = content
                        .next_if(|n| matches!(n.kind(), "jsx_text" | "html_character_reference"))
                    {
                        end = next.end_byte();
                    }
                    let s = jsx_text(&self.source[child.start_byte()..end]);
                    if !s.is_empty() {
                        out.push(Child::Text(Expr::Literal(Value::Text(s))));
                    }
                }
                "jsx_expression" => {
                    if let Some(value) = children(child).next() {
                        out.extend(self.render(value, depth)?);
                    }
                }
                _ => out.extend(self.render(child, depth)?),
            }
        }
        Ok(out)
    }

    fn attribute(&mut self, attr: Node<'t>, element: &mut Element) -> Result<(), String> {
        let name = text(self.source, first(attr)?);
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("on")
            || matches!(
                lower.as_str(),
                "dangerouslysetinnerhtml" | "innerhtml" | "srcdoc" | "ref" | "__proto__"
            )
        {
            return Err(error(
                attr,
                format!("Unsafe or interactive attribute {name}; remove it before importing"),
            ));
        }
        let value = children(attr).nth(1);
        if name == "style" {
            let value = value
                .filter(|v| v.kind() == "jsx_expression")
                .ok_or_else(|| error(attr, "Use an inline style object"))?;
            return self.styles(unwrap_expr(first(value)?)?, element);
        }
        let expr = match (element.location.literals.get(name), value) {
            (Some(value), _) => Expr::Literal(value.clone()),
            (_, Some(n)) if n.kind() == "jsx_expression" => self.expr(first(n)?, 0)?,
            _ => {
                return Err(error(
                    attr,
                    "Use scalar attributes or pass JSX through children",
                ));
            }
        };
        if matches!(
            lower.as_str(),
            "src" | "href" | "xlinkhref" | "xlink:href" | "action" | "formaction"
        ) && unsafe_url(&expr, &self.defaults)
        {
            return Err(error(
                attr,
                "Unsafe URL; supply a non-executable resource URL",
            ));
        }
        element.attrs.insert(name.into(), expr);
        Ok(())
    }

    fn styles(&mut self, object: Node<'t>, element: &mut Element) -> Result<(), String> {
        if object.kind() != "object" {
            return Err(error(
                object,
                "Use a literal inline style object, e.g. style={{ color: ink }}",
            ));
        }
        element.location.style_insert = Some(object.start_byte() + 1);
        for pair in children(object) {
            let (key, value) = match pair.kind() {
                "pair" => (field(pair, "key")?, field(pair, "value")?),
                "shorthand_property_identifier" => (pair, pair),
                _ => {
                    return Err(error(
                        pair,
                        "List each style explicitly; spreads and methods are unsupported",
                    ));
                }
            };
            let name = if key.kind() == "string" {
                let raw = text(self.source, key);
                unescape(key, &raw[1..raw.len() - 1])?
            } else {
                text(self.source, key).to_owned()
            };
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                || name == "__proto__"
            {
                return Err(error(key, "Use a simple CSS property or --token name"));
            }
            let property = css_name(&name);
            element.location.style_values.insert(
                property.clone(),
                crate::syntax::StyleValue {
                    range: value.byte_range(),
                    shorthand: pair == value,
                },
            );
            if element
                .styles
                .insert(property, self.expr(value, 0)?)
                .is_some()
            {
                return Err(error(pair, "Duplicate style property; keep one value"));
            }
        }
        Ok(())
    }
}

fn unsafe_url(value: &Expr, defaults: &BTreeMap<String, Value>) -> bool {
    match value {
        Expr::If(_, yes, no) | Expr::Coalesce(yes, no) => {
            unsafe_url(yes, defaults) || unsafe_url(no, defaults)
        }
        _ => {
            let Value::Text(s) = value.eval(defaults) else {
                return false;
            };
            let normalized: String = s
                .chars()
                .filter(|c| !c.is_ascii_whitespace() && !c.is_control())
                .collect();
            let normalized = normalized.to_ascii_lowercase();
            ["javascript:", "vbscript:", "data:text/html"]
                .iter()
                .any(|p| normalized.starts_with(p))
        }
    }
}

fn css_name(name: &str) -> String {
    if name.starts_with("--") {
        return name.into();
    }
    let mut out = String::new();
    if name.starts_with("ms") && name.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase) {
        out.push('-');
    }
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn jsx_text(raw: &str) -> String {
    let text = raw
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', " ");
    let mut result = String::new();
    let mut lines = text.split('\n').enumerate().peekable();
    while let Some((i, mut line)) = lines.next() {
        if i != 0 {
            line = line.trim_start_matches(' ');
        }
        if lines.peek().is_some() {
            line = line.trim_end_matches(' ');
        }
        if !line.is_empty() {
            if !result.is_empty() {
                result.push(' ');
            }
            result.push_str(line);
        }
    }
    html_escape::decode_html_entities(&result).into_owned()
}
