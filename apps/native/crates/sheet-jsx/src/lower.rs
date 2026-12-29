use std::collections::BTreeMap;

use tree_sitter::Node;

use crate::expr::identifier;
use crate::props::{Inputs, inputs};
use crate::syntax::{
    MAX_DEPTH, attributes, children, effect_call_location, error, field, first, function, jsx_name,
    literal, location, opening, text, tree, unescape, unwrap_expr,
};
use crate::{Child, Definition, Element, Expr, Kind, Usage, Value};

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
        stylesheet: None,
        remaining: 8 * 1024 * 1024,
    };
    for fallback in lower.inputs.fallbacks.values().copied().collect::<Vec<_>>() {
        lower.render(fallback, 0)?;
    }
    let body = field(node, "body")?;
    let mut body = if body.kind() == "statement_block" {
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
    if lower.stylesheet.is_some() {
        if !matches!(body.first(), Some(Child::Element(e)) if e.tag == "style") || body.len() < 2 {
            return Err(error(node, "Keep component CSS before the root, outside the layer tree"));
        }
        body.remove(0);
    }
    Ok(Definition {
        props: lower.inputs.props,
        body,
        css: lower.stylesheet,
    })
}

struct Lower<'t> {
    source: &'t str,
    inputs: Inputs<'t>,
    defaults: BTreeMap<String, Value>,
    constants: BTreeMap<&'t str, Node<'t>>,
    stylesheet: Option<String>,
    remaining: usize,
}

impl<'t> Lower<'t> {
    /// Standalone copies have a single marked, static stylesheet next to
    /// the root. Reject other style tags, computed CSS and extra attributes.
    fn element(&mut self, node: Node<'t>, element: Element) -> Result<Child, String> {
        if element.tag.eq_ignore_ascii_case("style") {
            if element.tag == "style" && element.styles.is_empty() && element.attrs.len() == 1
                && matches!(element.attrs.get("data-component-css"), Some(Expr::Literal(Value::Text(s))) if s.is_empty())
                && let [Child::Text(Expr::Literal(Value::Text(css)))] = element.children.as_slice()
                && self.stylesheet.is_none()
            {
                self.stylesheet = Some(css.clone());
            } else {
                return Err(error(node, "Supply the component's CSS separately as a static stylesheet"));
            }
        }
        Ok(Child::Element(element))
    }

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
                || self.inputs.local(name).is_some()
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
                if let Some(prop) = self.inputs.local(name) {
                    Ok(Expr::Prop(prop.name.clone()))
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
            "call_expression" if self.inputs.helper.is_some() => {
                if let Some(expr) = self.effect_expr(node, next)? {
                    Ok(expr)
                } else {
                    Err(error(
                        node,
                        "Calls, hooks and map loops cannot be run; pass a result as a prop or use a slot",
                    ))
                }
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

    fn slot(&self, node: Node<'_>) -> Option<String> {
        let prop = self.inputs.local(text(self.source, node))?;
        (node.kind() == "identifier" && prop.kind == Kind::Slot).then(|| prop.name.clone())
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
                self.element(node, element)?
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
                        name,
                        fallback: self.render(field(node, "right")?, next)?,
                    }
                } else {
                    Child::Text(self.expr(node, 0)?)
                }
            }
            "true" | "false" | "null" | "undefined" => return Ok(Vec::new()),
            "array" if self.inputs.helper.is_some() => {
                let mut out = Vec::new();
                for item in children(node) {
                    out.extend(self.render(item, next)?);
                }
                return Ok(out);
            }
            "member_expression" | "call_expression" if self.inputs.helper.is_some() => {
                let helper = self.inputs.helper.unwrap_or("h");
                if let Some(children) = self.try_effect_render(node, helper, next)? {
                    return Ok(children);
                }
                Child::Text(self.expr(node, 0)?)
            }
            _ => {
                if let Some(name) = self.slot(node) {
                    let fallback = match self.inputs.fallbacks.get(&name) {
                        Some(&value) => self.render(value, next)?,
                        None => Vec::new(),
                    };
                    Child::Slot {
                        name,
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
                crate::StyleValue {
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

    fn effect_expr(&mut self, node: Node<'t>, depth: usize) -> Result<Option<Expr>, String> {
        let callee = field(node, "function")?;
        let args_node = field(node, "arguments")?;
        let args: Vec<_> = children(args_node).collect();
        if callee.kind() == "identifier" && text(self.source, callee) == "String" && args.len() == 1 {
            return Ok(Some(Expr::Concat(vec![self.expr(args[0], depth)?])));
        }
        if callee.kind() == "member_expression"
            && callee.child_by_field_name("property").is_some_and(|p| text(self.source, p) == "classNames")
        {
            return Ok(Some(self.class_tokens(&args, depth)?));
        }
        Ok(None)
    }

    fn class_tokens(&mut self, args: &[Node<'t>], depth: usize) -> Result<Expr, String> {
        let mut parts = Vec::new();
        for arg in args {
            let expr = self.expr(*arg, depth)?;
            if matches!(expr, Expr::Literal(Value::Null | Value::Bool(false))) {
                continue;
            }
            if matches!(&expr, Expr::Literal(Value::Text(s)) if s.is_empty()) {
                continue;
            }
            let prefix = |e: Expr, spaced: bool| {
                if spaced {
                    Expr::Concat(vec![Expr::Literal(Value::Text(" ".into())), e])
                } else {
                    e
                }
            };
            let spaced = !parts.is_empty();
            match expr {
                Expr::Literal(Value::Text(s)) => {
                    if spaced {
                        parts.push(Expr::Literal(Value::Text(format!(" {s}"))));
                    } else {
                        parts.push(Expr::Literal(Value::Text(s)));
                    }
                }
                Expr::If(cond, yes, no) => {
                    let branch = |b: Box<Expr>| {
                        if matches!(*b, Expr::Literal(Value::Null | Value::Bool(false))) {
                            Expr::Literal(Value::Text(String::new()))
                        } else if matches!(&*b, Expr::Literal(Value::Text(s)) if s.is_empty()) {
                            Expr::Literal(Value::Text(String::new()))
                        } else {
                            prefix(*b, spaced)
                        }
                    };
                    let y = branch(yes);
                    let n = if no == cond { Expr::Literal(Value::Text(String::new())) } else { branch(no) };
                    parts.push(Expr::If(cond, Box::new(y), Box::new(n)));
                }
                other => {
                    parts.push(Expr::If(
                        Box::new(other.clone()),
                        Box::new(prefix(other, spaced)),
                        Box::new(Expr::Literal(Value::Text(String::new()))),
                    ));
                }
            }
        }
        match parts.len() {
            0 => Ok(Expr::Literal(Value::Text(String::new()))),
            1 => Ok(parts.remove(0)),
            _ => Ok(Expr::Concat(parts)),
        }
    }

    fn try_effect_render(
        &mut self,
        node: Node<'t>,
        helper: &str,
        depth: usize,
    ) -> Result<Option<Vec<Child>>, String> {
        // Check for nested Effect UI component call: `Badge(h)` or `Badge(h, { ... })`
        if node.kind() == "call_expression" {
            let callee = field(node, "function")?;
            if callee.kind() == "identifier" {
                let tag = text(self.source, callee);
                let args: Vec<_> = children(field(node, "arguments")?).collect();
                if tag.starts_with(|c: char| c.is_ascii_uppercase())
                    && jsx_name(tag)
                    && args.first().is_some_and(|a| a.kind() == "identifier" && text(self.source, *a) == helper)
                {
                    return Ok(Some(vec![self.effect_component_call(node, tag, &args, depth)?]));
                }
            }
        }
        // Check if rooted at `helper` (e.g. `h.div...`, `h.el(...)`, `h.text(...)`)
        self.effect_builder(node, helper, depth)
    }

    fn effect_component_call(
        &mut self,
        node: Node<'t>,
        tag: &str,
        args: &[Node<'t>],
        depth: usize,
    ) -> Result<Child, String> {
        if args.len() > 2 {
            return Err(error(
                node,
                "Pass component props in one object argument, e.g. Badge(h, { label: \"New\" })",
            ));
        }
        let (location, _) = effect_call_location(self.source, node)?;
        let mut element = Element {
            tag: tag.into(),
            attrs: BTreeMap::new(),
            styles: BTreeMap::new(),
            children: Vec::new(),
            location,
        };
        if let Some(&props_arg) = args.get(1) {
            let obj = unwrap_expr(props_arg)?;
            if obj.kind() != "object" {
                return Err(error(
                    props_arg,
                    "Pass component props as a literal object, e.g. Badge(h, { label: \"New\" })",
                ));
            }
            for pair in children(obj) {
                let (key, value) = match pair.kind() {
                    "pair" => (field(pair, "key")?, field(pair, "value")?),
                    "shorthand_property_identifier" => (pair, pair),
                    _ => {
                        return Err(error(
                            pair,
                            "List each component prop explicitly; spreads are unsupported",
                        ));
                    }
                };
                let name = if key.kind() == "string" {
                    let raw = text(self.source, key);
                    unescape(key, &raw[1..raw.len() - 1])?
                } else {
                    text(self.source, key).to_owned()
                };
                if name == "style" {
                    self.styles(unwrap_expr(value)?, &mut element)?;
                } else if name == "children" {
                    element.children.extend(self.render(value, depth + 1)?);
                } else {
                    let expr = self.expr(value, 0)?;
                    self.check_safe_attr(pair, &name, &expr)?;
                    element.attrs.insert(name, expr);
                }
            }
        }
        Ok(Child::Element(element))
    }

    fn effect_builder(
        &mut self,
        root_node: Node<'t>,
        helper: &str,
        depth: usize,
    ) -> Result<Option<Vec<Child>>, String> {
        enum Step<'a> {
            /// Direct call on the root builder: `h.div(a, b)` or `h.el("div", a)` or `h.text("hi")`.
            RootCall(Vec<Node<'a>>),
            /// Method call on a builder: `.class(...)`, `.attr(...)`, `.children(...)`, etc.
            Method(&'a str, Node<'a>, Vec<Node<'a>>),
        }

        // Unwind the fluent chain from outermost call/member back to `h.<tag>`.
        let mut cur = root_node;
        let mut steps: Vec<Step<'t>> = Vec::new();
        let base_tag: &str;
        loop {
            cur = unwrap_expr(cur)?;
            match cur.kind() {
                "call_expression" => {
                    let callee = unwrap_expr(field(cur, "function")?)?;
                    let args: Vec<_> = children(field(cur, "arguments")?).collect();
                    if callee.kind() == "member_expression" {
                        let obj = unwrap_expr(field(callee, "object")?)?;
                        let prop = text(self.source, field(callee, "property")?);
                        if obj.kind() == "identifier" && text(self.source, obj) == helper {
                            base_tag = prop;
                            steps.push(Step::RootCall(args));
                            break;
                        }
                        steps.push(Step::Method(prop, cur, args));
                        cur = obj;
                    } else {
                        return Ok(None);
                    }
                }
                "member_expression" => {
                    let obj = unwrap_expr(field(cur, "object")?)?;
                    let prop = text(self.source, field(cur, "property")?);
                    if obj.kind() == "identifier" && text(self.source, obj) == helper {
                        base_tag = prop;
                        break;
                    }
                    return Ok(None);
                }
                _ => return Ok(None),
            }
        }
        steps.reverse();

        if base_tag == "text" {
            let Some(Step::RootCall(args)) = steps.first() else {
                return Err(error(root_node, "Call h.text(...) with a text expression"));
            };
            if steps.len() != 1 || args.len() != 1 {
                return Err(error(root_node, "Pass one text expression to h.text(...)"));
            }
            return Ok(Some(vec![Child::Text(self.expr(args[0], 0)?)]));
        }

        let mut tag = if base_tag == "svgText" {
            "text".to_owned()
        } else {
            base_tag.to_owned()
        };
        let mut shorthand_children: Vec<Node<'t>> = Vec::new();
        let mut method_start = 0;

        if base_tag == "el" {
            let Some(Step::RootCall(args)) = steps.first() else {
                return Err(error(root_node, "Pass a literal tag name to h.el(\"tag\")"));
            };
            let Some(&first_arg) = args.first() else {
                return Err(error(root_node, "Pass a literal tag name to h.el(\"tag\")"));
            };
            let Value::Text(t) = literal(self.source, first_arg)? else {
                return Err(error(first_arg, "Pass a literal tag name string to h.el(...)"));
            };
            tag = t;
            shorthand_children.extend_from_slice(&args[1..]);
            method_start = 1;
        } else if let Some(Step::RootCall(args)) = steps.first() {
            shorthand_children.extend_from_slice(args);
            method_start = 1;
        }

        if !jsx_name(&tag)
            || matches!(
                tag.to_ascii_lowercase().as_str(),
                "script" | "iframe" | "embed" | "object" | "base" | "meta" | "link"
            )
        {
            return Err(error(
                root_node,
                "Use a safe HTML/SVG tag or a named component, not an active or computed tag",
            ));
        }

        let mut element = Element {
            tag,
            attrs: BTreeMap::new(),
            styles: BTreeMap::new(),
            children: Vec::new(),
            location: Usage {
                range: root_node.byte_range(),
                effect_helper: None,
                attrs: BTreeMap::new(),
                literals: BTreeMap::new(),
                insert_at: root_node.end_byte(),
                children: None,
                style_insert: None,
                style_values: BTreeMap::new(),
            },
        };

        for kid in shorthand_children {
            element.children.extend(self.render(kid, depth + 1)?);
        }

        for step in &steps[method_start..] {
            let Step::Method(method, call_node, args) = step else {
                continue;
            };
            match *method {
                "class" => {
                    let cls = self.class_tokens(args, 0)?;
                    self.merge_class_attr(&mut element, cls);
                }
                "id" => {
                    if args.len() != 1 {
                        return Err(error(*call_node, "Pass one value to .id(...)"));
                    }
                    element.attrs.insert("id".into(), self.expr(args[0], 0)?);
                }
                "attr" => {
                    if args.len() != 2 {
                        return Err(error(*call_node, "Pass a literal name and value to .attr(name, value)"));
                    }
                    let Value::Text(name) = literal(self.source, args[0])? else {
                        return Err(error(args[0], "Use a literal attribute name in .attr(...)"));
                    };
                    let expr = self.expr(args[1], 0)?;
                    self.check_safe_attr(*call_node, &name, &expr)?;
                    if name == "class" {
                        self.merge_class_attr(&mut element, expr);
                    } else {
                        element.attrs.insert(name, expr);
                    }
                }
                "attrs" => {
                    if args.len() != 1 {
                        return Err(error(*call_node, "Pass an object literal to .attrs({ ... })"));
                    }
                    let obj = unwrap_expr(args[0])?;
                    if obj.kind() != "object" {
                        return Err(error(args[0], "Use an object literal in .attrs({ ... })"));
                    }
                    for pair in children(obj) {
                        let (key, value) = match pair.kind() {
                            "pair" => (field(pair, "key")?, field(pair, "value")?),
                            "shorthand_property_identifier" => (pair, pair),
                            _ => {
                                return Err(error(
                                    pair,
                                    "List each attribute explicitly in .attrs({ ... }); spreads are unsupported",
                                ));
                            }
                        };
                        let name = if key.kind() == "string" {
                            let raw = text(self.source, key);
                            unescape(key, &raw[1..raw.len() - 1])?
                        } else {
                            text(self.source, key).to_owned()
                        };
                        let expr = self.expr(value, 0)?;
                        self.check_safe_attr(pair, &name, &expr)?;
                        if name == "class" {
                            self.merge_class_attr(&mut element, expr);
                        } else {
                            element.attrs.insert(name, expr);
                        }
                    }
                }
                "style" => {
                    if args.len() != 1 {
                        return Err(error(*call_node, "Pass a style object to .style({ ... })"));
                    }
                    self.styles(unwrap_expr(args[0])?, &mut element)?;
                }
                "children" => {
                    for arg in args {
                        element.children.extend(self.render(*arg, depth + 1)?);
                    }
                }
                "value" => {
                    if args.len() != 1 {
                        return Err(error(*call_node, "Pass one value to .value(...)"));
                    }
                    let expr = self.expr(args[0], 0)?;
                    if element.tag == "textarea" {
                        element.children.push(Child::Text(expr));
                    } else {
                        element.attrs.insert("value".into(), expr);
                    }
                }
                "disabled" | "checked" | "selected" | "open" => {
                    if args.len() != 1 {
                        return Err(error(*call_node, format!("Pass one boolean value to .{method}(...)")));
                    }
                    element.attrs.insert((*method).into(), self.expr(args[0], 0)?);
                }
                "key" => {
                    if args.len() != 1 {
                        return Err(error(*call_node, "Pass a literal string or number to .key(...)"));
                    }
                    let val @ (Value::Text(_) | Value::Number(_)) = literal(self.source, args[0])? else {
                        return Err(error(args[0], "Pass a literal string or number to .key(...)"));
                    };
                    element.attrs.insert("key".into(), Expr::Literal(val.clone()));
                    element.location.literals.insert("key".into(), val);
                }
                "on" | "onMount" | "ref" | "prop" | "props" | "draggable" | "dropTarget" | "popover"
                | "modal" => {
                    return Err(error(
                        *call_node,
                        format!("Unsafe or interactive Effect UI method .{method}(...); remove it before importing"),
                    ));
                }
                other => {
                    return Err(error(
                        *call_node,
                        format!("Unsupported Effect UI builder method .{other}(...)"),
                    ));
                }
            }
        }

        Ok(Some(vec![self.element(root_node, element)?]))
    }

    fn merge_class_attr(&self, element: &mut Element, next: Expr) {
        if matches!(&next, Expr::Literal(Value::Text(s)) if s.is_empty()) {
            return;
        }
        match element.attrs.remove("class") {
            Some(prev) => {
                element.attrs.insert(
                    "class".into(),
                    Expr::Concat(vec![prev, Expr::Literal(Value::Text(" ".into())), next]),
                );
            }
            None => {
                element.attrs.insert("class".into(), next);
            }
        }
    }

    fn check_safe_attr(&self, node: Node<'_>, name: &str, expr: &Expr) -> Result<(), String> {
        if name.is_empty()
            || name.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '=' | '>' | '<' | '/' | '"' | '\''))
        {
            return Err(error(node, "Use a valid HTML/SVG attribute name"));
        }
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("on")
            || matches!(
                lower.as_str(),
                "dangerouslysetinnerhtml" | "innerhtml" | "srcdoc" | "ref" | "__proto__"
            )
        {
            return Err(error(
                node,
                format!("Unsafe or interactive attribute {name}; remove it before importing"),
            ));
        }
        if matches!(
            lower.as_str(),
            "src" | "href" | "xlinkhref" | "xlink:href" | "action" | "formaction"
        ) && unsafe_url(expr, &self.defaults)
        {
            return Err(error(
                node,
                "Unsafe URL; supply a non-executable resource URL",
            ));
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
