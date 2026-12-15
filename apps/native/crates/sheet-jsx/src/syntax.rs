use std::collections::BTreeMap;
use std::ops::{ControlFlow, Range};

use tree_sitter::{Node, ParseOptions, Parser, Tree};

use crate::{Value, expr::identifier};

pub(super) const MAX_DEPTH: usize = 64;
pub(super) const MAX_SOURCE: usize = 1024 * 1024;
const MAX_NODES: usize = 25_000;

pub(super) fn tree(source: &str) -> Result<Tree, String> {
    if source.len() > MAX_SOURCE {
        return Err("TSX source exceeds 1 MiB; supply a smaller module".into());
    }
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_typescript::LANGUAGE_TSX.into())
        .map_err(|e| format!("Cannot initialize the TSX parser: {e}"))?;
    let mut budget = 100_000;
    let mut check = |_: &tree_sitter::ParseState| {
        budget -= 1;
        if budget <= 0 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    parser
        .parse_with_options(
            &mut |offset, _| source.as_bytes().get(offset..).unwrap_or_default(),
            None,
            Some(ParseOptions::new().progress_callback(&mut check)),
        )
        .ok_or_else(|| "TSX parser work limit reached; simplify the module".into())
}

pub(super) fn error(node: Node<'_>, message: impl std::fmt::Display) -> String {
    let pos = node.start_position();
    format!("{}:{}: {message}", pos.row + 1, pos.column + 1)
}

pub(super) fn text<'s>(source: &'s str, node: Node<'_>) -> &'s str {
    &source[node.byte_range()]
}

pub(super) fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = node.walk();
    let mut more = cursor.goto_first_child();
    std::iter::from_fn(move || {
        while more {
            let child = cursor.node();
            more = cursor.goto_next_sibling();
            if child.is_named() && !child.is_extra() {
                return Some(child);
            }
        }
        None
    })
}

pub(super) fn first(node: Node<'_>) -> Result<Node<'_>, String> {
    children(node)
        .next()
        .ok_or_else(|| error(node, format!("Expected a value in {}", node.kind())))
}

pub(super) fn field<'t>(node: Node<'t>, name: &str) -> Result<Node<'t>, String> {
    node.child_by_field_name(name)
        .ok_or_else(|| error(node, format!("Expected {name} in {}", node.kind())))
}

pub(super) fn unwrap_expr(mut node: Node<'_>) -> Result<Node<'_>, String> {
    while matches!(
        node.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
    ) {
        node = first(node)?;
    }
    Ok(node)
}

pub(super) fn declarations(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    children(root).map(|node| node.child_by_field_name("declaration").unwrap_or(node))
}

pub(super) fn validate(source: &str, root: Node<'_>) -> Result<(), String> {
    if root.has_error() {
        let mut bad = root;
        while let Some(child) = bad.children(&mut bad.walk()).find(|n| n.has_error()) {
            bad = child;
        }
        return Err(error(
            bad,
            "Invalid TSX; fix the syntax before importing or editing this function",
        ));
    }
    if root.descendant_count() > MAX_NODES {
        return Err(error(
            root,
            "TSX node limit exceeded; split this component into smaller functions",
        ));
    }
    let mut stack = vec![(root, 0)];
    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(error(
                node,
                "TSX nesting limit exceeded; simplify this component",
            ));
        }
        if node.kind() == "jsx_element" {
            let tag = |node: Node<'_>| node.child_by_field_name("name").map(|n| text(source, n));
            if tag(field(node, "open_tag")?) != tag(field(node, "close_tag")?) {
                return Err(error(node, "Mismatched JSX tags; check the closing tag"));
            }
        }
        stack.extend(children(node).map(|child| (child, depth + 1)));
    }
    Ok(())
}

pub(super) struct Function<'t> {
    declaration: Node<'t>,
    pub node: Node<'t>,
}

pub fn single_component_name(source: &str) -> Result<String, String> {
    let tree = tree(source)?;
    let mut found = None;
    for declaration in declarations(tree.root_node()) {
        let binding = match declaration.kind() {
            "function_declaration" => declaration,
            "lexical_declaration" if children(declaration).count() == 1 => {
                let binding = first(declaration)?;
                let Some(value) = binding.child_by_field_name("value") else {
                    continue;
                };
                if !matches!(
                    unwrap_expr(value)?.kind(),
                    "arrow_function" | "function_expression"
                ) {
                    continue;
                }
                binding
            }
            _ => continue,
        };
        let Some(node) = binding.child_by_field_name("name") else {
            continue;
        };
        let name = text(source, node);
        if !name.starts_with(|c: char| c.is_ascii_uppercase()) || !identifier(name) {
            continue;
        }
        if found.replace(name.to_owned()).is_some() {
            return Err("Copy one component at a time, starting with its dependencies.".into());
        }
    }
    found.ok_or_else(|| "Copy a named JSX or TSX component, for example `function Badge() { return <b>New</b> }`.".into())
}

pub(super) fn function<'t>(
    source: &str,
    root: Node<'t>,
    symbol: &str,
) -> Result<Function<'t>, String> {
    if !identifier(symbol) {
        return Err("Supply the identifier of a named component function".into());
    }
    let mut found = None;
    let named = |node: Node<'_>| {
        node.child_by_field_name("name")
            .is_some_and(|n| text(source, n) == symbol)
    };
    for declaration in declarations(root) {
        let node = match declaration.kind() {
            "function_declaration" if named(declaration) => declaration,
            "lexical_declaration" => {
                let Some(binding) = children(declaration).find(|n| named(*n)) else {
                    continue;
                };
                let value = unwrap_expr(field(binding, "value")?)?;
                if !matches!(value.kind(), "arrow_function" | "function_expression")
                    || field(declaration, "kind")?.kind() != "const"
                    || children(declaration).count() != 1
                {
                    return Err(error(
                        binding,
                        "Use a named function or a standalone const function declaration",
                    ));
                }
                value
            }
            _ => continue,
        };
        if found.is_some() {
            return Err(error(
                node,
                format!("Ambiguous function {symbol}; use a unique declaration"),
            ));
        }
        validate(source, declaration)?;
        found = Some(Function { declaration, node });
    }
    found.ok_or_else(|| {
        format!("No top-level function named {symbol}; supply its declaring TSX module")
    })
}

/// The declaration, excluding any `export` or `export default` prefix.
pub fn function_range(source: &str, symbol: &str) -> Result<Range<usize>, String> {
    let tree = tree(source)?;
    Ok(function(source, tree.root_node(), symbol)?
        .declaration
        .byte_range())
}

/// Half-open byte ranges in the unmodified UTF-8 module. Each attribute spans
/// its own name and value; `children` is absent only for a self-closing tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    pub range: Range<usize>,
    pub attrs: BTreeMap<String, Range<usize>>,
    /// An attribute present in `attrs` but missing here is not a scalar literal.
    pub literals: BTreeMap<String, Value>,
    pub insert_at: usize,
    pub children: Option<Range<usize>>,
    pub style_insert: Option<usize>,
    pub style_values: BTreeMap<String, StyleValue>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleValue {
    pub range: Range<usize>,
    pub shorthand: bool,
}

impl Usage {
    pub fn open_tag(&self) -> Range<usize> {
        self.range.start..self.children.as_ref().map_or(self.range.end, |c| c.start)
    }
}

pub(super) fn opening(node: Node<'_>) -> Node<'_> {
    node.child_by_field_name("open_tag").unwrap_or(node)
}

pub(super) fn attributes(open: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    children(open).filter(|n| matches!(n.kind(), "jsx_attribute" | "jsx_expression"))
}

pub(super) fn jsx_string(source: &str, node: Node<'_>) -> String {
    let quoted = text(source, node);
    html_escape::decode_html_entities(&quoted[1..quoted.len() - 1]).into_owned()
}

pub(super) fn jsx_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

pub(super) fn location(source: &str, node: Node<'_>) -> Result<(Usage, Option<String>), String> {
    let open = opening(node);
    let mut attrs = BTreeMap::new();
    let mut literals = BTreeMap::new();
    let mut key = None;
    for attr in attributes(open) {
        if attr.kind() != "jsx_attribute" {
            return Err(error(
                attr,
                "Spread attributes can override props; list each prop explicitly",
            ));
        }
        let name = text(source, first(attr)?);
        if !name.split(':').all(jsx_name) {
            return Err(error(attr, "Use a simple, unescaped JSX attribute name"));
        }
        if attrs.insert(name.to_owned(), attr.byte_range()).is_some() {
            return Err(error(
                attr,
                format!("Duplicate JSX attribute {name}; keep just one value"),
            ));
        }
        let value = match children(attr).nth(1) {
            None => Some(Value::Bool(true)),
            Some(n) if n.kind() == "string" => Some(Value::Text(jsx_string(source, n))),
            Some(n) if n.kind() == "jsx_expression" => literal(source, first(n)?).ok(),
            _ => None,
        };
        if name == "key" {
            let Some(v @ (Value::Text(_) | Value::Number(_))) = value.as_ref() else {
                return Err(error(
                    attr,
                    "Dynamic JSX key; use a unique literal string or number",
                ));
            };
            key = Some(v.clone().string());
        }
        if let Some(value) = value {
            literals.insert(name.to_owned(), value);
        }
    }
    let children = node
        .child_by_field_name("close_tag")
        .map(|close| open.end_byte()..close.start_byte());
    if children.is_some() && attrs.contains_key("children") {
        return Err(error(
            open,
            "Use either a children prop or nested JSX, not both",
        ));
    }
    let insert_at = open.end_byte() - if children.is_some() { 1 } else { 2 };
    Ok((
        Usage {
            range: node.byte_range(),
            attrs,
            literals,
            insert_at,
            children,
            style_insert: None,
            style_values: BTreeMap::new(),
        },
        key,
    ))
}

/// Find one syntactic occurrence without evaluating the owner or requiring its
/// unrelated code to be expressible as a static component.
pub fn usage(source: &str, owner: &str, tag: &str, key: Option<&str>) -> Result<Usage, String> {
    if !jsx_name(tag) {
        return Err("Supply a simple JSX tag or component name".into());
    }
    let tree = tree(source)?;
    let owner_fn = function(source, tree.root_node(), owner)?.node;
    let mut stack = vec![(field(owner_fn, "body")?, false)];
    let mut found = None;
    while let Some((node, repeated)) = stack.pop() {
        match node.kind() {
            "function_declaration"
            | "function_expression"
            | "class_declaration"
            | "method_definition" => {
                continue;
            }
            "arrow_function"
                if node
                    .parent()
                    .is_some_and(|p| p.kind() == "variable_declarator") =>
            {
                continue;
            }
            "jsx_element" | "jsx_self_closing_element"
                if opening(node)
                    .child_by_field_name("name")
                    .is_some_and(|n| text(source, n) == tag) =>
            {
                let (usage, actual_key) = location(source, node)?;
                if key.is_none() || key == actual_key.as_deref() {
                    if repeated {
                        return Err(error(
                            node,
                            "A callback or loop may render this usage more than once. Link an individual call outside the loop instead",
                        ));
                    }
                    if found.is_some() {
                        return Err(error(
                            node,
                            format!("Ambiguous <{tag}> in {owner}; supply a unique literal key"),
                        ));
                    }
                    found = Some(usage);
                }
            }
            _ => {}
        }
        let repeated = repeated
            || matches!(
                node.kind(),
                "arrow_function"
                    | "for_statement"
                    | "for_in_statement"
                    | "while_statement"
                    | "do_statement"
            );
        stack.extend(children(node).map(|child| (child, repeated)));
    }
    found.ok_or_else(|| format!("No matching <{tag}> in {owner}; check the tag and literal key"))
}

pub(super) fn literal(source: &str, node: Node<'_>) -> Result<Value, String> {
    let node = unwrap_expr(node)?;
    let raw = text(source, node);
    match node.kind() {
        "string" => Ok(Value::Text(unescape(node, &raw[1..raw.len() - 1])?)),
        "template_string" if !children(node).any(|n| n.kind() == "template_substitution") => {
            Ok(Value::Text(unescape(node, &raw[1..raw.len() - 1])?))
        }
        "number" => number(node, raw),
        "unary_expression"
            if field(node, "operator")?.kind() == "-"
                && field(node, "argument")?.kind() == "number" =>
        {
            number(
                node,
                &format!("-{}", text(source, field(node, "argument")?)),
            )
        }
        "true" | "false" => Ok(Value::Bool(node.kind() == "true")),
        "null" | "undefined" => Ok(Value::Null),
        _ => Err(error(
            node,
            "Expected a literal string, number, boolean or null",
        )),
    }
}

fn number(node: Node<'_>, raw: &str) -> Result<Value, String> {
    let raw = raw.replace('_', "");
    raw.parse()
        .ok()
        .or_else(|| {
            raw.parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
        })
        .map(Value::Number)
        .ok_or_else(|| error(node, "Use a finite decimal number"))
}

pub(super) fn unescape(node: Node<'_>, raw: &str) -> Result<String, String> {
    if !raw.contains('\\') {
        return Ok(raw.to_owned());
    }
    let mut json = String::from("\"");
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some(c @ ('\'' | '`' | '$')) => json.push(c),
                Some('\n') => {}
                Some(c) => {
                    json.push('\\');
                    json.push(c);
                }
                None => return Err(error(node, "Incomplete string escape")),
            },
            '"' => json.push_str("\\\""),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            c => json.push(c),
        }
    }
    json.push('"');
    serde_json::from_str(&json).map_err(|_| {
        error(
            node,
            "Unsupported string escape; use plain text or a JSON escape",
        )
    })
}
