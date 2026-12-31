use crate::{Effort, Event, FileEdit, Models, Permission, Tool};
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
        // Never silently fall back to an unscoped, external connection.
        Endpoint::Http(_) => vec![],
    }
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn string(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

fn choices(option: &Value) -> Vec<(String, String)> {
    let mut choices = Vec::new();
    let mut add = |item: &Value| {
        if let (Some(value), Some(name)) = (string(&item["value"]), string(&item["name"])) {
            choices.push((value, name));
        }
    };
    for group in items(&option["options"]) {
        if group["options"].is_array() {
            items(&group["options"]).for_each(&mut add);
        } else {
            add(group);
        }
    }
    choices
}

pub(super) fn models(result: &Value) -> Option<Models> {
    let options = &result["configOptions"];
    let effort = items(options).find_map(|opt| {
        let id = string(&opt["id"])?;
        let key = id.to_ascii_lowercase().replace(['-', '_'], "");
        if opt["category"] != "thought_level"
            && !matches!(
                key.as_str(),
                "reasoningeffort"
                    | "effort"
                    | "thoughtlevel"
                    | "thinkinglevel"
                    | "reasoning"
                    | "thinking"
                    | "modelreasoningeffort"
            )
        {
            return None;
        }
        let current = string(&opt["currentValue"])?;
        let choices = choices(opt);
        (!choices.is_empty()).then_some(Effort {
            id,
            current,
            choices,
        })
    });
    if let Some(model) = items(options).find(|c| c["category"] == "model" || c["id"] == "model") {
        let choices = choices(model);
        if !choices.is_empty() {
            return Some(Models {
                config: Some(string(&model["id"])?),
                current: string(&model["currentValue"])?,
                choices,
                effort,
            });
        }
    }
    let model = &result["models"];
    if model.is_null() && effort.is_none() {
        return None;
    }
    let choices = items(&model["availableModels"])
        .filter_map(|v| Some((string(&v["modelId"])?, string(&v["name"])?)))
        .collect();
    Some(Models {
        config: None,
        current: string(&model["currentModelId"]).unwrap_or_default(),
        choices,
        effort,
    })
}

pub(super) fn permission(id: Value, params: &Value) -> Permission {
    let tool = &params["toolCall"];
    let options = items(&params["options"])
        .filter_map(|o| {
            Some(crate::PermissionOption {
                id: string(&o["optionId"])?,
                name: string(&o["name"])?,
                kind: string(&o["kind"]).unwrap_or_default(),
            })
        })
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
