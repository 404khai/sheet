//! The public MCP boundary. `tools.json` owns the flat schemas and each
//! group's operation membership. The native handlers never see the `op` key.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::tools::{Company, Ctx, Out, ToolError, refuse_draft};
use crate::{Shared, TOOLS_JSON};

#[derive(Deserialize)]
struct ToolSpec {
    name: String,
    description: String,
    #[serde(rename = "inputSchema")]
    input_schema: Value,
    #[serde(default)]
    operations: Vec<OperationSpec>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

#[derive(Deserialize)]
struct OperationSpec {
    op: String,
    #[serde(default)]
    required: Vec<String>,
    #[serde(default)]
    optional: Vec<String>,
    note: Option<String>,
}

impl OperationSpec {
    fn accepts(&self, key: &str) -> bool {
        self.required.iter().chain(&self.optional).any(|field| field == key)
    }

    fn signature(&self) -> String {
        let fields = self.required.iter().cloned()
            .chain(self.optional.iter().map(|field| format!("{field}?")))
            .collect::<Vec<_>>().join(",");
        format!("{}({fields})", self.op)
    }
}

struct Operation {
    tool: String,
    spec: OperationSpec,
    read_only: bool,
}

impl Operation {
    fn route_hint(&self) -> String {
        if self.tool == self.spec.op {
            format!("Call standalone `{}` without `op`.", self.tool)
        } else {
            format!("Call `{}` with `op: \"{}\"`.", self.tool, self.spec.op)
        }
    }
}

struct Catalog {
    listed: Value,
    operations: BTreeMap<String, Operation>,
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    let specs: Vec<ToolSpec> = serde_json::from_str(TOOLS_JSON).expect("MCP tool catalog");
    let mut operations = BTreeMap::new();
    let mut names = BTreeSet::new();
    let listed = specs.into_iter().map(|spec| {
        let ToolSpec { name, mut description, mut input_schema, operations: mut ops, mut other } = spec;
        assert!(names.insert(name.clone()), "duplicate MCP tool {name}");
        assert_eq!(input_schema["type"], "object", "MCP schema for {name}");
        let properties = input_schema["properties"].as_object().expect("MCP properties");
        let grouped = !ops.is_empty();
        let read_only = other.get("annotations").is_some_and(|a| a["readOnlyHint"] == true);
        assert_eq!(grouped, properties.contains_key("op"), "MCP router field for {name}");
        if grouped {
            for op in &ops {
                let _ = write!(description, "\n{}", op.signature());
                if let Some(note) = &op.note {
                    let _ = write!(description, ": {note}");
                }
            }
        } else {
            let required = input_schema["required"].as_array().into_iter().flatten()
                .map(|field| field.as_str().expect("MCP required field name").to_owned())
                .collect::<Vec<_>>();
            let optional = properties.keys().filter(|key| !required.contains(key)).cloned().collect();
            ops.push(OperationSpec { op: name.clone(), required, optional, note: None });
        }
        let mut used = BTreeSet::new();
        for op in &ops {
            let mut seen = BTreeSet::new();
            for field in op.required.iter().chain(&op.optional) {
                assert!(field != "op" && properties.contains_key(field), "unknown field {field} in {}", op.op);
                assert!(seen.insert(field), "duplicate field {field} in {}", op.op);
                used.insert(field);
            }
        }
        assert_eq!(used.len() + if grouped { 1 } else { 0 }, properties.len(), "unused MCP properties for {name}");
        if grouped {
            input_schema["properties"]["op"]["enum"] = json!(ops.iter().map(|op| &op.op).collect::<Vec<_>>());
        }
        for op in ops {
            let key = op.op.clone();
            assert!(operations.insert(key.clone(), Operation { tool: name.clone(), spec: op, read_only }).is_none(),
                "duplicate MCP operation {key}");
        }
        other.insert("name".into(), json!(name));
        other.insert("description".into(), json!(description));
        other.insert("inputSchema".into(), input_schema);
        Value::Object(other)
    }).collect();
    for (op, route) in &operations {
        assert!(op == &route.tool || !names.contains(op), "MCP operation shadows tool {op}");
    }
    Catalog { listed: Value::Array(listed), operations }
});

pub(super) fn listed() -> &'static Value {
    &CATALOG.listed
}

pub(super) fn is_read_only(op: &str) -> bool {
    CATALOG.operations.get(op).is_some_and(|entry| entry.read_only)
}

pub(super) fn accepts_field(op: &str, key: &str) -> bool {
    CATALOG.operations.get(op).is_some_and(|entry| entry.spec.accepts(key))
}

fn route<'a>(name: &str, input: &'a Value) -> Result<(&'static str, Cow<'a, Value>), ToolError> {
    let Some(tool) = listed().as_array().expect("MCP tools").iter().find(|t| t["name"] == name) else {
        let hint = CATALOG.operations.get(name).map_or_else(
            || "See tools/list for advertised names and signatures.".to_owned(), Operation::route_hint,
        );
        return Err(ToolError(format!("No MCP tool called `{name}`. {hint} Nothing was changed.")));
    };
    refuse_draft(input)?;
    let args = input.as_object().ok_or_else(|| ToolError(format!(
        "Pass an arguments object to `{name}` with fields at the top level. Nothing was changed."
    )))?;
    let standalone = CATALOG.operations.get(name);
    let op = args.get("op").and_then(Value::as_str);
    let entry = if let Some(entry) = standalone {
        if args.contains_key("op") {
            let hint = op.and_then(|op| CATALOG.operations.get(op)).unwrap_or(entry).route_hint();
            return Err(ToolError(format!("`{name}` is standalone. {hint} Nothing was changed.")));
        }
        entry
    } else if let Some(entry) = op.and_then(|op| CATALOG.operations.get(op)) {
        if entry.tool != name {
            return Err(ToolError(format!("`{name}` does not offer `op: \"{}\"`. {} Nothing was changed.", entry.spec.op, entry.route_hint())));
        }
        entry
    } else {
        let choices = tool["inputSchema"]["properties"]["op"]["enum"].as_array().expect("group operations");
        let choices = choices.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        return Err(ToolError(format!("Choose `op` for `{name}`: {choices}. Nothing was changed.")));
    };
    let spec = &entry.spec;
    if args.contains_key("args") {
        return Err(ToolError(format!("Pass `{}` fields at the top level, not in `args`. Expected: {}. Nothing was changed.", spec.op, spec.signature())));
    }
    if let Some(key) = args.keys().find(|key| !matches!(key.as_str(), "op" | "draftId") && !spec.accepts(key)) {
        return Err(ToolError(format!("`{name}` does not accept `{key}` for `{}`. Allowed: {}. Nothing was changed.", spec.op, spec.signature())));
    }
    if let Some(key) = spec.required.iter().find(|key| !args.contains_key(*key)) {
        return Err(ToolError(format!("`{key}` is required for `{name}`. Expected: {}. Nothing was changed.", spec.signature())));
    }
    // Standalone calls such as writeHtml and uploadAsset can carry megabytes.
    // Borrow the validated payload when there are no routing fields to strip.
    let mut routed = Cow::Borrowed(input);
    if args.contains_key("op") || args.contains_key("draftId") {
        let mut fields = args.clone();
        fields.remove("op");
        // Null means no draft and must not affect retry identity.
        fields.remove("draftId");
        routed = Cow::Owned(Value::Object(fields));
    }
    Ok((&spec.op, routed))
}

pub(super) fn call(shared: &Shared, ctx: &Ctx<'_>, name: &str, args: &Value) -> (Out, Option<Company>) {
    match route(name, args) {
        Ok(("listDesigns", args)) => match (args.get("name"), args.get("compact")) {
            (Some(Value::String(name)), None | Some(Value::Bool(false))) => shared.call_named_design(ctx, name),
            (None | Some(Value::String(_)), _) => shared.call_tool(ctx, "listDesigns", &args),
            _ => (Err(ToolError("Pass an exact design `name` as a string, or omit it to list all designs.".into())), None),
        },
        Ok((op, args)) => shared.call_tool(ctx, op, &args),
        Err(error) => (Err(error), None),
    }
}
