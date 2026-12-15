use std::collections::BTreeMap;
use std::ops::Range;

use tree_sitter::Node;

use crate::expr::identifier;
use crate::syntax::{
    children, declarations, error, field, first, function, literal, text, tree, validate,
};
use crate::{Kind, Prop, Value};

#[derive(Default)]
pub(super) struct Inputs<'t> {
    pub props: Vec<Prop>,
    pub fallbacks: BTreeMap<String, Node<'t>>,
}

impl Inputs<'_> {
    pub fn kind(&self, name: &str) -> Option<&Kind> {
        self.props.iter().find(|p| p.name == name).map(|p| &p.kind)
    }
}

struct Types<'t> {
    source: &'t str,
    local: BTreeMap<&'t str, Node<'t>>,
    remaining: usize,
}

impl<'t> Types<'t> {
    fn new(source: &'t str, root: Node<'t>) -> Self {
        let local = declarations(root)
            .filter(|n| matches!(n.kind(), "type_alias_declaration" | "interface_declaration"))
            .filter_map(|n| Some((text(source, n.child_by_field_name("name")?), n)))
            .collect();
        Self {
            source,
            local,
            remaining: 4 * 1024 * 1024,
        }
    }

    fn resolve(&mut self, mut node: Node<'t>) -> Result<Node<'t>, String> {
        for _ in 0..16 {
            node = match node.kind() {
                "type_annotation" | "parenthesized_type" => first(node)?,
                "type_identifier" if self.local.contains_key(text(self.source, node)) => {
                    let declaration = self.local[text(self.source, node)];
                    self.remaining = self
                        .remaining
                        .checked_sub(declaration.byte_range().len())
                        .ok_or_else(|| {
                            error(
                                node,
                                "Expanded type limit exceeded; simplify the prop types",
                            )
                        })?;
                    validate(self.source, declaration)?;
                    if declaration.kind() == "interface_declaration" {
                        field(declaration, "body")?
                    } else {
                        field(declaration, "value")?
                    }
                }
                _ => return Ok(node),
            };
        }
        Err(error(
            node,
            "Recursive or deeply aliased props type; inline the type instead",
        ))
    }

    fn fields(&mut self, param: Node<'t>) -> Result<BTreeMap<&'t str, Node<'t>>, String> {
        let mut fields = BTreeMap::new();
        let Some(annotation) = param.child_by_field_name("type") else {
            return Ok(fields);
        };
        let ty = self.resolve(annotation)?;
        match ty.kind() {
            "type_identifier" | "nested_type_identifier" => return Ok(fields),
            "object_type" | "interface_body" => {}
            _ => return Err(error(ty, "Use an object type or a local props interface")),
        }
        for property in children(ty) {
            if property.kind() == "property_signature" {
                let name = text(self.source, field(property, "name")?);
                if let Some(ty) = property.child_by_field_name("type") {
                    fields.insert(name, ty);
                }
            }
        }
        Ok(fields)
    }

    fn kind(&mut self, ty: Node<'t>) -> Result<Kind, String> {
        let ty = self.resolve(ty)?;
        let mut pending = vec![ty];
        let mut values = Vec::new();
        let mut scalar = None;
        let mut count = 0;
        while let Some(node) = pending.pop() {
            count += 1;
            if count > 256 {
                return Err(error(
                    ty,
                    "Recursive or large union type; use a short list of literal values",
                ));
            }
            let node = self.resolve(node)?;
            match node.kind() {
                "union_type" => {
                    let members: Vec<_> = children(node).collect();
                    pending.extend(members.into_iter().rev());
                }
                "literal_type" => {
                    let value = first(node)?;
                    if !matches!(value.kind(), "undefined" | "null") {
                        values.push(literal(self.source, value)?);
                    }
                }
                _ => {
                    let kind = match text(self.source, node) {
                        "string" => Kind::Text,
                        "number" => Kind::Number,
                        "boolean" => Kind::Bool,
                        "ReactNode" | "React.ReactNode" | "ReactElement" | "React.ReactElement"
                        | "JSX.Element" => Kind::Slot,
                        _ if matches!(
                            node.kind(),
                            "type_identifier" | "nested_type_identifier"
                        ) =>
                        {
                            Kind::Auto
                        }
                        _ => {
                            return Err(error(
                                node,
                                "Use a scalar, literal union or ReactNode prop; objects and callbacks cannot be imported",
                            ));
                        }
                    };
                    if scalar.replace(kind).is_some() {
                        return Err(error(
                            node,
                            "Use a union of literal prop values, not multiple data types",
                        ));
                    }
                }
            }
        }
        match scalar {
            Some(kind) if values.is_empty() => Ok(kind),
            None if !values.is_empty() => Ok(Kind::Options(values)),
            _ => Err(error(
                ty,
                "Use a scalar type or a union of literal prop values",
            )),
        }
    }
}

fn parameter(function: Node<'_>) -> Result<Option<Node<'_>>, String> {
    let invalid = || {
        error(
            function,
            "Destructure the component's props in one parameter, e.g. ({ title }: Props)",
        )
    };
    let params = function
        .child_by_field_name("parameters")
        .ok_or_else(invalid)?;
    let mut params = children(params);
    let Some(param) = params.next() else {
        return Ok(None);
    };
    let pattern = field(param, "pattern")?;
    if pattern.kind() != "object_pattern"
        || params.next().is_some()
        || param.child_by_field_name("value").is_some()
    {
        return Err(invalid());
    }
    Ok(Some(param))
}

/// Byte ranges of the destructuring pattern and its inline type, including
/// their braces but not the separating colon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameters {
    pub pattern: Range<usize>,
    pub annotation: Option<Range<usize>>,
}

/// Refuse named props types: changing a shared type is not a local function edit.
pub fn parameters(source: &str, symbol: &str) -> Result<Parameters, String> {
    let tree = tree(source)?;
    let node = function(source, tree.root_node(), symbol)?.node;
    let param = parameter(node)?
        .ok_or_else(|| error(node, "Destructure props in the component parameter first"))?;
    parameter_ranges(param)
}

fn parameter_ranges(param: Node<'_>) -> Result<Parameters, String> {
    let annotation = param.child_by_field_name("type").map(first).transpose()?;
    if let Some(ty) = annotation
        && ty.kind() != "object_type"
    {
        return Err(error(
            ty,
            "Update the named props type separately or inline it before adding a prop",
        ));
    }
    Ok(Parameters {
        pattern: field(param, "pattern")?.byte_range(),
        annotation: annotation.map(|ty| ty.byte_range()),
    })
}

pub enum VariantParameter {
    Empty(usize),
    New(Parameters),
    Extend(usize),
    Untyped,
}

pub fn variant_parameter(
    source: &str,
    symbol: &str,
    name: &str,
    existing: bool,
) -> Result<VariantParameter, String> {
    let tree = tree(source)?;
    let node = function(source, tree.root_node(), symbol)?.node;
    let Some(param) = parameter(node)? else {
        return Ok(VariantParameter::Empty(
            field(node, "parameters")?.start_byte() + 1,
        ));
    };
    let positions = parameter_ranges(param)?;
    if !existing {
        return Ok(VariantParameter::New(positions));
    }
    let Some(annotation) = param.child_by_field_name("type") else {
        return Ok(VariantParameter::Untyped);
    };
    for property in children(first(annotation)?) {
        if property.kind() == "property_signature" && text(source, field(property, "name")?) == name
        {
            let ty = first(field(property, "type")?)?;
            return match ty.kind() {
                "literal_type" | "union_type" => Ok(VariantParameter::Extend(ty.end_byte())),
                "predefined_type" if text(source, ty) == "string" => Ok(VariantParameter::Untyped),
                _ => Err(error(ty, "Extend the referenced variant type separately")),
            };
        }
    }
    Err(error(
        param,
        format!("Can't locate `{name}` in the inline props type"),
    ))
}

pub(super) fn inputs<'t>(
    source: &'t str,
    root: Node<'t>,
    function: Node<'t>,
) -> Result<Inputs<'t>, String> {
    let mut inputs = Inputs::default();
    let Some(param) = parameter(function)? else {
        return Ok(inputs);
    };
    let pattern = field(param, "pattern")?;
    let mut types = Types::new(source, root);
    let fields = types.fields(param)?;
    for prop in children(pattern) {
        let (name, default_node) = match prop.kind() {
            "shorthand_property_identifier_pattern" => (prop, None),
            "object_assignment_pattern" => (field(prop, "left")?, Some(field(prop, "right")?)),
            _ => {
                return Err(error(
                    prop,
                    "List props by name; rest props, aliases and nested patterns are unsupported",
                ));
            }
        };
        let name = text(source, name);
        if !identifier(name) || inputs.kind(name).is_some() || name.len() > 128 {
            return Err(error(prop, "Use a unique, simple identifier for each prop"));
        }
        if inputs.props.len() >= 64 {
            return Err(error(
                prop,
                "Too many props; split components with more than 64 props",
            ));
        }
        let mut kind = if name == "children" {
            Kind::Slot
        } else if let Some(ty) = fields.get(name) {
            types.kind(*ty)?
        } else {
            Kind::Auto
        };
        let mut default = None;
        if let Some(value) = default_node {
            if kind == Kind::Slot {
                inputs.fallbacks.insert(name.to_owned(), value);
            } else {
                let value = literal(source, value)?;
                if !fields.contains_key(name) {
                    kind = match value {
                        Value::Bool(_) => Kind::Bool,
                        Value::Number(_) => Kind::Number,
                        Value::Text(_) => Kind::Text,
                        Value::Null => Kind::Auto,
                    };
                }
                if !matches!(value, Value::Null)
                    && !match &kind {
                        Kind::Text => matches!(value, Value::Text(_)),
                        Kind::Number => matches!(value, Value::Number(_)),
                        Kind::Bool => matches!(value, Value::Bool(_)),
                        Kind::Options(options) => options.contains(&value),
                        Kind::Auto | Kind::Slot => true,
                    }
                {
                    return Err(error(
                        prop,
                        format!("Default does not match the declared type of {name}"),
                    ));
                }
                default = Some(value);
            }
        }
        inputs.props.push(Prop {
            name: name.into(),
            kind,
            default,
        });
    }
    Ok(inputs)
}
