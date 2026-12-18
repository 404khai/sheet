use std::collections::BTreeMap;

use serde_json::{Value, json};
use sheet_model::{Transaction, text_range::TextRange};

use crate::tools::{Call, Out, ToolError, str_arg};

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
            if let Some(color) = style.get("color").filter(|v| v.starts_with("var(")) {
                let vars = doc.variables().into_iter().map(|(name, value)| (format!("--{name}"), value.into())).collect();
                if sheet_css::cascade::substitute(color, &vars, 0).and_then(|v| sheet_css::color::parse_color(&v)).is_none() {
                    return Err(ToolError("Choose an existing colour variable from listVariables.".into()));
                }
            }
            let plan = doc.plan_text_range(node, TextRange::Graphemes(start..end), &style)?;
            Ok((Transaction::new("Format selected text", plan.operations), json!({
                "nodeId": node, "runIds": plan.run_ids, "start": start, "end": end,
            })))
        })
    }
}

#[cfg(test)]
mod tests;
