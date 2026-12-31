use super::*;
use serde_json::json;

#[test]
fn config_options_win_over_legacy_models_and_preserve_grouped_ids() {
    let response = json!({"configOptions":[{"id":"engine","category":"model","currentValue":"b","options":[
        {"value":"a","name":"Small"},{"group":"B","options":[{"value":"b","name":"Large"}]}]}],
        "models":{"currentModelId":"old"}});
    let models = protocol::models(&response).expect("model selector");
    assert_eq!(
        models.choices,
        [("a".into(), "Small".into()), ("b".into(), "Large".into())]
    );
    assert_eq!(models.current, "b");
    assert_eq!(models.config.as_deref(), Some("engine"));
}

#[test]
fn stdio_pins_the_running_library_and_http_requires_capability() {
    let target = Endpoint::Stdio {
        command: "/bin/sheet-mcp".into(),
        database: "/path with spaces/library".into(),
    };
    assert_eq!(
        protocol::server("sheet", &target, "codex.chat_test", false)[0]["args"],
        json!([
            "--stdio",
            "--client=codex.chat_test",
            "--database=/path with spaces/library"
        ])
    );
    let target = Endpoint::Http("http://127.0.0.1:4100/mcp".into());
    assert!(protocol::server("sheet", &target, "codex.chat_test", false).is_empty());
    assert_eq!(
        protocol::server("sheet", &target, "codex.chat_test", true)[0]["type"],
        "http"
    );
}

#[cfg(unix)]
#[test]
fn real_pipes_route_one_session_and_round_trip_approval_model_and_cancel() {
    const SCRIPT: &str = r#"
read -r init
echo '{"id":1,"result":{"protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true},"promptCapabilities":{"image":true}}}}'
read -r new
echo '{"id":2,"result":{"sessionId":"abc","models":{"currentModelId":"a","availableModels":[{"modelId":"b","name":"B"}]}}}'
read -r model
case "$model" in *session/set_model*) ;; *) exit 1 ;; esac
echo '{"id":3,"result":{}}'
read -r prompt
echo '{"method":"session/update","params":{"sessionId":"other","update":{"sessionUpdate":"agent_message_chunk","content":{"text":"wrong"}}}}'
echo '{"id":"permit","method":"session/request_permission","params":{"sessionId":"abc","toolCall":{"title":"write"},"options":[{"optionId":"yes","name":"Allow once"}]}}'
read -r answer
case "$answer" in *permit*selected*yes*) ;; *) exit 2 ;; esac
echo '{"method":"session/update","params":{"sessionId":"abc","update":{"sessionUpdate":"agent_message_chunk","content":{"text":"hello"}}}}'
read -r stop
case "$stop" in *session/cancel*) ;; *) exit 3 ;; esac
echo '{"id":4,"result":{"stopReason":"cancelled"}}'
"#;
    let provider = Provider {
        agent: Agent::Codex,
        executable: "/bin/sh".into(),
        args: &["-c", SCRIPT],
    };
    let s = Session::start(
        provider,
        None,
        "sheet",
        Endpoint::Http("local".into()),
        "chat_test",
        None,
    )
    .expect("start");
    let next = || {
        s.events
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("event")
    };
    assert!(matches!(next(), Event::Models(_)));
    assert!(matches!(next(), Event::Ready { images: true, .. }));
    s.model("b".into());
    assert!(matches!(next(), Event::Configured(m) if m.current == "b"));
    s.prompt(vec![json!({"type":"text","text":"draw"})]);
    let Event::Permission(p) = next() else {
        panic!("permission")
    };
    s.answer(p.id, Some(p.options[0].id.clone()));
    assert!(matches!(next(), Event::Text(text) if text=="hello"));
    s.cancel();
    assert!(matches!(next(), Event::Finished(reason) if reason=="cancelled"));
}

/// Live smoke check. Only initializes a local session, never sends a prompt.
#[test]
#[ignore = "requires an installed, signed-in ACP provider and a running Sheet MCP endpoint"]
fn installed_agent_opens_a_real_session() {
    let name = std::env::var("SHEET_TEST_AGENT").expect("SHEET_TEST_AGENT");
    let endpoint = std::env::var("SHEET_TEST_MCP").expect("SHEET_TEST_MCP");
    let home = std::env::home_dir().expect("home");
    let provider = discover(&home)
        .into_iter()
        .find(|p| p.agent.id() == name)
        .expect("agent");
    let session = Session::start(
        provider,
        None,
        "sheet-dev",
        Endpoint::Http(endpoint),
        "chat_test",
        None,
    )
    .expect("process");
    loop {
        match session
            .events
            .recv_timeout(std::time::Duration::from_secs(65))
            .expect("event")
        {
            Event::Ready { images, .. } => {
                eprintln!("Session ready, image support = {images}");
                break;
            }
            Event::Models(m) => eprintln!("{} models", m.choices.len()),
            Event::Failed(error) => panic!("Session failed: {error}"),
            _ => {}
        }
    }
}

#[test]
fn effort_uses_the_providers_option_and_value_ids() {
    let v = json!({"configOptions":[{"id":"reasoning_effort","category":"thought_level",
        "currentValue":"xhigh","type":"select","options":[{"value":"low","name":"Low"},
        {"value":"xhigh","name":"Extra High"}]},{"id":"model","currentValue":"s",
        "options":[{"value":"s","name":"Sonnet"}]}]});
    let models = protocol::models(&v).expect("options");
    let effort = models.effort.expect("reasoning");
    assert_eq!(effort.id, "reasoning_effort");
    assert_eq!(effort.current, "xhigh");
    assert_eq!(effort.choices[1].1, "Extra High");
}
