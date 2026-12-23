use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};
use sheet_model::{Document, Transaction, text_range::{TextRange, TextRangePlan}};

use crate::tools::{Call, Out, ToolError, design_images, str_arg};

impl Call<'_> {
    pub(crate) fn style_text_range(&self, args: &Value) -> Out {
        if let Some(key) = args.as_object().and_then(|args| args.keys().find(|key| !matches!(key.as_str(),
            "designId" | "draftId" | "nodeId" | "start" | "end" | "color" | "fontWeight" | "expectedRevision" | "idempotencyKey"
        ))) {
            return Err(ToolError(format!("`styleTextRange` does not accept `{key}`. Only color and fontWeight can be changed.")));
        }
        let node = str_arg(args, "nodeId")?;
        str_arg(args, "idempotencyKey")?;
        if args["expectedRevision"].as_i64().is_none() {
            return Err(ToolError("Pass the expectedRevision of the text you read. Nothing was changed.".into()));
        }
        let index = |name: &str| args[name].as_u64().and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| ToolError(format!("Pass `{name}` as a non-negative grapheme index.")));
        let (start, end) = (index("start")?, index("end")?);
        let mut style = BTreeMap::new();
        if args.get("fontWeight").is_some() {
            let weight = args["fontWeight"].as_u64().filter(|n| (1..=1000).contains(n))
                .ok_or_else(|| ToolError("Pass fontWeight as an integer from 1 to 1000.".into()))?;
            style.insert("font-weight".to_owned(), weight.to_string());
        }
        if args.get("color").is_some() {
            style.insert("color".to_owned(), str_arg(args, "color")?.to_owned());
        }
        if style.is_empty() {
            return Err(ToolError("Pass color, fontWeight, or both to style the selection.".into()));
        }
        self.edit(args, ("styleTextRange", node, start, end, &style), |doc| {
            let plan = doc.plan_text_range(node, TextRange::Graphemes(start..end), &style)?;
            if style.get("color").is_some_and(|v| v.starts_with("var(")) && !token_applies(self.db, doc, &plan)? {
                return Err(ToolError("Choose a colour variable defined for this text (listVariables), or a variable its ancestors set.".into()));
            }
            Ok((Transaction::new("Format selected text", plan.operations), json!({
                "nodeId": node, "runIds": plan.run_ids, "start": start, "end": end,
            })))
        })
    }
}

/// Whether the planned runs resolve their `color` through the cascade, not just the
/// document's variable list: a token set only on another layer does not reach them.
fn token_applies(db: &sheet_db::Db, doc: &Document, plan: &TextRangePlan) -> Result<bool, ToolError> {
    let after = std::sync::Arc::new(doc.apply(&Transaction::new("Format selected text", plan.operations.clone()))?.document);
    let mut pages = BTreeMap::<_, HashSet<String>>::new();
    for id in &plan.run_ids {
        pages.entry(sheet_render::page_of(&after, id)).or_default().insert(id.clone());
    }
    let has_container_queries = after.stylesheets.values()
        .flat_map(|s| s.rules.values())
        .any(|r| r.conditions.iter().any(|c| matches!(c, sheet_model::Condition::Container { .. })));
    let images = has_container_queries.then(|| design_images(db, &after));
    for (page, ids) in pages {
        let env = sheet_css::Env { viewport: sheet_render::page_box(&after, &page) };
        let containers = if let Some(images) = &images {
            let (styled, layout) = sheet_render::lay_out(&after, &page, images);
            styled.container_sizes(|id| layout.by_node.get(id).map(|&b| layout.boxes[b].content_size))
        } else {
            Default::default()
        };
        let styles = sheet_css::StyledTree::inspect(&after, &page, env, &ids, &containers, Default::default());
        for id in &ids {
            let resolved = match styles.get(id) {
                Some(style) => style.declared.get("color").cloned(),
                None => {
                    let color = after.element(id).and_then(|e| e.styles.get("color")).cloned().unwrap_or_default();
                    let vars = after.variables().into_iter().map(|(name, value)| (format!("--{name}"), value.into())).collect();
                    sheet_css::cascade::substitute(&color, &vars, 0).map(|v| v.into_owned())
                }
            };
            if resolved.and_then(|v| sheet_css::color::parse_color(&sheet_css::cascade::split_important(&v).0)).is_none() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
