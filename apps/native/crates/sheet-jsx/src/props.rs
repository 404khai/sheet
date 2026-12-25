use std::collections::BTreeMap;

use tree_sitter::Node;

use crate::expr::{attribute_prop, identifier};
use crate::syntax::{
    children, declarations, error, field, first, function, literal, text, tree, validate,
};
use crate::{Kind, Parameters, Prop, Value, VariantParameter};

#[derive(Default)]
pub(super) struct Inputs<'t> {
    pub props: Vec<Prop>,
    /// The local name each prop is read through, which differs for `'aria-label': ariaLabel`.
    pub locals: BTreeMap<&'t str, usize>,
    pub fallbacks: BTreeMap<String, Node<'t>>,
    /// Effect UI view helper parameter name (e.g. `h` in `(h: Html.H<M>, props) => ...`).
    pub helper: Option<&'t str>,
}

impl Inputs<'_> {
    /// The prop a local name in the function body reads.
    pub fn local(&self, name: &str) -> Option<&Prop> {
        self.locals.get(name).map(|&i| &self.props[i])
    }
}

/// A prop's name as declared: `title`, or `aria-label` from a quoted key.
fn key_name(source: &str, key: Node<'_>) -> Result<String, String> {
    match key.kind() {
        "property_identifier" => Ok(text(source, key).to_owned()),
        "string" => match literal(source, key)? {
            Value::Text(name) => Ok(name),
            _ => Err(error(key, "Name the prop with a plain string")),
        },
        _ => Err(error(key, "Name the prop with an identifier or a quoted string")),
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
                "generic_type"
                    if node
                        .child_by_field_name("name")
                        .is_some_and(|n| self.local.contains_key(text(self.source, n))) =>
                {
                    let name = field(node, "name")?;
                    let declaration = self.local[text(self.source, name)];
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

    fn fields(&mut self, param: Node<'t>) -> Result<BTreeMap<String, Node<'t>>, String> {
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
                let Ok(name) = key_name(self.source, field(property, "name")?) else { continue };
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
                        "undefined" | "null" => continue,
                        "string" => Kind::Text,
                        "number" => Kind::Number,
                        "boolean" => Kind::Bool,
                        "ReactNode" | "React.ReactNode" | "ReactElement" | "React.ReactElement"
                        | "JSX.Element" => Kind::Slot,
                        _ if node.kind() == "generic_type"
                            && node.child_by_field_name("name").is_some_and(|n| {
                                matches!(
                                    text(self.source, n),
                                    "View.Input"
                                        | "View.Children"
                                        | "View.Content"
                                        | "View.Node"
                                        | "Input"
                                        | "Children"
                                        | "Content"
                                )
                            }) =>
                        {
                            Kind::Slot
                        }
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

pub(super) fn is_effect_helper<'t>(source: &'t str, param: Node<'t>) -> Option<&'t str> {
    let pattern = param.child_by_field_name("pattern")?;
    if pattern.kind() != "identifier" || param.child_by_field_name("value").is_some() {
        return None;
    }
    let name = text(source, pattern);
    let ty = param.child_by_field_name("type");
    let typed_helper = ty.is_some_and(|t| {
        let raw = text(source, t);
        raw.contains("Html.H") || raw.contains("View.Helper") || raw.contains("View.WithTags")
    });
    if typed_helper || (ty.is_none() && name == "h") {
        Some(name)
    } else {
        None
    }
}

fn is_empty_object_default(param: Node<'_>) -> bool {
    let Some(val) = param.child_by_field_name("value") else {
        return true;
    };
    val.kind() == "object" && children(val).next().is_none()
}

fn parameter<'t>(source: &'t str, function: Node<'t>) -> Result<(Option<&'t str>, Option<Node<'t>>), String> {
    let invalid = || {
        error(
            function,
            "Destructure the component's props in one parameter, e.g. ({ title }: Props)",
        )
    };
    let params = function
        .child_by_field_name("parameters")
        .ok_or_else(invalid)?;
    let list: Vec<_> = children(params).collect();
    match list.as_slice() {
        [] => Ok((None, None)),
        [only] => {
            if let Some(helper) = is_effect_helper(source, *only) {
                return Ok((Some(helper), None));
            }
            let pattern = field(*only, "pattern")?;
            if pattern.kind() != "object_pattern" || only.child_by_field_name("value").is_some() {
                return Err(invalid());
            }
            Ok((None, Some(*only)))
        }
        [first_p, second_p] => {
            let Some(helper) = is_effect_helper(source, *first_p) else {
                return Err(invalid());
            };
            let pattern = field(*second_p, "pattern")?;
            if pattern.kind() == "object_pattern" && is_empty_object_default(*second_p) {
                Ok((Some(helper), Some(*second_p)))
            } else if pattern.kind() == "identifier" {
                // `Html.component`'s `view: (h, _model) => ...`
                Ok((Some(helper), None))
            } else {
                Err(invalid())
            }
        }
        [first_p, second_p, third_p] => {
            let Some(helper) = is_effect_helper(source, *first_p) else {
                return Err(invalid());
            };
            if field(*second_p, "pattern")?.kind() != "identifier" {
                return Err(invalid());
            }
            let pattern = field(*third_p, "pattern")?;
            if pattern.kind() != "object_pattern" || !is_empty_object_default(*third_p) {
                return Err(invalid());
            }
            Ok((Some(helper), Some(*third_p)))
        }
        _ => Err(invalid()),
    }
}

/// Refuse named props types: changing a shared type is not a local function edit.
pub fn parameters(source: &str, symbol: &str) -> Result<Parameters, String> {
    let tree = tree(source)?;
    let node = function(source, tree.root_node(), symbol)?.node;
    let (_, param) = parameter(source, node)?;
    let param = param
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

pub fn variant_parameter(
    source: &str,
    symbol: &str,
    name: &str,
    existing: bool,
) -> Result<VariantParameter, String> {
    let tree = tree(source)?;
    let node = function(source, tree.root_node(), symbol)?.node;
    let (helper, param) = parameter(source, node)?;
    let Some(param) = param else {
        if helper.is_some() {
            return Err(error(
                node,
                "Supply a proposedDefinition to add a variant to a 0-prop Effect UI component",
            ));
        }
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
        if property.kind() == "property_signature"
            && key_name(source, field(property, "name")?).is_ok_and(|key| key == name)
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

/// Each prop's local name in `symbol`'s parameter: `aria-label` → `ariaLabel` for
/// `'aria-label': ariaLabel`, and the prop's own name when it isn't renamed.
pub fn locals(source: &str, symbol: &str) -> Result<BTreeMap<String, String>, String> {
    let tree = tree(source)?;
    let root = tree.root_node();
    let inputs = inputs(source, root, function(source, root, symbol)?.node)?;
    Ok(inputs.locals.iter().map(|(local, &i)| (inputs.props[i].name.clone(), (*local).to_owned())).collect())
}

pub(super) fn inputs<'t>(
    source: &'t str,
    root: Node<'t>,
    function: Node<'t>,
) -> Result<Inputs<'t>, String> {
    let mut inputs = Inputs::default();
    let (helper, param) = parameter(source, function)?;
    inputs.helper = helper;
    let Some(param) = param else {
        return Ok(inputs);
    };
    let pattern = field(param, "pattern")?;
    let mut types = Types::new(source, root);
    let fields = types.fields(param)?;
    for prop in children(pattern) {
        let (name, local, default_node) = match prop.kind() {
            "shorthand_property_identifier_pattern" => (text(source, prop).to_owned(), prop, None),
            "object_assignment_pattern" => {
                let left = field(prop, "left")?;
                (text(source, left).to_owned(), left, Some(field(prop, "right")?))
            }
            "pair_pattern" => {
                let name = key_name(source, field(prop, "key")?)?;
                let value = field(prop, "value")?;
                match value.kind() {
                    "identifier" => (name, value, None),
                    "assignment_pattern" if field(value, "left")?.kind() == "identifier" => {
                        (name, field(value, "left")?, Some(field(value, "right")?))
                    }
                    _ => {
                        return Err(error(
                            value,
                            "Rename a prop to one local name, e.g. 'aria-label': ariaLabel",
                        ));
                    }
                }
            }
            _ => {
                return Err(error(
                    prop,
                    "List props by name or rename them, e.g. 'aria-label': ariaLabel; rest props and nested patterns are unsupported",
                ));
            }
        };
        let local = text(source, local);
        let name = name.as_str();
        if !(identifier(name) || attribute_prop(name))
            || inputs.props.iter().any(|p| p.name == name)
            || name.len() > 128
        {
            return Err(error(
                prop,
                "Use a unique identifier, or an aria-* or data-* name, for each prop",
            ));
        }
        if !identifier(local) || inputs.locals.contains_key(local) {
            return Err(error(prop, "Use a unique, simple identifier for each prop's local name"));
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
        inputs.locals.insert(local, inputs.props.len());
        inputs.props.push(Prop {
            name: name.into(),
            kind,
            default,
        });
    }
    Ok(inputs)
}
