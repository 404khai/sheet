use std::collections::BTreeMap;
use std::ops::{ControlFlow, Range};

use tree_sitter::{Node, ParseOptions, Parser, Tree};

use crate::{Usage, Value, expr::identifier, source::MAX_SOURCE};

pub(super) const MAX_DEPTH: usize = 64;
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

/// If `value` is an Effect UI `Html.component(...).make({ ..., view: ... })` call,
/// return the `view` function node.
pub(super) fn effect_component_view<'t>(source: &str, value: Node<'t>) -> Option<Node<'t>> {
    let value = unwrap_expr(value).ok()?;
    if value.kind() != "call_expression" {
        return None;
    }
    let callee = value.child_by_field_name("function")?;
    if callee.kind() != "member_expression" {
        return None;
    }
    let method = callee.child_by_field_name("property")?;
    if text(source, method) != "make" {
        return None;
    }
    let receiver = unwrap_expr(callee.child_by_field_name("object")?).ok()?;
    if receiver.kind() != "call_expression" {
        return None;
    }
    let ctor = receiver.child_by_field_name("function")?;
    let ctor_ok = match ctor.kind() {
        "member_expression" => ctor
            .child_by_field_name("property")
            .is_some_and(|p| matches!(text(source, p), "component" | "define")),
        _ => false,
    };
    if !ctor_ok {
        return None;
    }
    let args = value.child_by_field_name("arguments")?;
    let spec = unwrap_expr(children(args).next()?).ok()?;
    if spec.kind() != "object" {
        return None;
    }
    for entry in children(spec) {
        if entry.kind() == "pair"
            && entry.child_by_field_name("key").is_some_and(|k| text(source, k) == "view")
        {
            let view = unwrap_expr(entry.child_by_field_name("value")?).ok()?;
            if matches!(view.kind(), "arrow_function" | "function_expression") {
                return Some(view);
            }
        }
        if entry.kind() == "method_definition"
            && entry.child_by_field_name("name").is_some_and(|k| text(source, k) == "view")
        {
            return Some(entry);
        }
    }
    None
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
                let unwrapped = unwrap_expr(value)?;
                if !matches!(unwrapped.kind(), "arrow_function" | "function_expression")
                    && effect_component_view(source, unwrapped).is_none()
                {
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
    found.ok_or_else(|| "Copy a named JSX, TSX, or Effect UI component, for example `function Badge() { return <b>New</b> }`.".into())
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
                if field(declaration, "kind")?.kind() != "const" || children(declaration).count() != 1 {
                    return Err(error(
                        binding,
                        "Use a named function or a standalone const function declaration",
                    ));
                }
                if matches!(value.kind(), "arrow_function" | "function_expression") {
                    value
                } else if let Some(view) = effect_component_view(source, value) {
                    view
                } else {
                    return Err(error(
                        binding,
                        "Use a named function or a standalone const function declaration",
                    ));
                }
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
            effect_helper: None,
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

/// Locate an Effect UI component call `Tag(h)` or `Tag(h, { ... })`.
pub(super) fn effect_call_location(source: &str, node: Node<'_>) -> Result<(Usage, Option<String>), String> {
    let mut attrs = BTreeMap::new();
    let mut literals = BTreeMap::new();
    let mut key = None;
    let args = field(node, "arguments")?;
    let helper = first(args)?;
    let mut insert_at = helper.end_byte();
    if let Some(props_arg) = children(args).nth(1) {
        let props_obj = unwrap_expr(props_arg)?;
        if props_obj.kind() != "object" {
            return Err(error(
                props_arg,
                "Pass component props as a literal object to link or sync this Effect UI call",
            ));
        }
        insert_at = props_obj.end_byte().saturating_sub(1);
        for pair in children(props_obj) {
            let (name, value_node) = match pair.kind() {
                "pair" => {
                    let k = field(pair, "key")?;
                    let name = if k.kind() == "string" {
                        match literal(source, k)? {
                            Value::Text(s) => s,
                            _ => continue,
                        }
                    } else if k.kind() == "property_identifier" && !text(source, k).contains('\\') {
                        text(source, k).to_owned()
                    } else {
                        return Err(error(k, "Use a simple, explicit Effect UI property name"));
                    };
                    (name, Some(field(pair, "value")?))
                }
                "shorthand_property_identifier" if !text(source, pair).contains('\\') => {
                    (text(source, pair).to_owned(), None)
                }
                _ => return Err(error(pair, "List each Effect UI prop explicitly; spreads and methods can override props")),
            };
            if attrs.insert(name.clone(), pair.byte_range()).is_some() {
                return Err(error(pair, format!("Duplicate Effect UI property {name}; keep just one value")));
            }
            let value = value_node.and_then(|v| literal(source, v).ok());
            if name == "key" {
                let Some(v @ (Value::Text(_) | Value::Number(_))) = &value else {
                    return Err(error(pair, "Use a unique literal string or number for the Effect UI key"));
                };
                key = Some(v.clone().string());
            }
            if let Some(val) = value {
                literals.insert(name, val);
            }
        }
    }
    Ok((
        Usage {
            range: node.byte_range(),
            effect_helper: Some(text(source, helper).to_owned()),
            attrs,
            literals,
            insert_at,
            children: None,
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
    let helper = owner_fn
        .child_by_field_name("parameters")
        .and_then(|params| children(params).next())
        .and_then(|param| crate::props::is_effect_helper(source, param))
        .or_else(|| owner_fn.child_by_field_name("parameter").map(|p| text(source, p)).filter(|p| *p == "h"));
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
            "call_expression"
                if node
                    .child_by_field_name("function")
                    .is_some_and(|f| f.kind() == "identifier" && text(source, f) == tag)
                    && node.child_by_field_name("arguments").is_some_and(|args| {
                        let mut args = children(args);
                        args.next().is_some_and(|a| a.kind() == "identifier" && Some(text(source, a)) == helper)
                            && args.next().is_none_or(|a| unwrap_expr(a).is_ok_and(|n| n.kind() == "object"))
                            && args.next().is_none()
                    }) =>
            {
                let (usage, actual_key) = effect_call_location(source, node)?;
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
                            format!("Ambiguous {tag}(...) in {owner}; supply a unique literal key"),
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
