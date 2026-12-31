use crate::{Event, FileEdit, Models, Permission, Tool};
use serde_json::{Value, json};
use sheet_setup::Endpoint;

pub(super) fn server(name: &str, endpoint: &Endpoint, identity: &str, http: bool) -> Vec<Value> {
    match endpoint {
        Endpoint::Stdio { command, database } => vec![json!({
            "name":name, "command":command, "args":["--stdio",format!("--client={identity}"),format!("--database={database}")], "env":[]
        })],
        Endpoint::Http(url) if http => {
            vec![
                json!({"type":"http","name":name,"url":format!("{url}?client={identity}"),"headers":[]}),
            ]
        }
        // This provider can still use its own configured HTTP server. The
        // chooser requires a matching Sheet config before launching it.
        Endpoint::Http(_) => vec![],
    }
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn string(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

pub(super) fn models(result: &Value) -> Option<Models> {
    if let Some(model) =
        items(&result["configOptions"]).find(|c| c["category"] == "model" || c["id"] == "model")
    {
        let mut choices = Vec::new();
        let mut add = |item: &Value| {
            if let (Some(value), Some(name)) = (string(&item["value"]), string(&item["name"])) {
                choices.push((value, name));
            }
        };
        for group in items(&model["options"]) {
            if group["options"].is_array() {
                items(&group["options"]).for_each(&mut add);
            } else {
                add(group);
            }
        }
        if !choices.is_empty() {
            return Some(Models {
                config: Some(string(&model["id"])?),
                current: string(&model["currentValue"])?,
                choices,
            });
        }
    }
    let model = &result["models"];
    let choices = items(&model["availableModels"])
        .filter_map(|v| Some((string(&v["modelId"])?, string(&v["name"])?)))
        .collect();
    Some(Models {
        config: None,
        current: string(&model["currentModelId"])?,
        choices,
    })
}

pub(super) fn permission(id: Value, params: &Value) -> Permission {
    let tool = &params["toolCall"];
    let options = items(&params["options"])
        .filter_map(|o| Some((string(&o["optionId"])?, string(&o["name"])?)))
        .collect();
    let detail = match &tool["rawInput"] {
        Value::Null => String::new(),
        v => serde_json::to_string_pretty(v).unwrap_or_default(),
    };
    Permission {
        id,
        title: string(&tool["title"]).unwrap_or_default(),
        detail,
        options,
    }
}

pub(super) fn update(v: &Value) -> Option<Event> {
    match v["sessionUpdate"].as_str()? {
        "agent_message_chunk" => Some(Event::Text(string(&v["content"]["text"])?)),
        "config_option_update" => models(v).map(Event::Models),
        "tool_call" | "tool_call_update" => {
            let files = items(&v["content"])
                .filter(|v| v["type"] == "diff")
                .filter_map(|d| {
                    Some(FileEdit {
                        path: string(&d["path"])?,
                        before: string(&d["oldText"]).unwrap_or_default(),
                        after: string(&d["newText"])?,
                    })
                })
                .collect();
            Some(Event::Tool(Tool {
                id: string(&v["toolCallId"])?,
                title: string(&v["title"]),
                status: string(&v["status"]),
                files,
            }))
        }
        _ => None,
    }
}
