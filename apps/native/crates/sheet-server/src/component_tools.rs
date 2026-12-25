use serde_json::{Value, json};
use sheet_model::code::Lang;
use sheet_model::component_sync::{LinkUsage, Sync, digest};
use sheet_model::{Document, Operation, PropKind, Transaction, jsx::Import};

use crate::tools::{Call, Out, ToolError, load, str_arg};
use crate::canvas_tools::discovery::{flag, optional_id};

pub(crate) fn override_effects(tx: &Transaction, before: &Document, after: &Document, out: &mut Value) {
    let mut cleared = Vec::new();
    let mut masking = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for op in &tx.operations {
        let id = match op {
            Operation::InstanceSetProps { instance_id, .. } | Operation::InstanceSetOverride { instance_id, .. }
                | Operation::InstanceClearOverride { instance_id, .. } => instance_id,
            _ => continue,
        };
        if !seen.insert(id) { continue; }
        let Some(next) = after.instances.get(id) else { continue };
        if let Some(old) = before.instances.get(id) {
            cleared.extend(old.overrides.keys().filter(|node| !next.overrides.contains_key(*node)));
        }
        for binding in after.text_bindings(next).filter(|b| b.overridden) {
            masking.push(json!({"instanceId":id, "nodeId":binding.node_id, "prop":binding.prop}));
        }
    }
    if !cleared.is_empty() { out["clearedOverrideIds"] = json!(cleared); }
    if !masking.is_empty() { out["maskingOverrides"] = Value::Array(masking); }
}

fn confirmed(args: &Value) -> Result<(), ToolError> {
    if args["confirmed"] != true {
        return Err(ToolError("Get the person's approval first, then pass confirmed: true. Nothing changed.".into()));
    }
    Ok(())
}

impl Call<'_> {
    pub(crate) fn component_tool(&self, name: &str, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design)?;
        if name == "getComponent" {
            let include_code = args.get("includeCode").is_none() || flag(args, "includeCode")?;
            let selected = optional_id(args, "instanceId")?.map(|id| {
                doc.instances.get(id).ok_or_else(|| ToolError(format!("Instance `{id}` is missing. Use getSelection to check its ID.")))
            }).transpose()?;
            let id = optional_id(args, "componentId")?.or_else(|| selected.map(|i| i.component_id.as_str())).ok_or("Supply componentId or instanceId.")?;
            let component = doc.components.get(id).ok_or("Read listComponents for the current component IDs.")?;
            if selected.is_some_and(|i| i.component_id != id) {
                return Err(ToolError("The selected instance belongs to another component.".into()));
            }
            let fingerprint = doc.component_fingerprint(component)?;
            let instance = if let Some(i) = selected {
                let slots = component.props.iter().filter_map(|p| match &p.kind {
                    PropKind::Slot { target } => Some((&p.name, i.bindings.iter().find(|(_, t)| *t == target).map(|(l, _)| l))),
                    _ => None,
                }).collect::<std::collections::BTreeMap<_, _>>();
                json!({ "id": i.id, "rootId": i.root_id, "parentInstanceId":doc.parent_instance(i).map(|p| &p.id), "props": doc.effective_props(i)?, "overrides": i.overrides,
                    "slots": slots, "source": i.source, "bindings": i.bindings,
                    "textBindings":doc.text_bindings(i).collect::<Vec<_>>() })
            } else { Value::Null };
            let uses: Vec<_> = doc.instances.values().filter(|i| i.component_id == id && doc.template_owner(&i.root_id).is_none())
                .map(|i| json!({"id":i.id, "rootId":i.root_id, "linked": i.source.is_some()})).collect();
            let mut result = json!({
                "revision":revision, "componentId":id, "name":component.name, "props":component.props, "source":component.source(),
                "localChanges":component.source().is_some_and(|s| s.baseline != fingerprint), "baseline":fingerprint,
                "templateRootId":component.template_root_ids.first(), "uses":uses, "instance":instance,
                "stylesheetId":component.stylesheet_id,
            });
            if include_code {
                let code = match args.get("format").and_then(Value::as_str).unwrap_or("tsx") {
                    "tsx" => doc.component_jsx(id, Lang::Tsx)?,
                    "effect-ui" => doc.component_effect_ui(id)?,
                    other => {
                        return Err(ToolError(format!(
                            "`format` must be tsx or effect-ui, not \"{other}\"."
                        )));
                    }
                };
                result["code"] = json!(code);
            }
            return Ok(result);
        }
        if name != "previewComponentSync" && args["expectedRevision"].as_i64() != Some(revision) {
            return Err(ToolError(format!("Pass the current Sheet expectedRevision ({revision}). Nothing was changed; read the component again.")));
        }
        let mut response = json!({});
        let (label, ops) = match name {
            "importComponent" => {
                let input: Import = serde_json::from_value(args.clone())?;
                if input.reviewed_baseline.is_some() { confirmed(args)? }
                let plan = doc.import_component(&input)?;
                response["componentId"] = json!(plan.component_id);
                response["sourceRevision"] = json!(plan.source_revision);
                ("Import code component", plan.operations)
            }
            "linkComponentUsage" => {
                let id = str_arg(args, "instanceId")?;
                if args["unlink"] == true {
                    confirmed(args)?;
                    ("Unlink component usage", vec![Operation::InstanceSetSource { instance_id: id.into(), source: None }])
                } else {
                    let input: LinkUsage = serde_json::from_value(args.clone())?;
                    response["sourceRevision"] = json!(digest(&input.code));
                    ("Link component usage", doc.link_usage(&input)?)
                }
            }
            "resetInstance" => {
                let preview = flag(args, "dryRun")?;
                if !preview { confirmed(args)?; }
                let id = str_arg(args, "instanceId")?;
                let slot = optional_id(args, "slot")?;
                let tx = doc.plan_reset(id, slot)?;
                if preview {
                    return Ok(json!({"applied":false,"dryRun":true,"revision":revision,"changes":doc.review_reset(&tx)?}));
                }
                (if slot.is_some() { "Reset slot" } else { "Reset instance" }, tx.operations)
            }
            "previewComponentSync" | "confirmComponentSync" => {
                let request: Sync = serde_json::from_value(args.clone())?;
                let preview = doc.preview_component_sync(&request)?;
                let token = digest(&serde_json::to_string(&(design, revision, &request, &preview))?);
                if name == "previewComponentSync" {
                    let mut result = serde_json::to_value(&preview)?;
                    result["revision"] = json!(revision);
                    result["previewId"] = json!(token);
                    result["applied"] = json!(false);
                    result["nextStep"] = json!("Review the edits and check that slot components are already imported. After approval, verify each file's SHA-256 baseRevision, apply edits in listed order to the original UTF-8 bytes, run project checks, then confirmComponentSync with the original inputs and appliedFiles. Sheet does not write your repo.");
                    return Ok(result);
                }
                confirmed(args)?;
                if str_arg(args, "previewId")? != token {
                    return Err(ToolError("The preview no longer matches the inputs. Run previewComponentSync again.".into()));
                }
                let files = serde_json::from_value(args["appliedFiles"].clone())?;
                ("Confirm component sync", preview.confirm(&files)?)
            }
            _ => return Err(ToolError(format!("Unknown component tool {name}."))),
        };
        let applied = !ops.is_empty();
        let (revision, changed) = if applied {
            self.apply_ops(design, revision, label, ops)?
        } else {
            (revision, Vec::new())
        };
        response["revision"] = json!(revision);
        response["applied"] = json!(applied);
        response["changedNodeIds"] = json!(changed);
        Ok(response)
    }
}
