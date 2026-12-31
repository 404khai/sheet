use std::io::{Read, Write};
use std::net::TcpStream;

use serde_json::{Value, json};

mod projects;

#[test]
fn incremental_geometry_matches_a_cold_read_and_falls_back_when_frames_interact() {
    use crate::canvas_layout::{Boxes, PageCache};
    use sheet_model::{Node, Operation, Transaction, html::Target, ops::NodePatch};

    for (css, independent) in [
        ("", true),
        ("<style>main:first-child { width:90px }</style>", false),
        ("<style>main { container-type:inline-size } @container (min-width:20px) { p { height:30px } }</style>", false),
    ] {
        let db = sheet_db::Db::in_memory().expect("db");
        let id = db.create("Multiple frames").expect("design").id;
        let blank = db.get(&id).expect("read design").document;
        let body = "<main style='width:140px'><p>Short</p><div style='height:40px'>Details</div></main>".repeat(3);
        let plan = blank.import_html(&format!("{css}{body}"), Target::Append { parent: None }).expect("import");
        let middle = plan.roots[1].clone();
        db.apply(&id, 0, &Transaction::new("Import", plan.operations), "agent").expect("write");
        let (_, doc) = db.current_design(&id).expect("read");
        let index = doc.index();
        let children = index.children(&middle);
        let paragraph = &children[0];
        let text = &index.children(paragraph)[0];
        assert!(matches!(doc.nodes.get(text), Some(Node::Text(_))));
        let pages = PageCache::default();
        let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
        let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &pages };
        let initial = Boxes::new(&doc, &db, &pages).page(&None).clone();
        let patch = |id: &str, key: &str, value: &str| Operation::NodePatch {
            id: id.to_owned(),
            patch: NodePatch::Element { tag: None, attributes: Default::default(), styles: [(key.to_owned(), Some(value.to_owned()))].into() },
        };
        let mut revision = 1;
        for (ops, eligible) in [
            (vec![Operation::NodePatch { id: text.clone(), patch: NodePatch::Text { text: "Long enough to wrap ".repeat(10) } }], independent),
            (vec![patch(paragraph, "display", "none")], independent),
            (vec![patch(&middle, "width", "180px"), patch(&plan.roots[2], "top", "88px")], false),
            (vec![patch(&middle, "position", "static")], false),
        ] {
            ctx.apply_ops(&id, revision, "Patch", ops).unwrap_or_else(|e| panic!("{}", e.0));
            revision += 1;
            let (_, updated) = db.current_design(&id).expect("updated");
            let live = Boxes::new(&updated, &db, &pages).page(&None).clone();
            let fresh = Boxes::new(&updated, &db, &PageCache::default()).page(&None).clone();
            assert_eq!(live.patched, eligible, "revision {revision} with {css}");
            assert_eq!(live.sizes, fresh.sizes);
            for node in updated.nodes.keys() {
                assert_eq!(live.rect(node), fresh.rect(node), "{node} at revision {revision}");
            }
            if revision == 3 {
                assert!(live.rect(paragraph).is_none(), "a hidden box disappeared");
                assert!(initial.rect(paragraph).is_some(), "an earlier reader still sees its own revision");
            }
        }
    }
}

#[test]
fn racing_sessions_have_one_cas_winner_and_idempotent_retries() {
    let dir = tempfile::tempdir().expect("test directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("db"), Default::default()).expect("server");
    let sessions: Vec<_> = (0..8).map(|_| {
        post(addr, None, &json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"codex"}}})).0
    }).collect();
    let design = call(addr, &sessions[0], "createDesign", json!({"name":"Race"})).0["id"].clone();
    let (frame, err) = call(addr, &sessions[0], "createFrame", json!({"designId": design, "width": 300, "height": 200}));
    assert!(!err);
    let id = &frame["frameId"];
    let revision = frame["revision"].as_i64().expect("revision");
    let args = |i: usize| json!({
        "designId": design, "expectedRevision": revision,
        "transaction": {"id": format!("tx-{i}"), "label": "Resize", "operations": [{
            "type": "node.patch", "id": id, "patch": {"kind": "element", "styles": {"width": format!("{}px", 301 + i)}}
        }]},
    });
    let go = std::sync::Barrier::new(sessions.len());
    let replies = std::thread::scope(|scope| {
        let requests: Vec<_> = sessions.iter().enumerate().map(|(i, sid)| {
            let (go, args) = (&go, args(i));
            scope.spawn(move || {
                go.wait();
                call(addr, sid, "applyWebTransaction", args)
            })
        }).collect();
        requests.into_iter().map(|r| r.join().expect("writer")).collect::<Vec<_>>()
    });
    let mut winner = None;
    for (i, (reply, err)) in replies.iter().enumerate() {
        assert!(!err, "{reply}");
        assert_eq!(reply["revision"], revision + 1);
        if reply["applied"] == true {
            assert!(winner.replace(i).is_none(), "two sessions saved the same revision");
        } else {
            assert_eq!(reply["reason"], "stale");
        }
    }
    let i = winner.expect("a successful write");
    let (retry, err) = call(addr, &sessions[i], "applyWebTransaction", args(i));
    assert!(!err && retry["duplicate"] == true && retry["revision"] == revision + 1);
    for sid in &sessions {
        let (read, err) = call(addr, sid, "getWebDocument", json!({"designId": design, "rootId": id}));
        assert!(!err && read["revision"] == revision + 1);
        assert_eq!(read["document"]["nodes"][id.as_str().expect("frame id")]["styles"]["width"], format!("{}px", 301 + i));
    }
}

fn disconnect(addr: std::net::SocketAddr, session: &str) {
    assert_eq!(mcp_http(addr, "DELETE", Some(session), "").0, 200);
}

#[test]
fn one_shot_helpers_do_not_leave_extra_agents_beside_claude() {
    let dir = tempfile::tempdir().expect("catalog");
    let presence = crate::Presence::default();
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), presence.clone()).expect("server");
    let open = |client| post(addr, None, &json!({
        "id":1, "method":"initialize", "params":{"clientInfo":{"name":client, "version":"1"}}
    })).0;
    let discover = |session: &str| {
        post(addr, Some(session), &json!({"method":"notifications/initialized"}));
        post(addr, Some(session), &json!({"id":2,"method":"tools/list"}));
    };
    let claude = open("claude-code");
    discover(&claude);
    let retry = json!({"id":3, "method":"initialize", "params":{"clientInfo":{"name":"claude-code"}}});
    assert_eq!(post(addr, Some(&claude), &retry).0, claude);
    let design = call(addr, &claude, "createDesign", json!({"name":"Shared"})).0["id"].as_str().expect("design").to_owned();
    let args = json!({"designId":design});
    let read = |sid: &str| assert!(!call(addr, sid, "listPages", args.clone()).1);
    read(&claude);
    let mut badges = Vec::new();
    assert!(presence.refresh_badges(&design, sheet_db::now_ms(), &mut badges));
    assert_eq!(badges[0].agent.name, "Claude");
    for _ in 0..10 {
        let sid = open("helper");
        let (_, reply) = post(addr, Some(&sid), &json!({
            "id":2, "method":"tools/call", "params":{"name":"context", "arguments":{"op":"listPages","designId":design}}
        }));
        assert_eq!(reply["result"]["isError"], false);
        assert!(reply["result"]["content"][1]["text"].as_str().is_some_and(|note| note.contains("Claude")));
    }
    let (roster, failed) = call(addr, &claude, "listAgents", args.clone());
    assert!(!failed);
    assert_eq!(roster["agents"], json!([]));
    presence.refresh_badges(&design, sheet_db::now_ms(), &mut badges);
    assert_eq!(badges.len(), 1);
    assert_eq!(badges[0].agent.session, claude);
    let other = open("claude-code");
    discover(&other);
    read(&other);
    let bridge = open("bridge");
    discover(&bridge);
    read(&bridge);
    let script = open("helper");
    read(&script);
    read(&script);
    let (roster, _) = call(addr, &claude, "listAgents", args.clone());
    assert_eq!(roster["agents"][0]["name"], "Claude 2");
    assert_eq!(roster["agents"].as_array().expect("other participants").len(), 3);
    disconnect(addr, &other);
    disconnect(addr, &bridge);
    disconnect(addr, &script);
    assert!(!call(addr, &claude, "finishWork", args).1);
    assert!(presence.in_design(&design, sheet_db::now_ms()).is_empty());
}

#[test]
fn abandoned_helpers_release_their_labels_without_expiring_active_clients() {
    let shared = crate::Shared::new(Default::default(), Default::default());
    let open = |sid| shared.sessions.lock().expect("sessions").add(sid, crate::AgentKind::Other);
    let helper = open("helper");
    let busy = open("busy");
    let author = open("author");
    let call = |agent: &crate::Agent, tool: &str| shared.begin_call(agent, "d", tool, &[], None, false);
    assert!(call(&helper, "listPages").is_none());
    assert!(call(&busy, "writeHtml").is_none());
    assert!(call(&author, "createComment").is_some());
    drop((helper, author));
    let later = sheet_db::now_ms() + crate::presence::IDLE_MS + 1;
    shared.sessions.lock().expect("sessions").sweep(later);
    assert!(shared.agent("helper").is_none());
    assert_eq!(open("next").name, "Agent");
    assert!(shared.agent("author").is_some());
    assert!(call(&busy, "listPages").is_some());
}

#[test]
fn design_links_parse_and_format_pages_nodes_and_frames() {
    let prefix = crate::DESIGN_URL_PREFIX;
    let plain = crate::DesignLink::parse(&format!("{prefix}d_1")).expect("plain");
    assert_eq!(plain, crate::DesignLink { design_id: "d_1".into(), page: None, node: None });
    assert_eq!(plain.to_url(), format!("{prefix}d_1"));

    let page_one = crate::DesignLink::parse(&format!("{prefix}d_1?page=1")).expect("page 1");
    assert_eq!(page_one.page, Some(None));
    assert_eq!(page_one.to_url(), format!("{prefix}d_1?page=1"));
    assert_eq!(crate::DesignLink::parse(&format!("{prefix}d_1?page=default")).expect("default").page, Some(None));

    let page_two = crate::DesignLink::parse(&format!("{prefix}d_1?page=p_2")).expect("page 2");
    assert_eq!(page_two.page, Some(Some("p_2".into())));
    assert_eq!(page_two.to_url(), format!("{prefix}d_1?page=p_2"));

    let frame = crate::DesignLink::parse(&format!("{prefix}d_1?frame=f_9")).expect("frame");
    assert_eq!(frame.node.as_deref(), Some("f_9"));
    assert_eq!(frame.to_url(), format!("{prefix}d_1?node=f_9"));

    let combined = crate::DesignLink::parse(&format!("{prefix}d_1?page=p_2&node=n_3&frame=f_9&extra=1#frag")).expect("combined");
    assert_eq!(combined, crate::DesignLink { design_id: "d_1".into(), page: Some(Some("p_2".into())), node: Some("n_3".into()) });
    assert_eq!(combined.to_url(), format!("{prefix}d_1?page=p_2&node=n_3"));

    for bad in [
        format!("https://example.com/design/d_1"),
        format!("{prefix}"),
        format!("{prefix}../../etc"),
        format!("{prefix}d_1?page=../x"),
        format!("{prefix}d_1?node="),
        format!("{prefix}d_1?frame=bad!id"),
        format!("{prefix}d_1?broken"),
    ] {
        assert_eq!(crate::DesignLink::parse(&bad), None, "{bad}");
    }
}

#[test]
fn unknown_http_sessions_require_reinitialization_before_any_tool_runs() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("open");
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let init = json!({"id":1, "method":"initialize", "params":{"clientInfo":{"name":"codex"}}});
    let (first, reply) = post(addr, None, &init);
    assert_eq!(reply["result"]["serverInfo"]["name"], crate::MCP_SERVER_NAME);
    assert_eq!(reply["result"]["serverInfo"]["title"], crate::APP_NAME);
    assert!(reply["result"]["instructions"].as_str().is_some_and(|s| s.contains(crate::DESIGN_URL_PREFIX)));
    assert!(!first.is_empty());
    let read = mcp_request(2, "context", json!({"op":"listDesigns"}));
    let write = mcp_request(3, "design", json!({"op":"createDesign","name":"Session test"}));
    assert_eq!(post(addr, None, &read).1["result"]["isError"], false);
    assert_eq!(post(addr, Some(&first), &read).1["result"]["isError"], false);
    assert_eq!(mcp_http(addr, "GET", Some(&first), "").0, 405);
    disconnect(addr, &first);

    for sid in [first.as_str(), "unknown"] {
        for body in [&read, &write, &json!([read, write])] {
            let (status, opened, reply) = mcp_http(addr, "POST", Some(sid), &body.to_string());
            assert_eq!(status, 404, "{reply}");
            assert!(opened.is_empty());
            assert!(reply["error"]["message"].as_str().is_some_and(|m| m.contains("initialize")));
        }
        for method in ["GET", "DELETE"] {
            assert_eq!(mcp_http(addr, method, Some(sid), "").0, 404);
        }
    }
    assert!(db.list(sheet_db::Listing::Active).expect("designs").is_empty());
    let (fresh, batch) = post(addr, None, &json!([init, {
        "id":4, "method":"tools/call", "params":{"name":"context", "arguments":{"op":"listAgents","designId":"x"}}
    }]));
    assert!(!fresh.is_empty() && fresh != first);
    let agents: Value = serde_json::from_str(batch[1]["result"]["content"][0]["text"].as_str().expect("agents")).expect("JSON");
    assert_eq!(agents["you"], "Codex");
    assert_eq!(post(addr, Some(&fresh), &write).1["result"]["isError"], false);
    assert_eq!(db.list(sheet_db::Listing::Active).expect("designs").len(), 1);
}

#[test]
fn reused_display_names_do_not_inherit_comment_edits_or_reactions() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("open");
    let design = db.create("Review").expect("design").id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let init = || post(addr, None, &json!({"id":1, "method":"initialize", "params":{"clientInfo":{"name":"codex"}}})).0;
    let first = init();
    let (root, failed) = call(addr, &first, "createComment", json!({
        "designId": design, "body": "Original", "anchor": {"kind":"canvas", "pageId":null, "at":[20,40]}
    }));
    assert!(!failed, "{root}");
    let thread = root["id"].as_str().expect("thread");
    let root_id = root["messages"][0]["id"].as_str().expect("root message");
    let (reply, failed) = call(addr, &first, "replyToComment", json!({
        "designId":design, "commentId":thread, "body":"Reply"
    }));
    assert!(!failed, "{reply}");
    assert_eq!(reply["message"]["author"], "Codex");
    let reply_id = reply["message"]["id"].as_str().expect("reply");
    let edit = |sid: &str, id: &str, body: &str| call(addr, sid, "editCommentMessage", json!({
        "designId":design, "commentId":thread, "messageId":id, "body":body
    })).1;
    let react = |sid: &str, agree: bool| call(addr, sid, "reactToComment", json!({
        "designId":design, "commentId":thread, "messageId":reply_id, "agree":agree
    })).1;
    let legacy = db.reply_to_comment(&design, thread, "Codex", "Legacy").expect("old client");
    assert!(edit(&first, &legacy.id, "Overwrite"));
    assert!(!edit(&first, root_id, "Edited"));
    assert!(!react(&first, true));
    disconnect(addr, &first);
    let next = init();
    assert_ne!(first, next);
    assert!(edit(&next, root_id, "Overwrite"));
    assert!(edit(&next, reply_id, "Overwrite"));
    assert!(edit(&first, reply_id, "Expired"));
    assert!(react(&first, false));
    assert!(react("unregistered", true));
    assert!(!react(&next, false));
    let replies = || db.comment(&design, thread).expect("thread").messages;
    assert_eq!(replies()[1].agreements, ["Codex"]);
    assert!(!react(&next, true));
    assert_eq!(replies()[1].agreements, ["Codex", "Codex"]);
    assert!(!react(&next, false));
    let messages = replies();
    assert_eq!(messages[0].body, "Edited");
    assert_eq!(messages[1].body, "Reply");
    assert_eq!(messages[2].body, "Legacy");
    assert_eq!(messages[1].agreements, ["Codex"]);
    assert!(messages.iter().all(|m| m.author == "Codex"));
    let events = db.comment_activity(&design, thread).expect("activity");
    assert!(events.iter().all(|e| e.author == "Codex"));
}

fn post(addr: std::net::SocketAddr, session: Option<&str>, body: &Value) -> (String, Value) {
    let (_, opened, reply) = mcp_http(addr, "POST", session, &body.to_string());
    (opened, reply)
}

fn mcp_http(addr: std::net::SocketAddr, method: &str, session: Option<&str>, body: &str) -> (u16, String, Value) {
    let mut s = TcpStream::connect(addr).expect("connect");
    let sid = session.map(|s| format!("Mcp-Session-Id: {s}\r\n")).unwrap_or_default();
    write!(s, "{method} /mcp HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n{sid}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("send");
    let mut raw = String::new();
    s.read_to_string(&mut raw).expect("receive");
    let (head, payload) = raw.split_once("\r\n\r\n").expect("HTTP response");
    let status = head.split_ascii_whitespace().nth(1).expect("status").parse().expect("HTTP status");
    let session = head.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ").or_else(|| l.strip_prefix("mcp-session-id: "))).unwrap_or("").to_owned();
    (status, session, serde_json::from_str(payload).unwrap_or(Value::Null))
}

fn mcp_request(id: u32, name: &str, args: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}})
}

// Translate operation names for semantic HTTP tests only. Contract tests use
// mcp_request/mcp_call directly so incorrect wire requests cannot be repaired.
fn operation_request(id: u32, op: &str, mut args: Value) -> Value {
    let tools = crate::tool_catalog::listed().as_array().expect("listed tools");
    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        if let Some(ops) = tool["inputSchema"]["properties"]["op"]["enum"].as_array() {
            if ops.iter().any(|candidate| candidate == op) {
                assert!(args.as_object_mut().expect("operation arguments").insert("op".into(), json!(op)).is_none());
                return mcp_request(id, name, args);
            }
        } else if name == op {
            return mcp_request(id, name, args);
        }
    }
    panic!("no public route for operation {op}");
}

fn call(addr: std::net::SocketAddr, sid: &str, op: &str, args: Value) -> (Value, bool) {
    let (status, _, reply) = mcp_http(addr, "POST", Some(sid), &operation_request(2, op, args).to_string());
    if status == 404 {
        // Negative session tests can fail at HTTP admission, before MCP dispatch.
        let error = &reply["error"]["message"];
        assert!(error.as_str().is_some_and(|text| text.contains("initialize")), "{reply}");
        return (error.clone(), true);
    }
    assert_eq!(status, 200, "{reply}");
    call_result(&reply)
}

fn mcp_call(addr: std::net::SocketAddr, sid: &str, name: &str, args: Value) -> (Value, bool) {
    let (_, r) = post(addr, Some(sid), &mcp_request(2, name, args));
    call_result(&r)
}

fn call_result(reply: &Value) -> (Value, bool) {
    let text = reply["result"]["content"][0]["text"].as_str().expect("MCP text block");
    let is_error = reply["result"]["isError"].as_bool().expect("MCP tool status");
    (serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.into())), is_error)
}

fn client(addr: std::net::SocketAddr, name: &str) -> String {
    let sid = post(addr, None, &json!({"id":1, "method":"initialize", "params":{"clientInfo":{"name":name}}})).0;
    post(addr, Some(&sid), &json!({"id":2, "method":"tools/list"}));
    sid
}

#[test]
fn delete_design_requires_confirmation_and_permanently_removes_the_file() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let id = db.create("Board").expect("design").id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let sid = client(addr, "codex");
    for args in [json!({"designId":id}), json!({"designId":id, "confirmed":false})] {
        let (_, error) = call(addr, &sid, "deleteDesign", args);
        assert!(error);
        assert!(db.get(&id).expect("unconfirmed design").summary.archived_at.is_none());
    }
    let (result, error) = call(addr, &sid, "deleteDesign", json!({"designId":id, "confirmed":true}));
    assert!(!error, "{result}");
    assert_eq!(result["deleted"], true);
    assert!(matches!(db.get(&id), Err(sheet_db::DbError::NotFound { .. })));
}

#[test]
fn crossings_require_committed_changes_on_the_same_target_not_cursor_ids() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("presence.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let presence = crate::Presence::default();
    let addr = crate::spawn("127.0.0.1:0", path, presence.clone()).expect("server");
    let a = client(addr, "codex");
    let b = client(addr, "claude");
    let design = db.create("Two writers").expect("design").id;
    let send = |sid: &str, name: &str, mut args: Value, error: bool, crossed: bool| {
        args["designId"] = json!(design);
        let (_, response) = post(addr, Some(sid), &operation_request(3, name, args));
        let r = &response["result"];
        assert_eq!(r["isError"], error, "{r}");
        let note = r["content"][1]["text"].as_str().unwrap_or_default();
        assert_eq!(note.contains("crossed another agent"), crossed, "{r}");
        assert_eq!(note.contains("It was applied"), crossed, "{r}");
        serde_json::from_str::<Value>(r["content"][0]["text"].as_str().expect("text")).unwrap_or(Value::Null)
    };
    let roots = send(&a, "writeHtml", json!({"html":"<div>First</div><div>Second</div>"}), false, false)["rootIds"].clone();
    send(&a, "finishWork", json!({}), false, false);
    let text = send(&a, "setText", json!({"nodeId":roots[0],"text":"Main"}), false, false)["textNodeId"].clone();
    send(&b, "setText", json!({"nodeId":roots[0],"text":971}), true, false);
    send(&b, "setText", json!({"nodeId":text,"text":"Main"}), false, false);
    let patch = |id: &Value, copy: &str| json!({"type":"node.patch","id":id,"patch":{"kind":"text","text":copy}});
    let mut tx = json!({"expectedRevision":1,"transaction":{"id":"late","label":"Batch","operations":[patch(&text,"Late")]}});
    assert_eq!(send(&b, "applyWebTransaction", tx.clone(), false, false)["reason"], "stale");
    tx["dryRun"] = json!(true);
    assert_eq!(send(&b, "applyWebTransaction", tx.clone(), false, false)["fresh"], false);
    send(&a, "getWebDocument", json!({"rootId":roots[1]}), false, false);
    let second = send(&b, "setText", json!({"nodeId":roots[1],"text":"Different"}), false, false);
    assert_eq!(second["revision"], 3);
    let mut batch: Vec<_> = (0..64).map(|i| patch(&second["textNodeId"], &format!("Item {i}"))).collect();
    batch.push(patch(&text, "Last"));
    tx["expectedRevision"] = json!(3);
    tx["dryRun"] = json!(false);
    tx["transaction"]["operations"] = json!(batch);
    assert_eq!(send(&b, "applyWebTransaction", tx.clone(), false, true)["revision"], 4);
    assert_eq!(send(&b, "applyWebTransaction", tx, false, false)["duplicate"], true);
    assert_eq!(send(&a, "setText", json!({"nodeId":text,"text":"After retry"}), false, true)["revision"], 5);
    send(&b, "finishWork", json!({}), false, false);
    send(&a, "setText", json!({"nodeId":text,"text":"Alone"}), false, false);
    disconnect(addr, &a);
    disconnect(addr, &b);
    assert!(presence.in_design(&design, sheet_db::now_ms()).is_empty());
}

#[test]
fn final_preview_leaves_overlapping_work_visible() {
    use crate::presence::{Agent, AgentKind, Presence};
    let p = Presence::default();
    let agent = Agent { chat: None, session: "a".into(), kind: AgentKind::Codex, name: "A".into() };
    let begin = || p.begin("d", &agent, "writeHtml", &[], None);
    let first = begin();
    let second = begin();
    p.complete("d", first, true);
    p.finish_if_current("d", first);
    assert_eq!(p.in_design("d", sheet_db::now_ms())[0].call, second);
    let third = begin();
    p.complete("d", third, true);
    p.finish_if_current("d", third);
    p.complete("d", second, true);
    assert_eq!(p.in_design("d", sheet_db::now_ms())[0].call, third);
}

#[test]
fn reads_do_not_extend_claims_and_late_completions_do_not_resurrect_them() {
    use crate::presence::{Agent, AgentKind, CLAIM_MS, Commit, Presence};
    let p = Presence::default();
    let a = Agent { chat: None, session: "a".into(), kind: AgentKind::Codex, name: "A".into() };
    let b = Agent { chat: None, session: "b".into(), kind: AgentKind::Claude, name: "B".into() };
    let start = |agent: &Agent| Some(p.begin("d", agent, "setText", &["x".into()], None));
    let end = |call, revision| p.conclude("d", call, true, false, Some(Commit { revision, nodes: vec!["x".into()] }));
    assert!(end(start(&a), 1).is_empty());
    p.complete("d", p.begin("d", &a, "listPages", &[], None), true);
    assert!(p.in_design("d", sheet_db::now_ms() + CLAIM_MS + 1)[0].node_ids.is_empty());
    assert!(end(start(&b), 2).is_empty());
    let older = start(&a);
    let newer = p.begin("d", &a, "listPages", &[], None);
    assert_eq!(end(older, 3), vec!["B edited x".to_owned()]);
    assert_eq!(p.in_design("d", sheet_db::now_ms())[0].call, newer);
    assert_eq!(end(start(&b), 4), vec!["A edited x".to_owned()]);
    let pending = start(&a);
    p.finish("d", "a");
    assert!(end(pending, 5).is_empty());
    p.disconnect("b");
    assert!(p.in_design("d", sheet_db::now_ms()).is_empty());
    assert!(end(start(&a), 6).is_empty());
}

#[test]
fn overlap_claims_follow_commit_order_when_calls_conclude_out_of_order() {
    use crate::presence::{Agent, AgentKind, Commit, Presence};
    let p = Presence::default();
    let a = Agent { chat: None, session: "a".into(), kind: AgentKind::Codex, name: "A".into() };
    let b = Agent { chat: None, session: "b".into(), kind: AgentKind::Claude, name: "B".into() };
    let commit = |revision| Commit { revision, nodes: vec!["x".into()] };
    let first = p.begin("d", &a, "setText", &["x".into()], None);
    p.claim("d", first, &commit(10));
    let second = p.begin("d", &b, "setText", &["x".into()], None);
    p.claim("d", second, &commit(11));
    assert_eq!(p.conclude("d", Some(second), true, false, Some(commit(11))), vec!["A edited x".to_owned()]);
    assert!(p.conclude("d", Some(first), true, false, Some(commit(10))).is_empty());
    let late = p.begin("d", &a, "setText", &["x".into()], None);
    p.finish("d", "a");
    p.claim("d", late, &commit(12));
    let third = p.begin("d", &b, "setText", &["x".into()], None);
    assert!(p.conclude("d", Some(third), true, false, Some(commit(13))).is_empty());
}

#[test]
fn keyed_no_op_replays_its_original_result_instead_of_overwriting_newer_text() {
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Retry").expect("design").id;
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |name, args: Value| ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0));
    let written = call("writeHtml", json!({"designId":design,"html":"<p>A</p>"}));
    let node = &written["rootIds"][0];
    let retry = json!({"designId":design,"nodeId":node,"text":"A","idempotencyKey":"same"});
    let first = call("setText", retry.clone());
    assert_eq!((first["applied"].clone(), first["revision"].clone()), (json!(false), json!(1)), "{first}");
    assert_eq!(db.revision(&design).expect("revision"), Some(1));
    call("setText", json!({"designId":design,"nodeId":node,"text":"B","expectedRevision":1}));
    let replay = call("setText", retry);
    assert_eq!(replay["applied"], false, "{replay}");
    assert_eq!(replay["duplicate"], true);
    assert_eq!(replay["reason"], "Nothing changed.");
    assert_eq!(replay["currentRevision"], 2);
    let doc = db.get(&design).expect("design").document;
    let text = doc.index().children(node.as_str().expect("id"))[0].clone();
    assert!(matches!(doc.nodes.get(&text), Some(sheet_model::Node::Text(t)) if t.text == "B"));
}

#[test]
fn guarded_writes_replay_original_receipts_across_restarts_and_reject_changed_intents() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("guard.db");
    let open = || {
        let addr = crate::spawn("127.0.0.1:0", path.clone(), Default::default()).expect("server");
        (addr, client(addr, "codex"))
    };
    let (addr, sid) = open();
    let design = call(addr, &sid, "createDesign", json!({"name":"Guarded"})).0["id"].clone();
    let insert = json!({"designId":design,"html":"<div>Original</div>","idempotencyKey":"add","expectedRevision":0});
    let (first, err) = call(addr, &sid, "writeHtml", insert.clone());
    assert!(!err && first["revision"] == 1, "{first}");
    let title = &first["rootIds"][0];
    let text = json!({"designId":design, "nodeId":title, "text":"Newer", "idempotencyKey":"copy", "expectedRevision":1});
    let edited = call(addr, &sid, "setText", text.clone()).0;
    assert_eq!(edited["revision"], 2);
    let stale = call(addr, &sid, "setText", json!({"designId":design, "nodeId":title, "text":"Older","expectedRevision":1})).0;
    assert_eq!(stale, json!({"applied":false,"reason":"stale","revision":2}));
    for (tool, args) in [
        ("setText", json!({"nodeId":title,"text":"Bad","expectedRevision":"2"})),
        ("setText", json!({"nodeId":title,"text":"Bad","dryRun":true})),
        ("setText", json!({"nodeId":title,"text":"Bad","draftId":"draft_1"})),
        ("writeHtml", json!({"html":"<i/>","parentId":title,"pageId":"missing"})),
        ("writeHtml", json!({"html":"<i/>","parentId":title,"replaceId":title})),
        ("writeHtml", json!({"html":"<i/>","parentId":false})),
        ("writeHtml", json!({"html":"<i/>","idempotencyKey":" "})),
        ("writeHtml", json!({"html":"<i/>","idempotencyKey":"add"})),
        ("createFrame", json!({"expectedRevision":0})),
        ("applyWebTransaction", json!({"dryRun":"true","expectedRevision":2,"transaction":{"id":"bad","label":"Bad","operations":[{"type":"page.setName","name":"Bad"}]}})),
    ] {
        let mut args = args;
        args["designId"] = design.clone();
        assert!(call(addr, &sid, tool, args.clone()).1, "{tool} {args}");
    }
    let doc = call(addr, &sid, "getWebDocument", json!({"designId":design})).0;
    assert_eq!(doc["revision"], 2);
    assert_eq!(doc["document"]["nodes"][edited["textNodeId"].as_str().expect("text")]["text"], "Newer");
    let replace = json!({"designId":design,"replaceId":title,"html":"<div>Replacement</div>","idempotencyKey":"swap","expectedRevision":2});
    let swap = call(addr, &sid, "writeHtml", replace.clone()).0;
    assert_eq!(swap["revision"], 3);
    disconnect(addr, &sid);
    let (addr, sid) = open();
    for (tool, args, original) in [("writeHtml", insert.clone(), &first), ("setText", text, &edited), ("writeHtml", replace, &swap)] {
        let (retry, err) = call(addr, &sid, tool, args);
        assert!(!err && retry["duplicate"] == true, "{retry}");
        assert_eq!(retry["revision"], original["revision"]);
        assert_eq!(retry["originalRevision"], original["revision"]);
        assert_eq!(retry["currentRevision"], 3);
        assert_eq!(retry["rootIds"], original["rootIds"]);
        assert_eq!(retry["textNodeId"], original["textNodeId"]);
        assert_eq!(retry["changedNodeIds"], json!([]));
    }
    let mut again = insert;
    again["idempotencyKey"] = json!("another");
    assert_eq!(call(addr, &sid, "writeHtml", again.clone()).0["reason"], "stale");
    again["expectedRevision"] = json!(3);
    let next = call(addr, &sid, "writeHtml", again).0;
    assert_eq!(next["revision"], 4);
    assert_ne!(next["rootIds"], first["rootIds"]);
    disconnect(addr, &sid);
}

#[test]
fn concurrent_retries_return_one_set_of_roots() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("race.db"), Default::default()).expect("server");
    let sessions: Vec<_> = (0..6).map(|_| client(addr, "codex")).collect();
    let design = call(addr, &sessions[0], "createDesign", json!({"name":"Retries"})).0["id"].clone();
    let request = json!({"designId":design,"html":"<div>Once</div>","expectedRevision":0,"idempotencyKey":"same"});
    let go = std::sync::Barrier::new(sessions.len());
    let replies = std::thread::scope(|scope| {
        let handles: Vec<_> = sessions.iter().map(|sid| {
            let (args, go) = (request.clone(), &go);
            scope.spawn(move || {
                go.wait();
                call(addr, sid, "writeHtml", args)
            })
        }).collect();
        handles.into_iter().map(|h| h.join().expect("reply")).collect::<Vec<_>>()
    });
    assert_eq!(replies.iter().filter(|(v, _)| v["duplicate"] != true).count(), 1, "{replies:?}");
    let roots = &replies[0].0["rootIds"];
    assert!(replies.iter().all(|(v, err)| !err && v["rootIds"] == *roots && v["revision"] == 1));
    for sid in sessions { disconnect(addr, &sid); }
}

#[test]
fn three_transactions_refuse_bad_scene_writes_and_undo_records_atomically() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "test".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Three.js").expect("design").id;
    let frame = ctx.call("createFrame", &json!({"designId":design})).unwrap_or_else(|e| panic!("{}", e.0))["frameId"].clone();
    let before = db.get(&design).expect("frame");
    let bad = r#"{"PRIVATE":true}"#;
    for (op, reason) in [
        (json!({"type":"node.patch","id":frame,"patch":{"kind":"element","attributes":{"data-sheet-three":bad}}}), "data-sheet-three"),
        (json!({"type":"node.insert","node":{"kind":"element","id":"new","parentId":frame,"order":1,"namespace":"html","tag":"div",
            "attributes":{"data-sheet-three":bad},"styles":{}}}), "data-sheet-three"),
        (json!({"type":"node.restoreThree","id":frame,"previous":bad}), "reserved for undo"),
    ] {
        let error = ctx.call("applyWebTransaction", &json!({
            "designId":design, "expectedRevision":before.summary.revision,
            "transaction":{"id":"invalid","label":"Invalid scene","operations":[
                {"type":"node.patch","id":frame,"patch":{"kind":"element","styles":{"color":"red"}}}, op
            ]}
        })).expect_err("reject transaction");
        assert!(error.0.contains(reason) && !error.0.contains("PRIVATE"), "{}", error.0);
        let after = db.get(&design).expect("unchanged design");
        assert_eq!(after.summary.revision, before.summary.revision);
        assert_eq!(after.document, before.document);
    }
}

#[test]
fn dry_runs_check_freshness_without_claiming_ids_and_retries_compare_typed_bodies() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("keys.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let design = call(addr, &sid, "createDesign", json!({"name":"Keys"})).0["id"].clone();
    let frame = call(addr, &sid, "createFrame", json!({"designId":design})).0["frameId"].clone();
    {
        let (target, rev) = (json!({"designId":design}), 1);
        let mut args = target.clone();
        args["transaction"] = json!({"id":"tone","label":"Tone","operations":[
            {"type":"node.patch","id":frame,"patch":{"kind":"element","styles":{"color":"#333333"}}},
            {"type":"node.patch","id":frame,"patch":{"kind":"element","styles":{"display":"flex"}}}
        ]});
        args["dryRun"] = json!(true);
        args["expectedRevision"] = json!(rev + 1);
        let send = |args: &Value| call(addr, &sid, "applyWebTransaction", args.clone());
        for (key, value) in [("label", json!("Import from Figma")), ("figma", json!({"masters":{}, "definitions":{}, "references":{}}))] {
            let mut forged = args.clone();
            forged["transaction"][key] = value;
            assert!(send(&forged).1);
        }
        let preview = send(&args).0;
        assert!(preview["valid"] == true && preview["fresh"] == false && preview["applied"] == false && preview["revision"] == rev, "{preview}");
        args["dryRun"] = json!(false);
        assert_eq!(send(&args).0["reason"], "stale");
        args["expectedRevision"] = json!(rev);
        let result = send(&args).0;
        assert!(result["applied"] == true && result["duplicate"].is_null(), "{result}");
        let mut same = args.clone();
        same["transaction"]["operations"][0]["patch"]["attributes"] = json!({});
        assert_eq!(send(&same).0["duplicate"], true);
        let mut conflict = args.clone();
        conflict["transaction"]["operations"][0]["patch"]["styles"]["color"] = json!("#123abc");
        let (message, error) = send(&conflict);
        assert!(error && message.as_str().is_some_and(|m| m.contains("Idempotency conflict")), "{message}");
        args["transaction"]["operations"].as_array_mut().expect("ops").reverse();
        assert!(send(&args).1);
        let doc = call(addr, &sid, "getWebDocument", target).0;
        assert_eq!(doc["revision"], rev + 1);
        assert_eq!(doc["document"]["nodes"][frame.as_str().expect("frame")]["styles"]["color"], "#333333");
    }
    disconnect(addr, &sid);
}

#[test]
fn design_materials_are_writable_and_inspectable_through_the_existing_mcp_tools() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "build".into(), kind: crate::AgentKind::Codex, name: "Builder".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &Default::default() };
    let design = db.create("Materials").expect("design").id;
    let tool = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let written = tool("writeHtml", json!({"html":"<style>.glass{-sheet-material:liquid-glass}</style><nav class='glass' data-name='Toolbar'>Edit</nav>"}));
    let bar = &written["namedIds"]["Toolbar"];
    let inspect = || tool("getComputedStyles", json!({"nodeIds":[bar],"includeSources":true}))["nodes"][bar.as_str().expect("id")].clone();
    assert_eq!(inspect()["effective"]["-sheet-material"], "liquid-glass");
    assert_eq!(inspect()["effective"]["backdrop-filter"], "blur(6px) saturate(1.35)");
    assert_eq!(inspect()["sources"]["-sheet-material"]["selector"], ".glass");
    let patch = |id, rev, value: Value| tool("applyWebTransaction", json!({"expectedRevision":rev, "transaction":{
        "id":id, "label":"Edit material", "operations":[{"type":"node.patch","id":bar,
            "patch":{"kind":"element","styles":{"-sheet-material":value}}}]
    }}));
    let update = patch("dark", &written["revision"], json!("vibrancy-popover dark"));
    assert_eq!(inspect()["effective"]["-sheet-material"], "vibrancy-popover dark");
    assert_eq!(inspect()["effective"]["backdrop-filter"], "blur(22px) saturate(1.5)");
    patch("reset", &update["revision"], Value::Null);
    assert_eq!(inspect()["effective"]["-sheet-material"], "liquid-glass");
}

#[test]
fn computed_styles_and_exports_distinguish_local_global_and_inherited_type() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "read".into(), kind: crate::AgentKind::Codex, name: "Reader".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &Default::default() };
    let design = db.create("CSS").expect("design").id;
    let tool = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let a = tool("writeHtml", json!({"html":"<style>.kicker{color:#2248e8;display:flex;gap:20px}</style><div class='kicker'><div>Radio</div><div>Hall</div></div>"}));
    let b = tool("writeHtml", json!({"cssScope":"local","html":"<style>:root{--ink:#d05020}.kicker, :is(b,em){color:var(--ink);display:grid}</style><div class='kicker'><b>Hall</b></div>"}));
    let row = a["rootIds"][0].as_str().expect("row");
    let other = b["rootIds"][0].as_str().expect("second");
    let doc = db.get(&design).expect("read").document;
    let nested = doc.index().children(other)[0].clone();
    let computed = |id: &str| tool("getComputedStyles", json!({"nodeIds":[id],"includeSources":true}))["nodes"][id].clone();
    let first = computed(row);
    assert_eq!(first["effective"]["color"], "#2248e8");
    assert_eq!(first["effective"]["column-gap"], "20px");
    assert_eq!(first["sources"]["column-gap"]["property"], "gap");
    assert_eq!(first["sources"]["display"]["selector"], ".kicker");
    assert_eq!(computed(other)["effective"]["color"], "#d05020");
    assert_eq!(computed(&nested)["effective"]["display"], "grid");
    let outline = tool("getTreeSummary", json!({}));
    assert!(outline["outline"].as_str().is_some_and(|s| s.contains("flex-row") && s.contains(" grid")), "{outline}");
    tool("writeHtml", json!({"html":"<style>.kicker{color:#dd0000}</style><div class='kicker'>Global</div>"}));
    assert_eq!(computed(row)["effective"]["color"], "#dd0000");
    let family = tool("writeHtml", json!({"html":"<section style='font-family:Inter;font-size:20px;font-weight:700;color:#2248e8'><div>Radio</div></section>"}));
    let parent = family["rootIds"][0].as_str().expect("parent");
    let child = db.get(&design).expect("read").document.index().children(parent)[0].clone();
    let inherited = computed(&child);
    assert_eq!(inherited["inline"], json!({}));
    assert_eq!(inherited["styles"], json!({}));
    assert_eq!(inherited["effective"]["font-size"], "20px");
    assert_eq!(inherited["effective"]["font-weight"], "700");
    assert_eq!(inherited["sources"]["font-weight"]["nodeId"], parent);
    assert_eq!(inherited["sources"]["font-weight"]["inherited"], true);
    let out = tool("exportCode", json!({"rootId":child,"language":"jsx"}));
    let code = out["code"].as_str().expect("code");
    for value in ["fontSize", "20px", "fontWeight", "700", "#2248e8"] { assert!(code.contains(value), "{code}"); }
    assert_eq!(computed(&child)["inline"], json!({}));
}

#[test]
fn drafts_and_versions_are_gone_and_a_named_draft_never_reaches_the_design() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), crate::Presence::default()).expect("server");
    let sid = client(addr, "codex");
    let (design, failed) = mcp_call(addr, &sid, "design", json!({"op":"createDesign","name":"Plain"}));
    assert!(!failed, "{design}");
    let design = &design["id"];
    for name in ["createBranch", "applyBranch", "commitVersion", "listVersions", "gitStatus", "proposeFix"] {
        assert!(mcp_call(addr, &sid, name, json!({"designId":design,"name":"Dark","message":"First"})).1, "{name}");
    }
    for (name, mut args) in [
        ("writeHtml", json!({"html":"<div>Dark</div>"})),
        ("inspect", json!({"op":"getWebDocument"})),
        ("inspect", json!({"op":"getPlayUrl","rootId":"a"})),
    ] {
        args["designId"] = design.clone();
        args["draftId"] = json!("draft_1");
        let (reply, error) = mcp_call(addr, &sid, name, args);
        assert!(error && reply.as_str().is_some_and(|text| text.contains("no drafts")), "{name} {reply}");
    }
    let (doc, failed) = mcp_call(addr, &sid, "inspect", json!({"op":"getWebDocument","designId":design,"draftId":null}));
    assert!(!failed && doc["revision"] == 0, "{doc}");
    disconnect(addr, &sid);
}

#[test]
fn upload_asset_retries_are_scoped_and_survive_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).unwrap();
    let design = db.create("Artwork").unwrap().id;
    let other = db.create("Other").unwrap().id;
    let revision = db.revision(&design).unwrap();
    let png = |width| {
        let mut file = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(width, 2).write_to(&mut file, image::ImageFormat::Png).unwrap();
        sheet_db::b64::encode(&file.into_inner())
    };
    let mut args = json!({"designId":design,"name":" Cover ","data":png(2),"idempotencyKey":"one"});
    let presence = crate::Presence::default();
    let addr = crate::spawn("127.0.0.1:0", path.clone(), presence.clone()).unwrap();
    let sid = client(addr, "codex");
    assert!(!call(addr, &sid, "listPages", json!({"designId":design})).1);
    let (saved, err) = call(addr, &sid, "uploadAsset", args.clone());
    assert!(!err, "{saved}");
    let stamp = db.asset_stamp().unwrap();
    assert!(saved.get("duplicate").is_none());
    let mut replay = saved.clone();
    replay["duplicate"] = json!(true);
    let before = presence.in_design(&design, sheet_db::now_ms());
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].tool, "uploadAsset");
    assert_eq!(call(addr, &sid, "uploadAsset", args.clone()).0, replay);
    assert_eq!(presence.in_design(&design, sheet_db::now_ms()), before);
    assert!(presence.in_design(&design, before[0].at_ms + crate::presence::IDLE_MS).is_empty());
    assert_eq!(call(addr, &sid, "uploadAsset", args.clone()).0, replay);
    assert!(presence.in_design(&design, sheet_db::now_ms()).is_empty());
    let reopened = sheet_db::Db::open(&path).unwrap();
    let upload = |a: &Value| crate::upload::upload(&reopened, a).map_err(|e| e.0);
    args["name"] = json!("Cover");
    assert_eq!(upload(&args).unwrap(), replay);
    for (field, value) in [
        ("name", json!("Other")), ("data", json!(png(3))),
        ("idempotencyKey", Value::Null), ("idempotencyKey", json!(42)),
        ("idempotencyKey", json!("  ")), ("idempotencyKey", json!("a\nb")),
        ("idempotencyKey", json!("x".repeat(257))),
    ] {
        let mut invalid = args.clone();
        invalid[field] = value;
        assert!(upload(&invalid).is_err(), "{field}");
    }
    assert_eq!(db.asset_stamp().unwrap(), stamp);
    assert_eq!(db.revision(&design).unwrap(), revision);
    db.set_archived(&design, true).unwrap();
    assert!(upload(&args).is_err());
    db.set_archived(&design, false).unwrap();
    assert_eq!(upload(&args).unwrap(), replay);
    db.delete_asset(saved["id"].as_str().unwrap()).unwrap();
    let deleted = db.asset_stamp().unwrap();
    assert!(upload(&args).is_err());
    assert_eq!(db.asset_stamp().unwrap(), deleted);
    args["designId"] = json!(other);
    let other_id = upload(&args).unwrap()["id"].clone();
    assert_ne!(other_id, saved["id"]);
    args["idempotencyKey"] = json!("two");
    assert_ne!(upload(&args).unwrap()["id"], other_id);
    args.as_object_mut().unwrap().remove("idempotencyKey");
    assert_ne!(upload(&args).unwrap()["id"], upload(&args).unwrap()["id"]);
}

#[test]
fn upload_asset_belongs_to_one_live_design_and_leaves_the_canvas_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).unwrap();
    let design = db.create("Artwork").unwrap().id;
    let other = db.create("Other").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).unwrap();
    let sid = client(addr, "codex");
    let revision = db.revision(&design).unwrap();
    let stamp = db.asset_stamp().unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(24, 12).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let bytes = png.into_inner();
    let args = json!({"designId":design,"name":"  Cover  ","data":sheet_db::b64::encode(&bytes)});
    let upload = |args: &Value| call(addr, &sid, "uploadAsset", args.clone());
    let (saved, err) = upload(&args);
    assert!(!err, "{saved}");
    let id = saved["id"].as_str().unwrap();
    assert_eq!(saved, json!({"id":id,"name":"Cover","mediaType":"image/png","size":bytes.len(),
        "url":format!("/api/asset/{id}"),"width":24,"height":12}));
    assert_eq!(db.asset_bytes(id).unwrap().unwrap().1, bytes);
    assert!(db.asset_stamp().unwrap() > stamp);
    assert_eq!(db.revision(&design).unwrap(), revision);
    assert_eq!(call(addr, &sid, "listAssets", json!({"designId":other})).0, json!([]));
    let listed = call(addr, &sid, "listAssets", json!({"designId":design})).0;
    assert_eq!(listed[0]["url"], saved["url"]);

    for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg, image::ImageFormat::WebP] {
        let mut file = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(24, 12).write_to(&mut file, format).unwrap();
        let encoded = file.into_inner();
        let stamp = db.asset_stamp().unwrap();
        let truncated = sheet_db::b64::encode(&encoded[..encoded.len() - 2]);
        assert!(upload(&json!({"designId":design,"name":"Broken","data":truncated})).1, "{format:?}");
        assert_eq!(db.asset_stamp().unwrap(), stamp);
        let (asset, err) = upload(&json!({"designId":design,"name":"Cover.png","data":sheet_db::b64::encode(&encoded)}));
        assert!(!err, "{asset}");
        assert_eq!(asset["mediaType"], format.to_mime_type());
    }
    assert_eq!(db.revision(&design).unwrap(), revision);

    let stamp = db.asset_stamp().unwrap();
    let mut wide = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8193, 1).write_to(&mut wide, image::ImageFormat::Png).unwrap();
    for (key, value) in [
        ("data", json!(sheet_db::b64::encode(wide.get_ref()))),
        ("designId", json!("missing")), ("name", json!("  ")), ("name", json!("bad\nname")),
        ("name", json!("x".repeat(256))), ("data", json!("Zg===")), ("data", json!("aGVsbG8=")),
        ("data", json!(format!("{}=", args["data"].as_str().unwrap()))),
        ("data", json!(sheet_db::b64::encode(&bytes[..32]))),
        ("data", json!("file:///tmp/cover.png")), ("data", json!("https://example.invalid/cover.png")),
    ] {
        let mut invalid = args.clone();
        invalid[key] = value;
        let (message, err) = upload(&invalid);
        assert!(err, "{key}: {message}");
        assert!(!message.to_string().contains(args["data"].as_str().unwrap()));
    }
    db.set_archived(&design, true).unwrap();
    assert!(upload(&args).1);
    assert_eq!(db.asset_stamp().unwrap(), stamp);
}

#[test]
fn mcp_export_design_is_not_read_only() {
    let input = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let mut output = Vec::new();
    crate::serve_stdio(":memory:".into(), Default::default(), &input[..], &mut output).expect("tools/list");
    let reply: Value = serde_json::from_slice(&output).expect("JSON");
    let tool = reply["result"]["tools"].as_array().expect("tools").iter()
        .find(|t| t["name"] == "exportDesign").expect("exportDesign");
    assert_ne!(tool["annotations"]["readOnlyHint"], true, "path writes a file");
}

#[test]
fn mcp_export_design_only_replaces_confirmed_files() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("page.html");
    std::fs::write(&path, "original").expect("existing file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("set 0644");
    }
    let db = sheet_db::Db::in_memory().expect("db");
    let design = db.create("Page").expect("design").id;
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let mut args = json!({"designId":design,"format":"html","path":path});
    let export = |args: &Value| ctx.call("exportDesign", args).map_err(|e| e.0);
    assert!(export(&args).expect_err("no automatic overwrite").contains("confirmed"));
    assert_eq!(std::fs::read_to_string(&path).expect("unchanged"), "original");
    args["confirmed"] = json!(true);
    assert_eq!(export(&args).expect("approved export")["path"], json!(path));
    assert!(std::fs::read_to_string(&path).expect("saved").contains("<html"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777, 0o644, "confirmed overwrite must preserve file mode");
        let probe = dir.path().join("umask-probe.html");
        std::fs::write(&probe, "probe").expect("probe");
        let fresh = dir.path().join("fresh.html");
        assert_eq!(export(&json!({"designId":design,"format":"html","path":fresh})).expect("fresh export")["path"], json!(fresh));
        assert_eq!(
            std::fs::metadata(&fresh).expect("fresh meta").permissions().mode() & 0o777,
            std::fs::metadata(&probe).expect("probe meta").permissions().mode() & 0o777,
            "new export should match default umask mode"
        );
    }
    let inline = export(&json!({"designId":design,"format":"html","path":null})).expect("null path returns inline");
    assert!(inline["data"].as_str().unwrap_or("").contains("<html"));
    assert!(export(&json!({"designId":design,"format":"html","path":""})).expect_err("empty path").contains("omit `path`"));
}

#[test]
fn mcp_export_design_images_reject_host_paths_and_resolve_assets_and_data() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("local.png");
    image::RgbImage::from_pixel(2, 3, image::Rgb([255, 0, 0])).save(&path).expect("local PNG");
    let png = std::fs::read(&path).expect("PNG bytes");
    let data = format!("data:image/png;base64,{}", crate::base64_encode(&png));
    for db in [sheet_db::Db::in_memory().expect("memory"), sheet_db::Db::open(&dir.path().join("sheet.db")).expect("disk")] {
        let design = db.create("Photo").expect("design").id;
        let id = db.create_asset(Some(&design), "Photo", "image/png", &png).expect("asset");
        let html = format!("<img src='asset:{id}'><img src='{}'><img src='file://{}'>", path.display(), path.display());
        let doc = db.get(&design).expect("design").document;
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
        let doc = doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("apply").document;
        let images = crate::tools::design_images(&db, &std::sync::Arc::new(doc));
        let size = |src: &str| images.get(src).map(|(_, size)| size);
        assert_eq!(size(&format!("/api/asset/{id}")), Some((2., 3.)));
        assert_eq!(size(&data), Some((2., 3.)));
        let path = path.to_str().expect("path");
        assert_eq!([size(path), size(&format!("file://{path}"))], [None, None]);
    }
}

#[test]
fn mcp_export_and_comment_layout_never_open_host_images() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("local.png");
    image::RgbImage::new(8, 8).save(&path).expect("local PNG");
    let db = sheet_db::Db::in_memory().expect("db");
    let design = db.create("Layout").expect("design").id;
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let html = format!(r#"<style>:root{{--ink:blue}} @container (min-width:20px) {{p{{font-size:16px}}}}</style>
        <div style="width:100px;container-type:inline-size"><img src="{}"><p data-name="Title">Title</p></div>"#, path.display());
    let written = call("writeHtml", json!({"html":html}));
    let title = &written["namedIds"]["Title"];
    let (comment, anchor) = sheet_render::Images::external(|| call("createComment", json!({"nodeId":title,"body":"Title"})));
    let (_, crop) = sheet_render::Images::external(|| call("getCommentContext", json!({"threadId":comment["id"]})));
    let (_, fonts) = sheet_render::Images::external(|| call("exportDesign", json!({"format":"html"})));
    let (_, text) = sheet_render::Images::external(|| call("styleTextRange", json!({
        "nodeId":title,"start":0,"end":2,"color":"var(--ink)","idempotencyKey":"color","expectedRevision":written["revision"]
    })));
    assert_eq!([anchor, crop, fonts, text], [false; 4]);
}

#[test]
fn mcp_export_design_reports_only_visible_omissions_inline_and_on_disk() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("private.png");
    image::RgbImage::from_pixel(16, 16, image::Rgb([255, 0, 0])).save(&path).expect("local PNG");
    let db = sheet_db::Db::open(&dir.path().join("sheet.db")).expect("db");
    let design = db.create("Photo").expect("design").id;
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let html = format!(r#"<div style="width:48px;height:16px;display:flex">
        <img data-name="Photo" style="width:16px;height:16px" src="{}">
        <div data-name="Cover" style="width:16px;height:16px;background-image:url('file://{}')"></div>
        <img data-name="Lost" style="width:16px;height:16px" src="asset:missing?private">
        <img style="display:none" src="asset:hidden"></div>"#, path.display(), path.display());
    let written = call("writeHtml", json!({"html":html}));
    let root = &written["rootIds"][0];
    let expected = [("Photo", "blocked"), ("Cover", "blocked"), ("Lost", "missing")];
    for (format, mime) in [("png", "image/png"), ("jpg", "image/jpeg"), ("webp", "image/webp")] {
        let mut args = json!({"rootId":root,"format":format});
        let inline = call("exportDesign", args.clone());
        let blocks = &inline[crate::tools::CONTENT_KEY];
        let meta: Value = serde_json::from_str(blocks[1]["text"].as_str().expect("metadata")).expect("JSON");
        if format == "png" {
            let png = crate::base64_decode(blocks[0]["data"].as_str().expect("image")).expect("base64");
            let pixels = image::load_from_memory(&png).expect("decode PNG").into_rgb8();
            assert_ne!(pixels.get_pixel(8, 8).0, [255, 0, 0], "the host PNG must not be painted");
        }
        assert_eq!(meta["mimeType"], mime);
        assert_eq!(meta["complete"], false, "{meta}");
        assert!(meta.get("limitation").is_none());
        assert!(!meta.to_string().contains("private"));
        let skipped = meta["skippedImages"].as_array().expect("diagnostics");
        assert_eq!(skipped.len(), expected.len(), "{meta}");
        for (name, reason) in expected {
            assert!(skipped.contains(&json!({"nodeId":written["namedIds"][name],"reason":reason})), "{meta}");
        }
        args["path"] = json!(dir.path().join(format!("out.{format}")));
        let saved = call("exportDesign", args);
        assert_eq!(saved["complete"], false);
        assert_eq!(saved["skippedImages"], meta["skippedImages"]);
    }
}

#[test]
fn mcp_export_design_matches_screenshot_when_blur_needs_a_gpu() {
    let db = sheet_db::Db::in_memory().expect("db");
    let design = db.create("Blur").expect("design").id;
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let written = ctx.call("writeHtml", &json!({"designId":design,
        "html":"<div style='width:64px;height:64px;background:white'><div style='width:32px;height:32px;background:blue;filter:blur(8px)'></div></div>"
    })).unwrap_or_else(|e| panic!("{}", e.0));
    let metadata = |name| {
        let mut args = json!({"designId":design,"rootId":written["rootIds"][0]});
        if name == "exportDesign" { args["format"] = json!("png"); }
        let result = ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0));
        serde_json::from_str::<Value>(result[crate::tools::CONTENT_KEY][1]["text"].as_str().expect("metadata")).expect("JSON")
    };
    let screenshot = metadata("getWebScreenshot");
    let export = metadata("exportDesign");
    assert_eq!(export["complete"], screenshot["complete"], "{screenshot}");
    assert_eq!(export["skippedImages"], json!([]));
    assert_eq!(export.get("limitation"), screenshot.get("limitation"));
    if screenshot["complete"] == false {
        assert!(export["limitation"].is_string());
    }
}

#[test]
fn screenshots_and_image_exports_render_the_design() {
    let dir = tempfile::tempdir().expect("test directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), crate::Presence::default()).expect("server starts");
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "codex" }, "capabilities": {} } }));
    let (created, _) = call(addr, &sid, "createDesign", json!({ "name": "Shot Me" }));
    let design = created["id"].as_str().unwrap_or("").to_owned();
    let (frame, err) = call(addr, &sid, "createFrame", json!({ "designId": design, "width": 320, "height": 200 }));
    assert!(!err, "{frame}");
    let frame_id = frame["frameId"].as_str().unwrap_or("").to_owned();

    let (_, r) = post(addr, Some(&sid), &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "getWebScreenshot", "arguments": { "designId": design, "rootId": frame_id, "pixelRatio": 2 } } }));
    assert_eq!(r.pointer("/result/isError"), Some(&json!(false)), "{r}");
    assert_eq!(r.pointer("/result/content/0/type").and_then(Value::as_str), Some("image"));
    let png = r.pointer("/result/content/0/data").and_then(Value::as_str).and_then(crate::base64_decode).unwrap_or_default();
    assert_eq!(&png[1..4], b"PNG");
    let meta: Value = serde_json::from_str(r.pointer("/result/content/1/text").and_then(Value::as_str).unwrap_or("")).unwrap_or(Value::Null);
    assert_eq!((meta["width"].as_u64(), meta["height"].as_u64()), (Some(640), Some(400)));

    // Image exports come back as an image block, never as base64 text the model must read.
    let (_, r) = post(addr, Some(&sid), &json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "exportDesign", "arguments": { "designId": design, "format": "jpg" } } }));
    assert_eq!(r.pointer("/result/content/0/type").and_then(Value::as_str), Some("image"), "{r}");
    assert_eq!(r.pointer("/result/content/0/mimeType").and_then(Value::as_str), Some("image/jpeg"));
    let jpg = r.pointer("/result/content/0/data").and_then(Value::as_str).and_then(crate::base64_decode).unwrap_or_default();
    assert_eq!(jpg[..2], [0xFF, 0xD8]);
    let meta: Value = serde_json::from_str(r.pointer("/result/content/1/text").and_then(Value::as_str).unwrap_or("")).unwrap_or(Value::Null);
    assert_eq!(meta["filename"], json!("shot-me.jpg"));

    let (_, r) = post(addr, Some(&sid), &json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "exportDesign", "arguments": { "designId": design, "rootId": frame_id, "format": "webp" } } }));
    assert_eq!(r.pointer("/result/content/0/type").and_then(Value::as_str), Some("image"), "{r}");
    assert_eq!(r.pointer("/result/content/0/mimeType").and_then(Value::as_str), Some("image/webp"));
    let webp = r.pointer("/result/content/0/data").and_then(Value::as_str).and_then(crate::base64_decode).unwrap_or_default();
    assert_eq!((&webp[..4], &webp[8..12]), (&b"RIFF"[..], &b"WEBP"[..]));
    let meta: Value = serde_json::from_str(r.pointer("/result/content/1/text").and_then(Value::as_str).unwrap_or("")).unwrap_or(Value::Null);
    assert_eq!(meta["filename"], json!("shot-me.webp"));
    assert_eq!((meta["width"].as_u64(), meta["height"].as_u64()), (Some(320), Some(200)));

    let (written, err) = call(addr, &sid, "writeHtml", json!({ "designId": design, "html": "<div style='width:80px;height:40px'><div style='width:40px;height:40px;background:#f00'></div></div>" }));
    assert!(!err, "{written}");
    let path = dir.path().join("out.webp");
    let (saved, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "rootId": written["rootIds"][0], "format": "webp", "path": path }));
    assert!(!err, "{saved}");
    assert_eq!(saved["mimeType"], json!("image/webp"));
    let bytes = std::fs::read(path).expect("saved WebP");
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::WebP).expect("decode WebP").into_rgba8();
    assert_eq!((image.get_pixel(10, 20).0[3], image.get_pixel(70, 20).0[3]), (255, 0), "the empty half stays transparent");

    let path = dir.path().join("out.html");
    let (saved, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "html", "path": path }));
    assert!(!err && saved.get("data").is_none(), "{saved}");
    assert!(std::fs::read_to_string(path).expect("saved HTML").contains("<html"));

    let (relative, err) = call(addr, &sid, "exportDesign", json!({ "designId": design, "format": "html", "path": "out.html" }));
    assert!(err, "relative paths are refused ({relative})");

    let (missing, err) = call(addr, &sid, "getWebScreenshot", json!({ "designId": design, "rootId": "nope" }));
    assert!(err, "{missing}");
}

#[test]
fn new_frames_clear_a_css_sized_card_and_each_other() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "frames".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Card").expect("design").id;
    let tool = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let card = tool("writeHtml", json!({"html":"<style>.card{width:380px;height:220px;padding:32px}</style><article class='card'>Card</article>"}));
    let original = db.get(&design).expect("card").document;
    let system = tool("createFrame", json!({"name":"Design system","width":900,"height":640}));
    tool("writeHtml", json!({"parentId":system["frameId"],"html":"<h1>Design system</h1>"}));
    let examples = tool("writeHtml", json!({"html":"<main style='position:relative;width:720px;height:600px'>Examples</main>"}));
    let variant = tool("editLayer", json!({"nodeId":card["rootIds"][0],"action":"clone","expectedRevision":examples["revision"]}));
    let shell = tool("writeHtml", json!({"html":"<section style='width:800px'></section>"}));
    tool("writeHtml", json!({"parentId":shell["rootIds"][0],"html":"<div style='height:500px'>More examples</div>"}));
    let doc = db.get(&design).expect("frames").document;
    let card = card["rootIds"][0].as_str().expect("card");
    assert_eq!(doc.node_html(card), original.node_html(card));
    let (_, layout) = sheet_render::lay_out(&doc, &None, &Default::default());
    let ids = [
        card, system["frameId"].as_str().expect("system"), examples["rootIds"][0].as_str().expect("examples"),
        variant["rootIds"][0].as_str().expect("variant"), shell["rootIds"][0].as_str().expect("shell"),
    ];
    for (i, id) in ids.iter().enumerate() {
        assert!(doc.roots.iter().any(|root| root == id));
        let [x, y, w, h] = layout.boxes[layout.by_node[*id]].rect;
        for other in &ids[..i] {
            let [a, b, c, d] = layout.boxes[layout.by_node[*other]].rect;
            assert!(x >= a + c || a >= x + w || y >= b + d || b >= y + h,
                "frames overlap: {id} at {x},{y} ({w}×{h}) and {other} at {a},{b} ({c}×{d})");
        }
    }
}

#[test]
fn automatically_placed_html_clears_existing_in_flow_content() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "frames".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Card").expect("design").id;
    for html in [
        "<article style='position:static;width:420px;height:250px'>Card</article>",
        "<section style='width:900px;height:620px;margin:12px'>Design system</section>",
    ] {
        ctx.call("writeHtml", &json!({"designId":design,"html":html})).unwrap_or_else(|e| panic!("{}", e.0));
    }
    let doc = db.get(&design).expect("frames").document;
    let (_, layout) = sheet_render::lay_out(&doc, &None, &Default::default());
    let rect = |i: usize| layout.boxes[layout.by_node[&doc.roots[i]]].rect;
    assert_eq!(rect(0), [0., 0., 420., 250.]);
    assert_eq!(rect(1), [0., 298., 900., 620.]);
}

#[test]
fn frame_coordinates_can_pin_either_axis_or_both_on_an_open_page() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "frames".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Grid").expect("design").id;
    assert!(ctx.call("createFrame", &json!({"designId":design,"top":"120px"})).is_err());
    assert_eq!(db.revision(&design).expect("unchanged"), Some(0));
    let frame = |mut args: Value| {
        args["designId"] = json!(design);
        args["width"] = json!(320);
        args["height"] = json!(200);
        let result = ctx.call("createFrame", &args).unwrap_or_else(|e| panic!("{}", e.0));
        let x = result["left"].as_f64().expect("left");
        let y = result["top"].as_f64().expect("top");
        let doc = db.get(&design).expect("stored").document;
        let e = doc.element(result["frameId"].as_str().expect("frame")).expect("frame");
        assert_eq!(e.styles["left"], sheet_model::frames::px(x));
        assert_eq!(e.styles["top"], sheet_model::frames::px(y));
        (x, y)
    };
    assert_eq!(frame(json!({"left":-450.5,"top":-200})), (-450.5, -200.));
    let first = db.get(&design).expect("first").document;
    let (_, layout) = sheet_render::lay_out(&first, &None, &Default::default());
    let [_, _, right, bottom] = layout.boxes[layout.by_node[&first.roots[0]]].hit_bounds;
    // Explicit offsets retain fractions. Clearance starts at the rendered pixel edge.
    let gap = sheet_model::frames::FRAME_GAP;
    assert_eq!(frame(json!({"left":-450.5})), (-450.5, f64::from(bottom) + gap));
    assert_eq!(frame(json!({"top":-200})), (f64::from(right) + gap, -200.));
    assert_eq!(frame(json!({"left":-440,"top":-190})), (-440., -190.));
    let page = ctx.call("createPage", &json!({"designId":design,"open":true})).unwrap_or_else(|e| panic!("{}", e.0));
    let on_page = json!({"pageId":page["pageId"]});
    assert_eq!(frame(on_page.clone()), (80., 80.));
    assert_eq!(frame(on_page.clone()), (448., 80.));
    assert_eq!(frame(on_page.clone()), (80., 328.));
    assert_eq!(frame(on_page), (448., 328.));
}

#[test]
fn multi_root_writes_use_free_rows_on_a_bounded_page_or_fail_atomically() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "frames".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Variants").expect("design").id;
    let page = ctx.call("createPage", &json!({"designId":design,"width":500,"height":400})).unwrap_or_else(|e| panic!("{}", e.0));
    let write = |html| ctx.call("writeHtml", &json!({"designId":design,"pageId":page["pageId"],"html":html}));
    let result = write("<style>.tile{width:220px;height:170px}.anchor{left:268px;top:0}</style>
        <div class='tile'/><div class='tile'/><div class='tile' style='position:absolute;left:0'/>
        <div class='tile anchor' style='position:absolute'/>").unwrap_or_else(|e| panic!("{}", e.0));
    let doc = db.get(&design).expect("stored").document;
    let page = page["pageId"].as_str().expect("page").to_owned();
    let (_, layout) = sheet_render::lay_out(&doc, &Some(page), &Default::default());
    let boxes: Vec<_> = result["rootIds"].as_array().expect("roots").iter()
        .map(|id| layout.boxes[layout.by_node[id.as_str().expect("tile")]].rect).collect();
    assert_eq!(boxes, [[0., 218., 220., 170.], [268., 218., 220., 170.], [0., 0., 220., 170.], [268., 0., 220., 170.]]);
    assert!(write("<style>div{color:red}</style><div class='tile'/>").is_err());
    assert_eq!(db.get(&design).expect("unchanged").document, doc);
}

#[test]
fn legacy_deep_design_can_be_inspected_and_repaired_without_rendering() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "repair".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Legacy").expect("design").id;
    let mut doc = db.get(&design).expect("read").document;
    doc.roots.push("0".into());
    for i in 0..=sheet_model::MAX_ELEMENT_DEPTH {
        doc.nodes.insert(i.to_string(), sheet_model::Node::Element(sheet_model::ElementNode {
            id: i.to_string(), parent_id: i.checked_sub(1).map(|parent| parent.to_string()), order: 1.,
            namespace: sheet_model::Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default(),
        }));
    }
    let revision = db.save(&design, &doc, 0).expect("legacy row");
    let shared = crate::Shared::new(Default::default(), ctx.presence.clone());
    let lookup = |args| crate::tool_catalog::call(&shared, &ctx, "context", &args).0;
    let error = lookup(json!({"op":"listDesigns","name":"Legacy"})).expect_err("cannot outline a deep tree");
    assert!(error.0.contains("nested elements") && error.0.contains("listDesigns") && error.0.contains("omit `name`"), "{}", error.0);
    let list = lookup(json!({"op":"listDesigns"})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(list[0]["id"], design);
    let read = ctx.call("getWebDocument", &json!({"designId":list[0]["id"],"nodeIds":["2"]})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(read["nodes"]["2"]["parentId"], "1");
    let apply = |id: &str, dry_run| ctx.call("applyWebTransaction", &json!({
        "designId":design,"expectedRevision":read["revision"],"dryRun":dry_run,
        "transaction":{"id":"repair","label":"Flatten","operations":[{"type":"node.move","id":id,"parentId":"0","order":2}]}
    }));
    assert!(apply("1", false).is_err());
    assert_eq!(apply("2", true).unwrap_or_else(|e| panic!("{}", e.0))["valid"], true);
    let error = ctx.call("applyWebTransaction", &json!({
        "designId":design,"expectedRevision":revision,"dryRun":true,"checkOverflowIn":"0",
        "transaction":{"id":"preview","label":"Flatten","operations":[{"type":"node.move","id":"2","parentId":"0","order":2}]}
    })).expect_err("cannot lay out the original deep tree");
    assert!(error.0.contains("nested elements"), "{}", error.0);
    assert!(db.snapshot_at(&design, revision).is_none());
    assert!(ctx.call("getWebScreenshot", &json!({"designId":design})).is_err());
    assert_eq!(apply("2", false).unwrap_or_else(|e| panic!("{}", e.0))["revision"], revision + 1);
    let repaired = db.get(&design).expect("reopens").document;
    assert_eq!(repaired.nodes["2"].parent_id(), Some("0"));
    assert_eq!(repaired.nodes.len(), doc.nodes.len());
}

#[test]
fn write_html_rejects_excessive_nesting_and_keeps_the_frame_renderable() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "depth".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Nested").expect("design").id;
    let frame = ctx.call("createFrame", &json!({"designId":design,"width":400,"height":300})).unwrap_or_else(|e| panic!("{}", e.0));
    let write = |depth| ctx.call("writeHtml", &json!({
        "designId":design, "parentId":frame["frameId"], "expectedRevision":frame["revision"],
        "html":format!("{}x{}", "<div>".repeat(depth), "</div>".repeat(depth)),
    }));
    for depth in [1500, sheet_model::MAX_ELEMENT_DEPTH] {
        let error = write(depth).expect_err("too deep inside the frame");
        assert!(error.0.contains("nested elements"), "{}", error.0);
        assert_eq!(db.revision(&design).expect("unchanged"), frame["revision"].as_i64());
    }
    let written = write(sheet_model::MAX_ELEMENT_DEPTH - 1).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(written["applied"], true);
    let shot = ctx.call("getWebScreenshot", &json!({"designId":design,"rootId":frame["frameId"]})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(shot[crate::tools::CONTENT_KEY][0]["type"], "image");
}

#[test]
fn write_html_resolves_bundled_icons_and_rejects_invalid_requests_atomically() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "icons".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Toolbar").expect("design").id;
    let write = |html, preview| ctx.call("writeHtml", &json!({"designId":design,"html":html,"preview":preview,"expectedRevision":0}));
    for (html, preview) in [
        ("<div/>", "invalid"), ("<div/><div/>", "final"), ("<style>p{color:blue}</style>", "frame"),
        ("<div><sheet-icon name='missing-icon-xyz'/></div>", "final"),
        ("<div><sheet-icon name='search'>lost</sheet-icon></div>", "frame"),
        ("<div><sheet-icon name='search' size='-1'/></div>", "frame"),
    ] {
        assert!(write(html, preview).is_err(), "{html}");
        assert_eq!(db.revision(&design).expect("unchanged"), Some(0));
    }
    let result = write("<div style='width:100px;height:60px'><sheet-icon name='search' size='18' class='mark' stroke-width='1.5'/></div>", "final")
        .unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(result["preview"]["complete"], true);
    let doc = db.get(&design).expect("read").document;
    let tree = doc.index();
    let id = &tree.children(&doc.roots[0])[0];
    let icon = doc.element(id).expect("icon");
    assert_eq!(icon.tag, "svg");
    assert_eq!(icon.attributes["width"], "18");
    assert_eq!(icon.attributes["stroke-width"], "1.5");
    assert_eq!(icon.attributes["class"], "mark");
    assert_eq!(sheet_icons::info(doc.nodes.get(id)), Some((sheet_icons::Library::Lucide, "Search".into())));
    assert!(!tree.children(id).is_empty());
    assert_eq!(result["nodes"], doc.nodes.len());
    assert!(!doc.portable_html().contains("sheet-icon"));
    assert!(ctx.call("styleIcon", &json!({"designId":design,"nodeId":id,"color":"#123456"})).is_ok());
}

#[test]
fn phosphor_icons_insert_restyle_and_import_in_a_variant() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "icons".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Phosphor").expect("create").id;
    let found = ctx.call("searchIcons", &json!({"query":"heart","variant":"duotone"})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(found[0]["name"], "Heart");
    assert!(found.as_array().expect("results").iter().all(|m| m["library"] == "phosphor"));
    let insert = |extra: Value| {
        let mut args = json!({"designId":design,"library":"phosphor","name":"heart"});
        args.as_object_mut().expect("object").extend(extra.as_object().expect("object").clone());
        ctx.call("insertIcon", &args).map_err(|e| e.0)
    };
    let id = insert(json!({"variant":"fill"})).expect("insert")["nodeId"].as_str().expect("id").to_owned();
    let variant = |id: &str| sheet_icons::variant(db.get(&design).expect("get").document.nodes.get(id));
    assert_eq!(variant(&id), sheet_icons::Variant::Fill);
    ctx.call("styleIcon", &json!({"designId":design,"nodeId":id,"variant":"duotone","color":"red"})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(variant(&id), sheet_icons::Variant::Duotone);
    assert!(insert(json!({"strokeWidth":2})).unwrap_err().to_string().contains("pass variant"));
    assert!(insert(json!({"variant":"heavy"})).unwrap_err().to_string().contains("`variant` must be"));
    assert!(insert(json!({"library":"lucide","variant":"fill"})).unwrap_err().to_string().contains("no fill variant"));
    ctx.call("writeHtml", &json!({"designId":design,"html":"<div><sheet-icon library='phosphor' name='heart' variant='bold'/></div>"})).unwrap_or_else(|e| panic!("{}", e.0));
    let doc = db.get(&design).expect("get").document;
    assert!(doc.nodes.values().any(|n| sheet_icons::is_icon(Some(n)) && sheet_icons::variant(Some(n)) == sheet_icons::Variant::Bold));
}

#[test]
fn moni73_insert_icon_rejects_out_of_range_size() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "icons".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Icons").expect("design").id;
    let inserted = ctx.call("insertIcon", &json!({
        "designId":design, "library":"lucide", "name":"heart", "size":18,
    })).unwrap_or_else(|e| panic!("{}", e.0));
    let id = inserted["nodeId"].as_str().expect("id").to_owned();
    let before = db.get(&design).expect("get").document;
    for (args, message) in [
        (json!({"size": -3}), "`size`"),
        (json!({"size": 0}), "`size`"),
        (json!({"size": 2049}), "`size`"),
        (json!({"strokeWidth": -1}), "`strokeWidth`"),
        (json!({"strokeWidth": 12}), "`strokeWidth`"),
        (json!({"color": "not a color;}"}), "`color`"),
        (json!({"color": false}), "`color`"),
        (json!({"color": 123}), "`color`"),
        (json!({"color": ""}), "`color`"),
    ] {
        let mut insert = json!({"designId":design, "library":"lucide", "name":"heart"});
        insert.as_object_mut().expect("object").extend(args.as_object().expect("object").clone());
        let error = ctx.call("insertIcon", &insert).err().unwrap_or_else(|| panic!("insertIcon accepted {args}")).0;
        assert!(error.contains(message), "{error}");
        let mut style = json!({"designId":design, "nodeId":id});
        style.as_object_mut().expect("object").extend(args.as_object().expect("object").clone());
        let error = ctx.call("styleIcon", &style).err().unwrap_or_else(|| panic!("styleIcon accepted {args}")).0;
        assert!(error.contains(message), "{error}");
    }
    let after = db.get(&design).expect("get").document;
    assert_eq!(after.nodes.len(), before.nodes.len());
    assert_eq!(after.element(&id).expect("icon").styles, before.element(&id).expect("icon").styles);
    assert_eq!(after.element(&id).expect("icon").attributes, before.element(&id).expect("icon").attributes);
    let icon = after.element(&id).expect("icon");
    assert_eq!(icon.styles.get("width").map(String::as_str), Some("18px"));
    assert_eq!(icon.attributes.get("stroke-width").map(String::as_str), Some("2"));
}

#[test]
fn moni73_style_icon_rejects_out_of_range_options() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "icons".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Icons").expect("design").id;
    let inserted = ctx.call("insertIcon", &json!({
        "designId":design, "library":"hugeicons", "name":"house-01", "size":24,
    })).unwrap_or_else(|e| panic!("{}", e.0));
    let id = inserted["nodeId"].as_str().expect("id").to_owned();
    let before = db.get(&design).expect("get").document;
    for (args, message) in [
        (json!({"size": -3}), "`size`"),
        (json!({"size": 2049}), "`size`"),
        (json!({"strokeWidth": -1}), "`strokeWidth`"),
        (json!({"strokeWidth": 12}), "`strokeWidth`"),
        (json!({"color": "not a color;}"}), "`color`"),
        (json!({"size": -3, "color": "#123456"}), "`size`"),
    ] {
        let mut style = json!({"designId":design, "nodeId":id});
        style.as_object_mut().expect("object").extend(args.as_object().expect("object").clone());
        let error = ctx.call("styleIcon", &style).err().unwrap_or_else(|| panic!("styleIcon accepted {args}")).0;
        assert!(error.contains(message), "{error}");
    }
    let after = db.get(&design).expect("get").document;
    assert_eq!(after.element(&id).expect("icon").styles, before.element(&id).expect("icon").styles);
    assert_eq!(after.element(&id).expect("icon").attributes, before.element(&id).expect("icon").attributes);
    assert!(ctx.call("styleIcon", &json!({"designId":design, "nodeId":id, "color":"#123456", "size":32, "strokeWidth":1.5})).is_ok());
    ctx.call("styleIcon", &json!({"designId":design, "nodeId":id, "color":"var(--ink)"})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(db.get(&design).expect("get").document.element(&id).expect("icon").styles.get("color").map(String::as_str), Some("var(--ink)"));
    assert!(ctx.call("styleIcon", &json!({"designId":design, "nodeId":id, "color":"var(bad)"})).is_err());
}

#[test]
fn moni73_insert_svg_rejects_out_of_range_options() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "icons".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let design = db.create("Svg").expect("design").id;
    let svg = "<svg viewBox='0 0 24 24'><path d='M1 1h2'/></svg>";
    for (extra, message) in [
        (json!({"size": -5}), "`size`"),
        (json!({"size": 2049}), "`size`"),
        (json!({"color": "not a color;}"}), "`color`"),
    ] {
        let mut args = json!({"designId":design, "svg":svg});
        args.as_object_mut().expect("object").extend(extra.as_object().expect("object").clone());
        let error = ctx.call("insertSvg", &args).err().unwrap_or_else(|| panic!("insertSvg accepted {extra}")).0;
        assert!(error.contains(message), "{error}");
    }
    assert_eq!(db.revision(&design).expect("unchanged"), Some(0));
    assert!(ctx.call("insertSvg", &json!({"designId":design, "svg":svg, "size":32, "color":"hsl(210 50% 40%)"})).is_ok());
}

#[test]
fn agents_can_compare_candidates_and_replace_a_selected_library_icon() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "icons".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |tool, args: Value| ctx.call(tool, &args).unwrap_or_else(|e| panic!("{}", e.0));
    let design = db.create("Controls").expect("create").id;
    let libraries = call("listIconLibraries", json!({}));
    assert_eq!(libraries.as_array().expect("families").len(), 3);
    assert_eq!(libraries[2]["variants"], json!(["thin","light","regular","bold","fill","duotone"]));
    let preview = call("previewIcons", json!({"icons":[
        {"library":"phosphor","name":"bookmark","variant":"regular"},
        {"library":"phosphor","name":"bookmark","variant":"fill"}
    ],"size":20}));
    let blocks = &preview[crate::tools::CONTENT_KEY];
    let png = crate::base64_decode(blocks[0]["data"].as_str().expect("image")).expect("base64");
    let pixels = image::load_from_memory(&png).expect("png").to_rgb8();
    assert_eq!((pixels.width(), pixels.height()), (176, 88));
    assert!(pixels.get_pixel(44, 37)[0] > 220 && pixels.get_pixel(132, 37)[0] < 40);
    assert!(ctx.call("previewIcons", &json!({"icons":[]})).is_err());
    assert!(ctx.call("previewIcons", &json!({"icons":[{"library":"lucide","name":"bell","variant":"fill"}]})).is_err());
    assert_eq!(db.revision(&design).expect("unchanged"), Some(0));
    let inserted = call("insertIcon", json!({"designId":design,"library":"lucide","name":"heart","color":"red","size":18}));
    let id = inserted["nodeId"].as_str().expect("id");
    let before = db.get(&design).expect("get").document;
    let mut swap = json!({"designId":design,"nodeId":id,"expectedRevision":1,"library":"phosphor","name":"bookmark","variant":"duotone"});
    assert!(ctx.call("replaceIcon", &swap).is_err());
    swap["confirmed"] = json!(true);
    let result = call("replaceIcon", swap.clone());
    assert_eq!(result["nodeId"], id);
    assert_eq!(result["revision"], 2);
    assert!(ctx.call("replaceIcon", &swap).is_err());
    let after = db.get(&design).expect("get").document;
    let svg = after.element(id).expect("same root");
    assert_eq!(svg.styles, before.element(id).expect("before").styles);
    assert_eq!(svg.attributes["viewBox"], "0 0 256 256");
    assert!(!svg.attributes.contains_key("stroke"));
    db.set_editor_focus(&sheet_db::EditorFocus { design_id:design, page_id:None, selection:vec![id.to_owned()] }).expect("focus");
    let selection = call("getSelection", json!({"compact":true}));
    assert_eq!(selection["selection"][0]["icon"], json!({"library":"phosphor","name":"Bookmark","variant":"duotone"}));
}

#[test]
fn inline_icons_keep_their_size_in_stretched_rows_and_headless_pngs() {
    let dir = tempfile::tempdir().expect("temp");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("icons.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let design = call(addr, &sid, "createDesign", json!({"name":"Icons"})).0["id"].clone();
    let frame = call(addr, &sid, "createFrame", json!({"designId":design,"width":240,"height":80})).0["frameId"].clone();
    let send = |name: &str, args: Value| post(addr, Some(&sid), &json!({
        "id":2, "method":"tools/call", "params":{"name":name,"arguments":args},
    })).1["result"]["content"].clone();
    let preview = send("writeHtml", json!({
        "designId":design, "parentId":frame, "preview":"final",
        "html":"<style>.large{width:36px;height:36px}</style><div style='display:flex;width:240px;height:24px;gap:8px;color:black'><sheet-icon name='heart' size='12'/><sheet-icon name='heart' size='18'/><sheet-icon name='heart'/><sheet-icon name='heart' size='18' class='large'/></div>"
    }));
    let shot = send("getWebScreenshot", json!({"designId":design,"rootId":frame}));
    assert_eq!(preview[1], shot[0]);
    let bytes = shot[0]["data"].as_str().and_then(crate::base64_decode).expect("PNG");
    let png = image::load_from_memory(&bytes).expect("image").to_rgb8();
    let mut widths = Vec::new();
    let mut width = 0;
    for x in 0..png.width() {
        if (0..png.height()).any(|y| png.get_pixel(x, y)[0] < 160) {
            width += 1;
        } else if width > 0 {
            widths.push(width);
            width = 0;
        }
    }
    assert_eq!(widths.len(), 4, "{widths:?}");
    for (ink, size) in widths.iter().zip([12, 18, 24, 36]) {
        assert!((size * 4 / 5..=size).contains(ink), "{widths:?}");
    }
}

#[test]
fn repeated_rows_resolve_each_icon_and_match_the_full_frame_pixels() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let a = db.create("Toolbar").expect("design").id;
    let b = db.create("Toolbar").expect("reference").id;
    let write = |id: &str, body: &str| ctx.call("writeHtml", &json!({
        "designId":id, "expectedRevision":0, "idempotencyKey":"toolbar", "preview":"final",
        "html":format!("<style>main{{display:flex;gap:12px;width:300px;height:80px}}button{{display:flex;align-items:center}}</style><main>{body}</main>"),
    })).map_err(|e| e.0);
    let template = "<button data-name='{0}' data-sheet-repeat='rows:Search|search;Save|bookmark'><sheet-icon name='{1}' size='18'/>{0}</button>";
    assert!(write(&a, &template.replace("bookmark", "no-such-glyph-xyz")).is_err());
    assert_eq!(db.revision(&a).expect("unchanged"), Some(0));
    let rows = write(&a, template).expect("rows");
    let full = write(&b, "<button data-name='Search'><sheet-icon name='search' size='18'/>Search</button><button data-name='Save'><sheet-icon name='bookmark' size='18'/>Save</button>").expect("reference");
    assert_eq!(rows["warnings"], json!([]));
    assert_eq!(rows["nodes"], full["nodes"]);
    assert_ne!(rows["namedIds"]["Save"], rows["namedIds"]["Search"]);
    assert_eq!(rows["finished"], true);
    assert_eq!(rows[crate::tools::CONTENT_KEY][1], full[crate::tools::CONTENT_KEY][1]);
    assert_eq!(db.get(&a).expect("document").document.portable_html(), db.get(&b).expect("reference").document.portable_html());
}

#[test]
fn writing_a_preset_matches_a_separate_frame_and_content_in_one_guarded_edit() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let shared = crate::Shared::new(Default::default(), ctx.presence.clone());
    let write = |args: Value| crate::tool_catalog::call(&shared, &ctx, "writeHtml", &args).0.map_err(|e| e.0);
    let id = db.create("Phone").expect("design").id;
    let old = db.create("Phone").expect("reference").id;
    let html = "<style>main{padding:62px 20px 34px;background:#ffeede}</style><main data-name='Body'>Hello</main><footer>More</footer>";
    let preset = "iPhone 18 Pro";
    let bar = json!({"tone":"dark","battery":62});
    let mut args = json!({"designId":id,"expectedRevision":0,"idempotencyKey":"screen","html":html,"preset":preset,"name":"Wallet","statusBar":bar});
    for (field, invalid) in [
        ("parentId", json!("missing")), ("replaceId", json!("missing")), ("pageId", json!("missing")),
        ("preset", json!("typo")), ("preset", json!("")), ("preset", json!(false)),
        ("statusBar", json!({"battery":101})), ("statusBar", Value::Null), ("preset", json!("Desktop")),
        ("html", json!("<style>p{color:red}</style>")), ("html", json!("<sheet-icon name='no-such-icon'/>")),
    ] {
        let mut bad = args.clone();
        bad[field] = invalid;
        assert!(write(bad).is_err());
        assert_eq!(db.revision(&id).expect("unchanged"), Some(0));
    }
    let receipt = write(args.clone()).expect("joint edit");
    assert_eq!(receipt["revision"], 1);
    assert_eq!(receipt["rootIds"][0], receipt["namedIds"]["Body"]);
    assert_eq!(receipt["rootIds"].as_array().expect("content").len(), 2);
    args["preview"] = json!("final");
    args["statusBar"] = json!({"battery":62,"tone":"dark"});
    let retry = write(args.clone()).expect("same key, add preview");
    assert_eq!(retry["duplicate"], true);
    assert_eq!(retry["finished"], true);
    assert_eq!(retry["preview"]["rootId"], receipt["frameId"]);
    let frame = ctx.call("createFrame", &json!({"designId":old,"preset":preset,"name":"Wallet","statusBar":bar})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(receipt["device"], frame["device"]);
    let reference = write(json!({"designId":old,"parentId":frame["frameId"],"html":html,"preview":"final"})).expect("reference");
    assert_eq!(retry[crate::tools::CONTENT_KEY][1], reference[crate::tools::CONTENT_KEY][1]);
    let doc = db.get(&id).expect("saved").document;
    let other = db.get(&old).expect("reference").document;
    assert_eq!(doc.roots, [receipt["frameId"].as_str().expect("frame")]);
    assert_eq!(doc.element(&doc.roots[0]).expect("frame").attributes, other.element(&other.roots[0]).expect("frame").attributes);
    assert_eq!(doc.nodes.len(), other.nodes.len());
    assert_eq!(doc.portable_html(), other.portable_html());
    assert_eq!(doc.to_css(), other.to_css());
    let mut other_bar = args.clone();
    other_bar["statusBar"] = json!({"tone":"light"});
    assert!(write(other_bar).is_err());
    args["preset"] = json!("Android");
    assert!(write(args.clone()).is_err(), "a different preset changes the retry intent");
    args["idempotencyKey"] = json!("second");
    assert_eq!(write(args).expect("stale")["reason"], "stale");
    assert_eq!(db.revision(&id).expect("no second insert"), Some(1));
}

#[test]
fn writing_a_preset_respects_page_bounds_and_never_ignores_frame_options() {
    let db = sheet_db::Db::in_memory().expect("db");
    let id = db.create("Variants").expect("design").id;
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let write = |mut args: Value| {
        args["designId"] = json!(id);
        args["html"] = json!("<style>p{color:red}</style><p>Content</p>");
        ctx.call("writeHtml", &args).map_err(|e| e.0)
    };
    assert!(write(json!({"name":"Unused"})).is_err());
    assert!(write(json!({"statusBar":{"tone":"light"}})).is_err());
    let page = ctx.call("createPage", &json!({"designId":id,"width":402,"height":874})).unwrap_or_else(|e| panic!("{}", e.0));
    let args = json!({"pageId":page["pageId"],"preset":"iPhone 18 Pro","cssScope":"local"});
    let first = write(args.clone()).expect("first frame");
    assert_eq!(first["revision"], 2);
    let saved = db.get(&id).expect("document").document;
    let frame = first["frameId"].as_str().expect("frame");
    let body = first["rootIds"][0].as_str().expect("body");
    assert_eq!(saved.nodes[frame].parent_id(), page["pageId"].as_str());
    assert_eq!(saved.nodes[body].parent_id(), Some(frame));
    assert!(saved.element(body).expect("content").attributes.keys().any(|k| k.starts_with("data-scope_")));
    assert!(write(args).is_err(), "the page is full");
    assert_eq!(db.get(&id).expect("unchanged").document, saved);
}

#[test]
fn write_html_previews_the_committed_frame_and_finishes_only_on_request() {
    let dir = tempfile::tempdir().expect("catalog");
    let presence = crate::Presence::default();
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), presence.clone()).expect("server");
    let sid = client(addr, "codex");
    let design = call(addr, &sid, "createDesign", json!({"name":"Preview"})).0["id"].as_str().expect("design").to_owned();
    let send = |name: &str, args: Value| post(addr, Some(&sid), &json!({
        "id":2, "method":"tools/call", "params":{"name":name,"arguments":args},
    })).1["result"].clone();
    let write = json!({
        "designId":design, "expectedRevision":0, "idempotencyKey":"first", "preview":"frame",
        "html":"<style>:root{--ink:#123456}main{background:var(--ink)}</style><main style='width:320px;height:200px'><section>Label</section></main>",
    });
    let result = send("writeHtml", write.clone());
    let read = |r: &Value| serde_json::from_str::<Value>(r["content"][0]["text"].as_str().expect("receipt")).expect("JSON");
    let receipt = read(&result);
    assert_eq!(receipt["applied"], true);
    assert_eq!(receipt["revision"], 1);
    let root = &receipt["rootIds"][0];
    assert_eq!(&receipt["preview"]["rootId"], root);
    assert_eq!(receipt["preview"]["complete"], true);
    assert_eq!(receipt["preview"]["width"], 320);
    assert_eq!(receipt["preview"]["height"], 200);
    assert_eq!(call(addr, &sid, "listVariables", json!({"designId":design})).0["variables"]["ink"], "#123456");
    let shot = send("getWebScreenshot", json!({"designId":design,"rootId":root}));
    assert_eq!(result["content"][1]["type"], "image");
    assert_eq!(result["content"][1], shot["content"][0]);
    let retry = send("writeHtml", write.clone());
    assert_eq!(read(&retry)["duplicate"], true);
    assert_eq!(retry["content"][1], result["content"][1]);
    assert_eq!(presence.in_design(&design, sheet_db::now_ms()).len(), 1);

    let finish = send("writeHtml", json!({
        "designId":design, "parentId":root, "expectedRevision":1,
        "html":"<p>One</p><p>Two</p>", "preview":"final",
    }));
    assert_eq!(&read(&finish)["preview"]["rootId"], root);
    assert_eq!(read(&finish)["revision"], 2);
    assert!(presence.in_design(&design, sheet_db::now_ms()).is_empty());
    let late = send("writeHtml", write);
    let duplicate = read(&late);
    assert_eq!(duplicate["duplicate"], true);
    assert_eq!(duplicate["currentRevision"], 2);
    assert_eq!(duplicate["preview"]["complete"], false);
    assert_eq!(late["content"].as_array().expect("no unrelated image").len(), 1);
    let stale = read(&send("writeHtml", json!({
        "designId":design, "expectedRevision":1, "html":"<div/>", "preview":"final",
    })));
    assert_eq!(stale["reason"], "stale");
    assert!(stale.get("preview").is_none());
    let incomplete = read(&send("writeHtml", json!({
        "designId":design, "parentId":root, "expectedRevision":2, "preview":"final",
        "html":"<img src='file:///PRIVATE' style='width:32px;height:32px'/>",
    })));
    assert_eq!(incomplete["applied"], true);
    assert_eq!(incomplete["preview"]["complete"], false);
    assert!(!incomplete.to_string().contains("PRIVATE"));
    assert_eq!(presence.in_design(&design, sheet_db::now_ms()).len(), 1);

    let mut multi = json!({"designId":design, "html":"<div/><div/>", "idempotencyKey":"pair"});
    assert_eq!(read(&send("writeHtml", multi.clone()))["revision"], 4);
    multi["preview"] = json!("final");
    let retry = read(&send("writeHtml", multi));
    assert_eq!(retry["duplicate"], true);
    assert_eq!(retry["preview"]["complete"], false);
    assert_eq!(retry["revision"], 4);
}

fn listed_tool(name: &str) -> &'static Value {
    crate::tool_catalog::listed().as_array().expect("listed tools").iter()
        .find(|tool| tool["name"] == name).unwrap_or_else(|| panic!("missing tool {name}"))
}

// Expected signatures, independent of discovery and routing. Keep this fixture
// about the public flat fields and access hints, not the catalog storage format.
fn expected_tools() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    include_str!("../tests/mcp_contract.txt").split("\n[").skip(1).map(|section| {
        let (header, signatures) = section.split_once('\n').expect("tool signatures");
        let (name, hints) = header.split_once(']').expect("tool header");
        (name, hints, signatures)
    })
}

fn signature(line: &str) -> (&str, &str) {
    let (op, rest) = line.split_once('(').expect("operation signature");
    let (fields, _) = rest.split_once(')').expect("signature fields");
    (op, fields)
}

#[test]
fn every_native_operation_is_served() {
    let db = sheet_db::Db::in_memory().unwrap_or_else(|e| panic!("db: {e}"));
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    for (_, _, signatures) in expected_tools() {
        for (op, _) in signatures.trim().lines().map(signature) {
            if let Err(e) = ctx.call(op, &json!({})) {
                assert!(!e.0.starts_with("There is no tool"), "{op} is listed but not served");
            }
        }
    }
}

#[test]
fn mcp_catalog_is_flat_compact_and_covers_each_operation() {
    use std::collections::BTreeSet;

    let input = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let mut output = Vec::new();
    crate::serve_stdio(":memory:".into(), Default::default(), &input[..], &mut output).expect("tools/list");
    let reply: Value = serde_json::from_slice(&output).expect("JSON");
    let tools = &reply["result"]["tools"];
    assert_eq!(tools, crate::tool_catalog::listed());
    assert_eq!(tools.as_array().expect("tools").len(), 19);
    assert_eq!(expected_tools().count(), 19);
    let bytes = serde_json::to_vec(tools).expect("serialize tools").len();
    // Scale the original 19,500-byte budget for 56 operations.
    const OPERATIONS: usize = 67;
    const BUDGET: usize = (19_500_usize * OPERATIONS).div_ceil(56);
    assert!(bytes <= BUDGET, "compact tools/list catalog is {bytes} bytes, budget is {BUDGET}");

    let fields = |csv: &'static str| csv.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for (name, hints, signatures) in expected_tools() {
        assert!(groups.insert(name), "duplicate fixture tool {name}");
        let tool = listed_tool(name);
        assert!(tool.get("operations").is_none(), "private routing metadata leaked for {name}");
        for hint in ["readOnlyHint", "destructiveHint"] {
            assert_eq!(tool["annotations"][hint] == true, hints.split_whitespace().any(|h| h == hint), "{name}: {hint}");
        }
        let schema = &tool["inputSchema"];
        let props = schema["properties"].as_object().expect("properties");
        assert_eq!(schema["type"], "object", "{name}");
        assert_eq!(schema["additionalProperties"], false, "{name}");
        let ops: Vec<_> = signatures.trim().lines().map(signature).collect();
        let grouped = ops.len() > 1;
        let mut keys = BTreeSet::new();
        if grouped {
            assert_eq!(schema["required"], json!(["op"]), "{name}");
            assert_eq!(props["op"]["type"], "string", "{name}");
            let options = props["op"]["enum"].as_array().expect("op enum");
            assert_eq!(options.len(), ops.len(), "{name}");
            let advertised: BTreeSet<_> = options.iter().map(|op| op.as_str().expect("string op")).collect();
            assert_eq!(advertised, ops.iter().map(|(op, _)| *op).collect::<BTreeSet<_>>(), "{name}");
            keys.insert("op");
        } else {
            assert_eq!(ops[0].0, name);
            assert!(!props.contains_key("op"), "{name}");
        }
        for (op, csv) in ops {
            assert!(seen.insert(op), "duplicate operation {op}");
            let expected = fields(csv);
            keys.extend(expected.iter().copied().map(|key| key.trim_end_matches('?')));
            if grouped {
                let desc = tool["description"].as_str().expect("tool description");
                let prefix = format!("{op}(");
                let mut lines = desc.lines().map(str::trim).filter(|line| line.starts_with(prefix.as_str()));
                let (_, actual) = signature(lines.next().unwrap_or_else(|| panic!("missing signature for {name}/{op}")));
                assert!(lines.next().is_none(), "duplicate signature for {name}/{op}");
                let field_count = if actual.is_empty() { 0 } else { actual.split(',').count() };
                assert_eq!(field_count, expected.len(), "{name}/{op}: {actual}");
                assert_eq!(fields(actual), expected, "{name}/{op}");
            } else {
                let required: BTreeSet<_> = schema["required"].as_array().expect("required fields")
                    .iter().map(|k| k.as_str().expect("field name")).collect();
                let expected_required: BTreeSet<_> = expected.iter().copied().filter(|k| !k.ends_with('?')).collect();
                assert_eq!(required, expected_required, "{name}");
                assert_eq!(schema["required"].as_array().expect("required fields").len(), required.len(), "duplicate required field in {name}");
            }
        }
        assert_eq!(props.keys().map(String::as_str).collect::<BTreeSet<_>>(), keys, "{name}");
    }
    assert_eq!(seen.len(), OPERATIONS);
    let props = |name| &listed_tool(name)["inputSchema"]["properties"];
    assert_eq!(props("edit")["color"]["type"], "string");
    assert!(props("edit")["color"].get("pattern").is_none(), "icon colors are not limited to text-range colors");
    let insert = &listed_tool("insert")["inputSchema"];
    assert_eq!(insert["if"]["properties"]["op"]["const"], "captureWebsite");
    let viewport = &insert["then"]["properties"];
    assert_eq!(viewport["width"], json!({"type":"integer","minimum":320,"maximum":3840}));
    assert_eq!(viewport["height"], json!({"type":"integer","minimum":200,"maximum":3000}));
    for key in ["width", "height"] {
        assert_eq!(props("insert")[key]["type"], "number", "shaders can use fractions");
    }
    assert_eq!(props("catalog")["families"]["items"]["type"], "string");

    let libraries = json!(["hugeicons","lucide","phosphor"]);
    for tool in ["catalog", "insert", "replaceIcon"] {
        assert_eq!(props(tool)["library"]["enum"], libraries, "{tool}");
    }
    let variants = json!(["thin","light","regular","bold","fill","duotone"]);
    for tool in ["catalog", "insert", "edit", "replaceIcon"] {
        assert_eq!(props(tool)["variant"]["enum"], variants, "{tool}");
    }
    let icons = &props("catalog")["icons"];
    assert_eq!((icons["minItems"].as_u64(), icons["maxItems"].as_u64()), (Some(1), Some(12)));
    assert_eq!(icons["items"]["required"], json!(["library","name"]));
    assert_eq!(icons["items"]["properties"]["library"]["enum"], libraries);
    assert_eq!(icons["items"]["properties"]["variant"]["enum"], variants);
    assert_eq!(props("design")["statusBar"]["additionalProperties"], false);
    assert_eq!(props("edit")["checkOverflowIn"]["minLength"], 1);
    assert_eq!(props("stopSharing")["confirmed"]["const"], true);
    assert_eq!(listed_tool("uploadAsset")["annotations"], json!({
        "readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false
    }));
    assert_eq!(props("catalog")["format"]["enum"], json!(["tsx","effect-ui"]));
    assert_eq!(props("exportCode")["format"]["enum"], json!(["react","tailwind","effect-ui","three","expo"]));
    assert_eq!(props("exportCode")["language"]["enum"], json!(["tsx","jsx","effect-ui"]));
    assert_eq!(props("exportDesign")["format"]["enum"], json!(["html","tsx","jsx","effect-ui","three","expo","png","jpg","webp","svg","pdf","pdf-deck","json"]));
    let roots = &props("exportDesign")["rootIds"];
    assert_eq!((roots["minItems"].as_u64(), roots["maxItems"].as_u64()), (Some(1), Some(32)));
    assert_eq!(roots["items"]["anyOf"], json!([{"type":"string","minLength":1},{"type":"null"}]));
}

#[test]
fn hybrid_http_rejects_misrouted_and_ignored_fields_before_mutation() {
    let dir = tempfile::tempdir().expect("db directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let (_, list) = post(addr, Some(&sid), &json!({"id":2,"method":"tools/list"}));
    assert_eq!(&list["result"]["tools"], crate::tool_catalog::listed());
    let (design, failed) = mcp_call(addr, &sid, "design", json!({"op":"createDesign","name":"Hybrid"}));
    assert!(!failed, "{design}");
    let d = &design["id"];
    let (created, failed) = mcp_call(addr, &sid, "writeHtml", json!({"designId":d,"html":"<div>Hello</div>"}));
    assert!(!failed, "{created}");
    let node = &created["rootIds"][0];
    let document = || {
        let (doc, failed) = mcp_call(addr, &sid, "inspect", json!({"op":"getWebDocument","designId":d}));
        assert!(!failed, "{doc}");
        doc
    };
    let before = document();
    for (tool, args, expected) in [
        ("context", json!({"op":"deleteDesign","designId":d,"confirmed":true}), "standalone `deleteDesign`"),
        ("inspect", json!({"op":"setText","designId":d,"nodeId":node,"text":"wrong"}), "standalone `setText`"),
        ("inspect", json!({"op":"renameDesign","designId":d,"name":"wrong"}), "`design` with `op: \"renameDesign\"`"),
        ("inspect", json!({"designId":d}), "op"),
        ("inspect", json!({"op":["getTreeSummary"],"designId":d}), "op"),
        ("inspect", json!(["getTreeSummary"]), "object"),
        ("inspect", json!({"op":"getTreeSummary","args":{"designId":d}}), "top level"),
        ("inspect", json!({"op":"getWebHTML","designId":d,"nodeIds":[node]}), "nodeIds"),
        ("edit", json!({"op":"setVariables","designId":d,"variables":{"accent":"red"},"expectedRevision":0}), "expectedRevision"),
        ("design", json!({"op":"renameDesign","designId":d,"name":"wrong","confirmed":true}), "confirmed"),
        ("design", json!({"op":"renameDesign","designId":d}), "`name` is required"),
        ("deleteDesign", json!({"op":"deleteDesign","designId":d,"confirmed":true}), "op"),
        ("design", json!({"op":"stopSharing","designId":d,"confirmed":true}), "standalone `stopSharing`"),
        ("stopSharing", json!({"op":"stopSharing","designId":d,"confirmed":true}), "without `op`"),
        ("uploadAsset", json!({"designId":d,"name":"Cover","url":"https://example.invalid/cover.png"}), "does not accept `url`"),
        ("edit", json!({"op":"styleIcon","designId":d,"nodeId":node,"checkOverflowIn":node}), "does not accept `checkOverflowIn`"),
        ("design", json!({"op":"createPage","designId":d,"statusBar":{}}), "does not accept `statusBar`"),
        ("catalog", json!({"op":"listIconLibraries","variant":"fill"}), "does not accept `variant`"),
        ("insert", json!({"op":"insertUiKit","designId":d,"component":"button","registry":"@magicui"}), "does not accept `registry`"),
        ("insert", json!({"op":"captureWebsite","designId":d,"url":"file:///never-opened","width":4096}), "320"),
        ("insert", json!({"op":"captureWebsite","designId":d,"url":"file:///never-opened","height":4096}), "3000"),
        ("insert", json!({"op":"captureWebsite","designId":d,"url":"file:///never-opened","width":640.5}), "integer"),
        ("shareDesign", json!({"designId":d}), "`design` with `op: \"shareDesign\"`"),
        ("createDesign", json!({"name":"Legacy creation"}), "`design` with `op: \"createDesign\"`"),
        ("renameDesign", json!({"designId":d,"name":"Legacy rename"}), "`design` with `op: \"renameDesign\"`"),
        ("getWebDocument", json!({"designId":d}), "`inspect` with `op: \"getWebDocument\"`"),
    ] {
        let (error, failed) = mcp_call(addr, &sid, tool, args);
        assert!(failed && error.as_str().is_some_and(|e| e.contains(expected)), "{tool}: {error}");
    }
    let doc = document();
    assert_eq!(doc, before, "rejected requests must not change the document");
    assert_eq!(doc["revision"], created["revision"]);
    assert_eq!(doc["name"], "Hybrid");
    let (designs, failed) = mcp_call(addr, &sid, "context", json!({"op":"listDesigns"}));
    assert!(!failed, "{designs}");
    let designs = designs.as_array().expect("designs");
    assert_eq!(designs.len(), 1, "rejected requests must not create another design");
    assert_eq!(designs[0]["id"], *d);
    disconnect(addr, &sid);
}

#[test]
fn hybrid_dispatch_preserves_native_edit_and_comment_contracts() {
    let dir = tempfile::tempdir().expect("db directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let (design, failed) = mcp_call(addr, &sid, "design", json!({"op":"createDesign","name":"Board"}));
    assert!(!failed, "{design}");
    let design = &design["id"];
    let (built, failed) = mcp_call(addr, &sid, "design", json!({"op":"createFrame","designId":design,"width":240,"height":180}));
    assert!(!failed, "{built}");
    let (frame, revision) = (&built["frameId"], built["revision"].as_i64().expect("revision"));
    let tx = json!({"id":"recolor","label":"Recolor","operations":[
        {"type":"node.patch","id":frame,"patch":{"kind":"element","styles":{"color":"red"}}}
    ]});
    let mut args = json!({"op":"applyWebTransaction","designId":design,"expectedRevision":revision,"transaction":tx,"dryRun":true});
    let (dry, failed) = mcp_call(addr, &sid, "edit", args.clone());
    assert!(!failed && dry["valid"] == true && dry["revision"] == revision && dry["applied"] == false, "{dry}");
    args["dryRun"] = json!(false);
    args["expectedRevision"] = json!(revision - 1);
    let (stale, failed) = mcp_call(addr, &sid, "edit", args.clone());
    assert!(!failed && stale["reason"] == "stale", "{stale}");
    args["expectedRevision"] = json!(revision);
    let (saved, failed) = mcp_call(addr, &sid, "edit", args.clone());
    assert!(!failed && saved["applied"] == true && saved["revision"] == revision + 1, "{saved}");
    let (retry, failed) = mcp_call(addr, &sid, "edit", args);
    assert!(!failed && retry["duplicate"] == true && retry["revision"] == revision + 1, "{retry}");
    let (clone_error, failed) = mcp_call(addr, &sid, "edit", json!({
        "op":"editLayer","designId":design,"nodeId":frame,"action":"clone","targetId":frame,"expectedRevision":revision+1
    }));
    assert!(failed && clone_error.as_str().is_some_and(|s| s.contains("only for move")), "{clone_error}");
    let (comment, failed) = mcp_call(addr, &sid, "comment", json!({"op":"createComment","designId":design,"nodeId":frame,"body":"Review the color"}));
    assert!(!failed && comment["nodeId"] == *frame, "{comment}");
    let (threads, failed) = mcp_call(addr, &sid, "review", json!({"op":"listComments","designId":design,"nodeId":frame}));
    assert!(!failed && threads[0]["id"] == comment["id"], "{threads}");
    disconnect(addr, &sid);
}

#[test]
fn compact_name_lookup_lists_only_exact_active_matches_without_an_outline() {
    let db = sheet_db::Db::in_memory().expect("db");
    let shared = crate::Shared::new(Default::default(), Default::default());
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &shared.presence, screenshots: &shared.screenshots, pages: &shared.pages };
    let context = |args| crate::tool_catalog::call(&shared, &ctx, "context", &args).0.map_err(|e| e.0);
    let id = db.create("Studio").expect("blank").id;
    let list = || context(json!({"op":"listDesigns"})).expect("all");
    let named = || context(json!({"op":"listDesigns","name":"Studio"})).expect("named");
    let exact = || context(json!({"op":"listDesigns","name":"Studio","compact":true})).expect("filtered");
    assert_eq!(list()[0]["blank"], true);
    assert_eq!(named()["blank"], true);
    assert_eq!(exact()[0]["id"], id);
    assert!(list()[0]["next"].as_str().is_some_and(|s| s.contains("writeHtml")));
    assert!(context(json!({"op":"listDesigns","compact":"false","name":"Studio"})).is_err());
    db.create("Other").expect("unrelated");
    let second = db.create("Studio").expect("another").id;
    assert_eq!(named(), list());
    assert_eq!(exact().as_array().expect("both").len(), 2);
    assert_eq!(context(json!({"op":"listDesigns","name":"studio","compact":true})).expect("case"), json!([]));
    db.set_archived(&second, true).expect("archive");
    ctx.call("writeHtml", &json!({"designId":id,"html":"<main>Content</main>"})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(exact(), json!([{"id":id,"name":"Studio","revision":1}]));
    assert!(named()["outline"].as_str().is_some_and(|s| s.contains("Content")));
    assert!(named().get("blank").is_none());
    assert!(list().as_array().expect("all").iter().all(|d| d.get("next").is_none()));
}

#[test]
fn checking_icon_names_agrees_with_inline_icons_without_changing_search() {
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Test".into() };
    let shared = crate::Shared::new(Default::default(), Default::default());
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &shared.presence, screenshots: &shared.screenshots, pages: &shared.pages };
    let search = |mut args: Value| {
        args["op"] = json!("searchIcons");
        crate::tool_catalog::call(&shared, &ctx, "catalog", &args).0.map_err(|e| e.0)
    };
    let names = ["search", "ArrowRight", "not-an-icon-xyz", "arrow right", "arrow-right", "heart", "house"];
    for (library, variant) in [("lucide", "regular"), ("phosphor", "bold"), ("hugeicons", "regular")] {
        let misses = names.iter().filter(|n| sheet_icons::inline_icon(library, n, Some(variant)).is_none()).collect::<Vec<_>>();
        let checked = search(json!({"library":library,"variant":variant,"names":names})).expect("batch");
        assert_eq!(checked, json!({"missing":misses}));
    }
    assert_eq!(search(json!({"names":vec!["search"; 64]})).expect("all available"), json!({"missing":[]}));
    assert_eq!(search(json!({"library":"lucide","query":"play","limit":1})).expect("search")[0]["name"], "Play");
    for bad in [
        json!({"names":[]}), json!({"names":vec!["search"; 65]}), json!({"names":["search",null]}),
        json!({"names":[" "]}), json!({"names":["x".repeat(129)]}), json!({"names":"heart"}),
        json!({"names":["heart"],"query":"star"}), json!({"names":["heart"],"limit":1}),
        json!({"names":["heart"],"library":1}), json!({"names":["heart"],"variant":"bold"}),
    ] {
        assert!(search(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn hybrid_stdio_named_design_returns_outline_only_for_an_exact_unique_match() {
    let dir = tempfile::tempdir().expect("db directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let board = db.create("Board").expect("board").id;
    db.create("Other").expect("other board");
    db.create("Other").expect("duplicate name");
    let requests = [
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"claude-code"}}}),
        mcp_request(2, "writeHtml", json!({"designId":board,"html":"<div data-name='Panel'>A named board</div>"})),
        mcp_request(3, "context", json!({"op":"listDesigns","name":"Board"})),
        mcp_request(4, "context", json!({"op":"listDesigns","name":"board"})),
        mcp_request(5, "context", json!({"op":"listDesigns","name":"Other"})),
        mcp_request(6, "context", json!({"op":"listDesigns"})),
        mcp_request(7, "context", json!({"op":"listPages","designId":board})),
        mcp_request(8, "context", json!({"op":"listDesigns","name":17})),
    ];
    let input = requests.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    let mut output = Vec::new();
    crate::serve_stdio(path, Default::default(), input.as_bytes(), &mut output).expect("stdio");
    let replies: Vec<Value> = String::from_utf8(output).expect("UTF-8").lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC response")).collect();
    assert_eq!(replies.len(), requests.len());
    assert!(replies[0]["result"]["instructions"].as_str().is_some_and(|s| s.contains("op:\"listDesigns\"")));
    let result = |i: usize| -> Value {
        let reply = &replies[i]["result"];
        assert_eq!(reply["isError"], false, "{reply}");
        serde_json::from_str(reply["content"][0]["text"].as_str().expect("text block")).expect("JSON result")
    };
    let named = result(2);
    assert_eq!(named["designId"], board);
    assert_eq!(named["name"], "Board");
    assert_eq!(named["revision"], result(1)["revision"]);
    assert!(named["outline"].as_str().is_some_and(|s| s.contains("Panel")), "{named}");
    let all = result(5);
    assert_eq!(all.as_array().expect("list").len(), 3);
    assert_eq!(result(3), all, "miss returns the usual list rather than guessing");
    assert_eq!(result(4), all, "ambiguous results return the usual list");
    assert_eq!(result(6)["revision"], named["revision"]);
    assert_eq!(replies[7]["result"]["isError"], true);
}

#[test]
fn named_lookup_keeps_the_match_and_outline_on_one_snapshot() {
    let dir = tempfile::tempdir().expect("db directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let original = db.create("Board").expect("board").id;
    let replacement = db.create("Other").expect("other board").id;
    let presence = crate::Presence::default();
    let addr = crate::spawn("127.0.0.1:0", path.clone(), presence.clone()).expect("server");
    let sid = client(addr, "codex");

    // The presence notification runs after choosing the ID and before building the outline.
    let once = std::sync::Once::new();
    let (old, new) = (original.clone(), replacement.clone());
    presence.on_change(move || once.call_once(|| {
        let writer = sheet_db::Db::open_worker(&path).expect("writer");
        writer.rename(&old, "Renamed").expect("release name");
        writer.rename(&new, "Board").expect("reuse name");
        let doc = writer.get(&old).expect("renamed design").document;
        let plan = doc.import_html("<div>After rename</div>", sheet_model::html::Target::Append { parent: None }).expect("import");
        writer.apply(&old, 0, &sheet_model::Transaction::new("Edit", plan.operations), "other").expect("edit");
    }));

    let lookup = || mcp_call(addr, &sid, "context", json!({"op":"listDesigns","name":"Board"}));
    let (found, failed) = lookup();
    assert!(!failed, "{found}");
    assert_eq!(db.revision(&original).expect("edited"), Some(1));
    assert_eq!(found["designId"], original);
    assert_eq!(found["name"], "Board");
    assert_eq!(found["revision"], 0);
    assert_eq!(found["outline"], "");
    assert_eq!(lookup().0["designId"], replacement);
    disconnect(addr, &sid);
}

#[test]
fn stdio_rejects_legacy_direct_mcp_names_without_mutation() {
    let dir = tempfile::tempdir().expect("stdio database");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let board = db.create("Board").expect("board").id;
    let list = |id| mcp_request(id, "context", json!({"op":"listDesigns"}));
    let doc = |id| mcp_request(id, "inspect", json!({"op":"getWebDocument","designId":board}));
    let requests = [
        list(1),
        doc(2),
        mcp_request(3, "listDesigns", json!({"name":"Board"})),
        mcp_request(4, "createDesign", json!({"name":"Legacy creation"})),
        mcp_request(5, "renameDesign", json!({"designId":board,"name":"Legacy rename"})),
        mcp_request(6, "createFrame", json!({"designId":board,"width":240,"height":180})),
        list(7),
        doc(8),
    ];
    let input = requests.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    let mut output = Vec::new();
    crate::serve_stdio(path, Default::default(), input.as_bytes(), &mut output).expect("stdio");
    let replies: Vec<Value> = String::from_utf8(output).expect("UTF-8").lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC response")).collect();
    assert_eq!(replies.len(), requests.len());
    for (reply, request) in replies.iter().zip(&requests) {
        assert_eq!(reply["id"], request["id"]);
    }
    for (reply, request) in replies[2..6].iter().zip(&requests[2..6]) {
        let name = request["params"]["name"].as_str().expect("legacy tool name");
        let (error, failed) = call_result(reply);
        assert!(failed && error.as_str().is_some_and(|text| text.contains(name)), "{name}: {reply}");
    }
    for (first, last) in [(0, 6), (1, 7)] {
        let (before, failed) = call_result(&replies[first]);
        assert!(!failed, "{before}");
        let (after, failed) = call_result(&replies[last]);
        assert!(!failed, "{after}");
        assert_eq!(before, after, "legacy calls must not mutate the database");
    }
}

#[test]
fn stdio_uses_the_configured_library_and_rejects_stale_or_ambiguous_paths() {
    let dir = tempfile::tempdir().expect("library");
    let path = dir.path().join("Designs = 工作.db");
    let flag = format!("--database={}", path.display());
    assert!(crate::stdio_database(std::slice::from_ref(&flag)).is_err());
    assert!(!path.exists());
    sheet_db::Db::open(&path).expect("open database");
    let args = ["--stdio".into(), "--client=prime-agent".into(), flag.clone()];
    let (selected, db) = crate::stdio_database(&args).expect("active library");
    assert_eq!(selected, path);
    let design = db.create("Pinned").expect("create design");
    let reader = sheet_db::Db::open_worker(&path).expect("read library");
    assert_eq!(reader.get(&design.id).expect("design").summary.name, "Pinned");
    assert!(crate::stdio_database(&[flag.clone(), flag]).is_err());
    for invalid in ["--database", "--database=", "--database=relative.db"] {
        assert!(crate::stdio_database(&[invalid.into()]).is_err());
    }
}

#[test]
fn stdio_can_identify_prime_agent_despite_a_generic_client_name() {
    let dir = tempfile::tempdir().expect("stdio database");
    let input = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"mcp"}}}),
        mcp_request(2, "context", json!({"op":"listAgents","designId":"x"})),
    ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    let mut out = Vec::new();
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("library");
    let shared = crate::Shared::new(path, Default::default());
    crate::serve_stdio_as(&shared, &db, input.as_bytes(), &mut out, Some("prime-agent"));
    let replies = String::from_utf8(out).expect("stdout");
    let reply: Value = serde_json::from_str(replies.lines().nth(1).expect("list agents")).expect("response");
    let (agents, failed) = call_result(&reply);
    assert!(!failed, "{reply}");
    assert_eq!(agents["you"], "Prime");
}

#[test]
fn stdio_keeps_one_session_and_answers_line_by_line() {
    let dir = tempfile::tempdir().expect("stdio database");
    let _ = std::fs::create_dir_all(&dir);
    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" }, "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        mcp_request(2, "design", json!({"op":"createDesign","name":"Over stdio"})),
        mcp_request(3, "context", json!({"op":"listAgents","designId":"x"})),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    let mut out = Vec::new();
    let served = crate::serve_stdio(dir.path().join("sheet.db"), crate::Presence::default(), input.as_bytes(), &mut out);
    assert!(served.is_ok());
    let replies: Vec<Value> = String::from_utf8_lossy(&out).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    assert_eq!(replies.len(), 3, "the notification gets no reply");
    let expected = if cfg!(debug_assertions) { "sheet-dev" } else { "sheet" };
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], expected);
    assert_eq!(replies[1].pointer("/result/isError"), Some(&json!(false)), "{}", replies[1]);
    let you: Value = serde_json::from_str(replies[2].pointer("/result/content/0/text").and_then(Value::as_str).unwrap_or("{}")).unwrap_or(Value::Null);
    assert_eq!(you["you"], json!("Claude"), "the session from initialize names the agent: {you}");
}

#[test]
fn handoff_tokens_verify_typescript_signatures_and_expiry() {
    use hmac::Mac;

    let secret = "a-test-secret-of-plenty-of-characters";
    let (token, expires) = crate::handoff::create(secret, "design_1").expect("create token");
    assert!(expires > sheet_db::now_ms());
    let claims = crate::handoff::read(secret, &token).expect("read token");
    assert_eq!(claims.design_id, "design_1");
    assert!(crate::handoff::read("another-secret-of-enough-length!!", &token).is_none());
    assert!(crate::handoff::read(secret, &format!("{token}xx")).is_none());

    let sign_for = |draft: Value, owner, expires_at| {
        let claims = json!({
            "draftId": draft,
            "designId": "design_1",
            "userId": owner,
            "expiresAt": expires_at,
            "nonce": "d36e8f92-5468-475f-93db-ec14b6c5b8ac",
        });
        let payload = sheet_db::b64::encode_url(claims.to_string().as_bytes());
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC key");
        mac.update(payload.as_bytes());
        let sig = sheet_db::b64::encode_url(&mac.finalize().into_bytes());
        format!("{payload}.{sig}")
    };
    let sign = |owner, expires_at| sign_for(Value::Null, owner, expires_at);
    assert!(crate::handoff::read(secret, &sign_for(json!("draft_1"), "local", expires / 1_000)).is_none(), "an old draft link must not open the design");
    assert!(crate::handoff::read(secret, &sign("local", expires / 1_000)).is_some());
    assert!(crate::handoff::read(secret, &sign("local", 1)).is_none());
    assert!(crate::handoff::read(secret, &sign("someone-else", expires / 1_000)).is_none());
}

#[test]
fn handoff_http_serves_only_assets_referenced_by_its_design() {
    let dir = tempfile::tempdir().expect("data dir");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("database");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let design = db.create("Handed off").expect("design").id;
    let asset = db.create_asset(None, "Referenced", "image/png", b"asset bytes").expect("asset");
    let other = db.create_asset(None, "Unreferenced", "image/png", b"private bytes").expect("asset");
    let tx: sheet_model::Transaction = serde_json::from_value(json!({
        "id": "asset", "label": "Insert image", "operations": [{
            "type": "node.insert", "node": {
                "id": "photo", "kind": "element", "namespace": "html", "tag": "img",
                "parentId": null, "order": 1, "attributes": {"src": format!("/api/asset/{asset}")}
            }
        }]
    })).expect("transaction");
    db.apply(&design, 0, &tx, "test").expect("add asset");
    let (doc, _) = crate::tools::load(&db, &design).unwrap_or_else(|e| panic!("{}", e.0));
    let read = crate::tools::design_images(&db, &doc).asset_source();
    assert!(read(&other).is_none());
    assert_eq!(read(&asset).as_deref(), Some(b"asset bytes".as_slice()));

    let get = |path: &str| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").expect("request");
        let mut raw = String::new();
        stream.read_to_string(&mut raw).expect("read");
        raw
    };
    assert!(get("/api/handoff/nope.nope").starts_with("HTTP/1.1 404"));
    assert!(!dir.path().join("handoff.key").exists());
    let key = crate::handoff::secret(dir.path()).expect("key");
    assert_eq!(key, crate::handoff::secret(dir.path()).expect("reopen key"));

    let (token, _) = crate::handoff::create(&key, &design).expect("token");
    let raw = get(&format!("/api/handoff/{token}"));
    let (head, body) = raw.split_once("\r\n\r\n").expect("headers");
    assert!(head.starts_with("HTTP/1.1 200"), "{raw}");
    let payload: Value = serde_json::from_str(body).expect("payload JSON");
    assert_eq!(payload["schema"], "sheet.design-handoff");
    assert_eq!(payload["design"]["name"], "Handed off");
    assert_eq!(payload["design"]["revision"], 1);
    assert_eq!(payload["assets"].as_array().expect("asset list").len(), 1);
    assert_eq!(payload["assets"][0]["url"], format!("http://{addr}/api/handoff/{token}/asset/{asset}"));

    let raw = get(&format!("/api/handoff/{token}/asset/{asset}"));
    assert!(raw.starts_with("HTTP/1.1 200") && raw.ends_with("asset bytes"), "{raw}");
    assert!(get(&format!("/api/handoff/{token}/asset/{other}")).starts_with("HTTP/1.1 404"));
}

#[test]
fn frame_picker_server_placement_uses_the_rotated_monitor_stand() {
    use sheet_model::frames::{FRAME_GAP, FrameSpec, find_preset, frame_node_with_device};
    use sheet_model::{Document, Node, Operation, Transaction};
    let monitor = find_preset("iMac 24″").expect("monitor");
    let device = monitor.mockup().expect("hardware");
    let mut node = frame_node_with_device(FrameSpec {
        parent: None, order: 1., name: monitor.name, width: monitor.width, height: monitor.height, left: 100., top: 100.,
    }, Some(device));
    let Node::Element(frame) = &mut node else { panic!("frame element") };
    frame.styles.insert("transform-origin".into(), "0 0".into());
    frame.styles.insert("transform".into(), "rotate(-90deg)".into());
    let doc = Document::empty("d", "Display", 0.)
        .apply(&Transaction::new("Monitor", vec![Operation::NodeInsert { node }])).expect("insert").document;
    let (styled, layout) = sheet_render::lay_out(&doc, &None, &Default::default());
    let next = crate::presence::FramePlacement { width: 200., height: 100., left: None, top: Some(0.), outset: 0. };
    let (x, _) = next.position(&doc, &None, &styled, &layout).expect("horizontal slot");
    let [side, _, lower] = device.outsets(monitor.width, monitor.height);
    assert!((x - (100. + monitor.height + lower + FRAME_GAP)).abs() < 0.01);
    let below = crate::presence::FramePlacement { left: Some(100.), top: None, ..next };
    let (_, y) = below.position(&doc, &None, &styled, &layout).expect("vertical slot");
    assert!((y - (100. + side + FRAME_GAP)).abs() < 0.01);
}

#[test]
fn web_exports_keep_the_selected_page_and_embed_assets_across_formats() {
    let dir = tempfile::tempdir().expect("data dir");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("serve");
    let (sid, _) = post(addr, None, &json!({"id": 1, "method": "initialize", "params": {"clientInfo": {"name":"codex"}}}));
    let tool = |name: &str, args: serde_json::Value| {
        let (result, error) = call(addr, &sid, name, args);
        assert!(!error, "{name} failed: {result}");
        result
    };
    let d = tool("createDesign", json!({"name": "Untitled"}));
    assert!(d.get("openUrl").is_none() && d["openHint"].is_string());
    let design = d["id"].as_str().expect("design");
    let asset = db.create_asset(Some(design), "Poster", "image/png", b"image bytes").expect("asset");
    let html = format!(r#"<style>.poster{{background-image:url('/api/asset/{asset}')}}</style><div class="poster"><img src="/api/asset/{asset}" srcset="/api/asset/{asset} 1x, /api/asset/{asset} 2x"><p>Book a place</p></div>"#);
    let written = tool("writeHtml", json!({"designId":design,"html":html}));
    let selected = &written["rootIds"][0];
    let page = tool("createPage", json!({"designId": design,"name":"Print assets"}));
    let frame = tool("createFrame", json!({"designId": design, "pageId":page["pageId"], "preset":"Desktop"}));
    let frame_id = frame["frameId"].as_str().expect("frame");
    let doc = db.get(design).expect("read").document;
    let styles = &doc.element(frame_id).expect("placed").styles;
    assert_eq!((styles["left"].as_str(), styles["top"].as_str()), ("0px", "0px"));
    let (_, error) = call(addr, &sid, "createFrame", json!({"designId": design, "pageId":page["pageId"], "preset":"Desktop"}));
    assert!(error, "second frame would be clipped");
    let open = tool("createPage", json!({"designId": design,"open":true}));
    assert_eq!(open["bounded"], false);
    tool("createFrame", json!({"designId": design, "pageId":open["pageId"], "preset":"Desktop"}));
    let phone = tool("createFrame", json!({"designId": design, "pageId":open["pageId"], "preset":"iPhone 18 Pro"}));
    let doc = db.get(design).expect("read").document;
    let phone = doc.element(phone["frameId"].as_str().expect("phone id")).expect("phone");
    assert_eq!(phone.styles["container-type"], "inline-size");
    tool("renameDesign", json!({"designId":design, "name":"Offprint"}));
    let page_one = tool("exportDesign", json!({"designId": design,"format":"html"}));
    let text = page_one["data"].as_str().expect("HTML");
    assert!(text.contains("<title>Offprint</title>") && text.contains("Book a place") && !text.contains("Print assets"));
    assert_eq!(text.matches("data:image/png;base64,aW1hZ2UgYnl0ZXM=").count(), 4);
    assert!(text.contains(" 1x, data:image/png;base64,aW1hZ2UgYnl0ZXM= 2x"));
    let other = tool("exportDesign", json!({"designId": design, "rootId":page["pageId"], "format":"html"}));
    let text = other["data"].as_str().expect("page 2");
    assert!(text.contains("Print assets") && !text.contains("Book a place") && !text.contains("aW1hZ2UgYnl0ZXM="));
    for format in ["html", "tsx", "jsx", "effect-ui"] {
        let export = tool("exportDesign", json!({"designId":design, "rootId":selected, "format":format}));
        let file = export["data"].as_str().expect("source");
        assert!(file.contains("data:image/png;base64,") && !file.contains("/api/asset/"));
    }
    let module = tool("exportCode", json!({"designId":design,"rootId":selected}));
    assert!(module["code"].as_str().expect("default React module").contains("data:image/png;base64,"));
    for format in ["react", "effect-ui"] {
        let module = tool("exportCode", json!({"designId":design,"rootId":selected,"format":format}));
        assert!(module["code"].as_str().expect("module").contains("data:image/png;base64,"));
    }
    let (_, error) = call(addr, &sid, "exportDesign", json!({"designId":design,"rootId":"missing","format":"html"}));
    assert!(error);
    db.delete_asset(&asset).expect("simulate missing image");
    let (message, error) = call(addr, &sid, "exportDesign", json!({"designId":design,"format":"html"}));
    assert!(error && message.to_string().contains(&asset), "missing asset must be actionable: {message}");
    tool("exportDesign", json!({"designId":design, "rootId":page["pageId"], "format":"html"}));
}

#[test]
fn code_components_are_linked_reviewed_and_synced_over_mcp() {
    let db = sheet_db::Db::in_memory().expect("database");
    let agent = crate::Agent { chat: None, session: "components".into(), kind: crate::AgentKind::Other, name: "Test".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), pages: &Default::default(), agent: &agent, presence: &Default::default() };
    let design = db.create("Linked").expect("design").id;
    let call = |name: &str, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    };
    let initial = call("listComponents", json!({}));
    let module = r#"export function Tag({text,children}: {text: string; children?: ReactNode}) { return <div><span>{text}</span><i>{children}</i></div> }"#;
    let mut input = json!({ "expectedRevision": initial["revision"], "symbol":"Tag", "path":"src/Tag.tsx", "code":module });
    let created = call("importComponent", input.clone());
    input["expectedRevision"] = created["revision"].clone();
    let again = call("importComponent", input);
    assert_eq!(again["applied"], false);
    assert_eq!(again["componentId"], created["componentId"]);
    let placed = call("writeHtml", json!({"html":"<Tag text=\"One\"><b>Slot</b></Tag>"}));
    let state = call("getComponent", json!({"componentId": created["componentId"]}));
    assert_eq!(state["source"]["path"], "src/Tag.tsx");
    assert_eq!(state["uses"][0]["rootId"], placed["rootIds"][0]);
    let instance = &state["uses"][0]["id"];
    let caller = "function Home(){return <Tag text=\"One\"><b>Slot</b></Tag>}";
    let linked = call("linkComponentUsage", json!({"expectedRevision": placed["revision"], "instanceId":instance,
        "path":"Home.tsx","owner":"Home","code":caller}));
    let (_, full) = db.current_design(&design).expect("saved component");
    let label = full.nodes.iter().find(|(_, v)| matches!(v, sheet_model::Node::Text(t) if t.text == "One")).expect("label").0;
    let edit = call("setText", json!({"nodeId":label, "text":"Two"}));
    let details = call("getComponent", json!({"instanceId":instance}));
    assert_eq!(details["instance"]["props"]["text"], "Two");
    assert!(details["instance"]["slots"]["children"].is_string());
    let mut request = json!({"designId":design,"scope":"instance","instanceId":instance,"code":caller});
    let preview = call("previewComponentSync", request.clone());
    assert_eq!(preview["revision"], edit["revision"]);
    assert_eq!(preview["files"][0]["edits"][0]["before"], "text=\"One\"");
    assert_eq!(preview["files"][0]["edits"][0]["after"], "text=\"Two\"");
    request["previewId"] = preview["previewId"].clone();
    request["expectedRevision"] = edit["revision"].clone();
    request["appliedFiles"] = json!({"Home.tsx":caller.replace("One","Two")});
    assert!(ctx.call("confirmComponentSync", &request).is_err());
    request["confirmed"] = json!(true);
    let mut stale = request.clone();
    stale["expectedRevision"] = linked["revision"].clone();
    assert!(ctx.call("confirmComponentSync", &stale).is_err());
    let result = call("confirmComponentSync", request.clone());
    assert_eq!(result["applied"], true);
    assert!(ctx.call("confirmComponentSync", &request).is_err());
    let read = call("getComponent", json!({"instanceId": instance}));
    assert_eq!(read["instance"]["source"]["revision"], preview["files"][0]["revision"]);
    let reset = call("resetInstance", json!({"instanceId":instance, "expectedRevision":read["revision"],"confirmed":true,"slot":"children"}));
    assert_eq!(reset["applied"], true);
    assert!(!call("getWebHTML", json!({}))["html"].as_str().unwrap().contains("Slot"));
}

#[test]
fn renaming_a_variable_updates_overridden_component_instances() {
    let dir = tempfile::tempdir().expect("catalog");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let design = call(addr, &sid, "createDesign", json!({"name":"Tokens"})).0["id"].clone();
    let tool = |name: &str, mut args: Value| {
        args["designId"] = design.clone();
        let (reply, error) = call(addr, &sid, name, args);
        assert!(!error, "{name}: {reply}");
        reply
    };
    tool("setVariables", json!({"variables":{"accent":"#2248e8", "accent-2":"#111"}}));
    let imported = tool("importComponent", json!({"expectedRevision":1, "symbol":"Tag", "path":"src/Tag.tsx",
        "code":"function Tag({label = 'x'}){return <b style={{color:'var(--accent)'}}>{label}</b>}"}));
    let placed = tool("writeHtml", json!({"expectedRevision":imported["revision"], "html":
        "<main><Tag label=\"One\" style=\"background:var(--accent, blue);border-color:var(--accent-2);--accent:gold\"/></main>"}));
    assert_eq!(placed["applied"], true);
    let read = || tool("getWebDocument", json!({}))["document"].clone();
    let instance = |doc: &Value| doc["instances"].as_object().expect("instances").values().next().expect("instance").clone();
    let before = instance(&read());
    let root = before["rootId"].as_str().expect("instance root");
    let overrides = |doc: &Value| instance(doc)["overrides"][root]["properties"].clone();
    assert_eq!(overrides(&read()), json!({"background":"var(--accent, blue)", "border-color":"var(--accent-2)", "--accent":"gold"}));

    let renamed = tool("setVariables", json!({"rename":{"accent":"brand"}}));
    assert_eq!(renamed["applied"], true);
    assert_eq!(renamed["variables"], json!({"brand":"#2248e8", "accent-2":"#111"}));
    let after = read();
    let expected = json!({"background":"var(--brand, blue)", "border-color":"var(--accent-2)", "--brand":"gold"});
    assert_eq!(overrides(&after), expected);
    let styles = &after["nodes"][root]["styles"];
    assert_eq!(styles["color"], "var(--brand)");
    for (key, value) in expected.as_object().expect("properties") {
        assert_eq!(&styles[key], value, "the live layer follows its override");
    }
    assert!(!after.to_string().contains("var(--accent)") && !after.to_string().contains("var(--accent,"));
    let computed = tool("getComputedStyles", json!({"nodeIds":[root]}));
    assert_eq!(computed["nodes"][root]["styles"]["color"], json!("gold"), "{computed}");
}

#[test]
fn agent_builds_with_html_reads_the_tree_edits_text_and_exports_react() {
    let dir = tempfile::tempdir().expect("data dir");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("database");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "claude-code" } } }));
    let (d, _) = call(addr, &sid, "createDesign", json!({ "name": "Written" }));
    let design = d["id"].as_str().unwrap_or("").to_owned();

    let (none, err) = call(addr, &sid, "getSelection", json!({}));
    assert!(!err && none["open"] == json!(false), "{none}");

    let html = r#"<style>.card { padding: 24px; border-radius: 12px }</style>
        <section class="card" style="width: 320px; display: flex; flex-direction: column"><h2 style="font-weight:700">Hello</h2><p>Body copy</p></section>"#;
    let (written, err) = call(addr, &sid, "writeHtml", json!({ "designId": design, "html": html }));
    assert!(!err && written["applied"] == json!(true), "{written}");
    assert_eq!(written["rules"], json!(1));
    let root = written["rootIds"][0].as_str().unwrap_or("").to_owned();

    let (tree, err) = call(addr, &sid, "getTreeSummary", json!({ "designId": design }));
    let outline = tree["outline"].as_str().unwrap_or("");
    assert!(!err && outline.contains("<section.card>") && outline.contains("\"Hello\""), "{tree}");

    let (styles, err) = call(addr, &sid, "getComputedStyles", json!({ "designId": design, "nodeIds": [root] }));
    assert!(!err, "{styles}");
    assert_eq!(styles.pointer(&format!("/nodes/{root}/styles/border-top-left-radius")).or_else(|| styles.pointer(&format!("/nodes/{root}/styles/border-radius"))), Some(&json!("12px")), "{styles}");

    let (doc, _) = call(addr, &sid, "getWebDocument", json!({ "designId": design }));
    let heading = doc["document"]["nodes"].as_object().and_then(|nodes| nodes.iter().find(|(_, n)| n["tag"] == json!("h2")).map(|(id, _)| id.clone())).unwrap_or_default();
    let (set, err) = call(addr, &sid, "setText", json!({ "designId": design, "nodeId": heading, "text": "Welcome" }));
    assert!(!err && set["applied"] == json!(true), "{set}");

    let (code, err) = call(addr, &sid, "exportCode", json!({ "designId": design, "rootId": root, "format": "tailwind" }));
    let code = code["code"].as_str().unwrap_or("");
    assert!(!err && code.contains("Welcome") && code.contains("font-bold") && code.contains("className="), "{code}");

    db.set_editor_focus(&sheet_db::EditorFocus { design_id: design.clone(), page_id: None, selection: vec![root.clone()] }).expect("focus");
    let (sel, err) = call(addr, &sid, "getSelection", json!({}));
    assert!(!err && sel["designId"] == json!(design) && sel["selection"][0]["id"] == json!(root), "{sel}");
    assert!(sel["selection"][0]["html"].as_str().is_some_and(|h| h.contains("Welcome")), "{sel}");
}

#[test]
fn presence_spans_the_call_and_points_at_the_selection_and_page() {
    use crate::presence::{Phase, Target};
    use std::sync::{Arc, mpsc};

    let dir = tempfile::tempdir().expect("test directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("database");
    let design = db.create("Live presence").expect("design").id;
    let presence = Arc::new(crate::Presence::default());
    let observed = Arc::downgrade(&presence);
    let watched = design.clone();
    let (send, events) = mpsc::channel();
    presence.on_change(move || {
        if let Some(p) = observed.upgrade() {
            let active = p.in_design(&watched, sheet_db::now_ms());
            send.send(active.first().cloned()).expect("presence event");
        }
    });
    let addr = crate::spawn("127.0.0.1:0", path, (*presence).clone()).expect("server");
    let sid = post(addr, None, &json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"codex"}}})).0;
    let pair = |tool: &str, args: Value, expected: Phase| {
        let (value, error) = call(addr, &sid, tool, args);
        let start = events.try_recv().expect("immediate start").expect("agent");
        let end = events.try_recv().expect("completion").expect("agent");
        assert_eq!((start.tool.as_str(), start.phase), (tool, Phase::Running));
        assert_eq!((end.call, end.phase), (start.call, expected));
        assert_eq!(error, expected == Phase::Failed, "{value}");
        (start.intent.clone(), value)
    };
    let doc = db.get(&design).expect("empty").document;
    let (frame, result) = pair("createFrame", json!({"designId":design,"width":440,"height":300}), Phase::Complete);
    let Target::Frame(placement) = frame.expect("frame target").target else { panic!("frame") };
    let (styled, layout) = sheet_render::lay_out(&doc, &None, &Default::default());
    let (x, y) = placement.position(&doc, &None, &styled, &layout).expect("slot");
    let id = result["frameId"].as_str().expect("frame ID").to_owned();
    let layer = db.get(&design).expect("updated").document;
    let style = &layer.element(&id).expect("frame").styles;
    assert_eq!(style["left"], sheet_model::frames::px(x));
    assert_eq!(style["top"], sheet_model::frames::px(y));
    db.set_editor_focus(&sheet_db::EditorFocus {
        design_id: design.clone(), page_id: None, selection: vec![id.clone()],
    }).expect("focus");
    let (selected, _) = pair("getSelection", json!({}), Phase::Complete);
    assert_eq!(selected.expect("selection target").target, Target::Layers(vec![id]));
    let (intent, _) = pair("applyWebTransaction", json!({"designId":design,"expectedRevision":result["revision"],
        "transaction":{"id":"background","label":"Night","operations":[{"type":"page.setStage","pageId":null,"color":"#211f24"}]}}), Phase::Complete);
    assert_eq!(intent.expect("background").target, Target::Page);
    pair("createFrame", json!({"designId":design,"width":-1,"height":20}), Phase::Failed);
    call(addr, &sid, "finishWork", json!({"designId":design}));
    assert!(events.try_recv().expect("finish").is_none());
}

#[test]
fn comment_pictures_reach_the_agent_even_when_the_anchor_is_gone() {
    use sheet_db::comments::{Anchor, ImageSize, NewComment, NewImage};
    let dir = tempfile::tempdir().expect("test directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("database");
    let design = db.create("References").expect("design").id;
    let note = || NewComment {
        anchor: Anchor::Node { node_id: "removed".into(), at: None, fallback: None },
        label: "Card", body: "Match the colors", author: "user", markup: vec![], assign: Some("codex"),
    };
    let picture = |name: &str, red| {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(3, 2, image::Rgba([red, 12, 81, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("test PNG");
        NewImage { name: name.into(), thumbnail: png.clone(), png }
    };
    let mut invalid = picture("bad.png", 1);
    invalid.thumbnail.clear();
    assert!(db.create_comment_with_images(&design, note(), &[picture("first.png", 5), invalid]).is_err());
    assert!(db.comments(&design).expect("rollback").is_empty());
    let first = picture("first.png", 42);
    let second = picture("second.png", 247);
    let thread = db.create_comment_with_images(&design, note(), std::slice::from_ref(&first)).expect("post");
    let reply = db.reply_with_images(&design, &thread.id, "user", "", std::slice::from_ref(&second)).expect("reply");
    let id = &reply.attachments[0].id;
    assert!(db.comment_image("wrong design", &thread.id, id, ImageSize::Full).is_err());
    assert!(db.comment_image(&design, "wrong thread", id, ImageSize::Full).is_err());

    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let sid = post(addr, None, &json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"codex"}}})).0;
    let blocks = |name: &str, args: Value| {
        let (_, r) = post(addr, Some(&sid), &operation_request(2, name, args));
        assert_eq!(r["result"]["isError"], false, "{r}");
        r["result"]["content"].as_array().expect("MCP content").clone()
    };
    let args = json!({"designId":design, "threadId":thread.id});
    let context = blocks("getCommentContext", args.clone());
    let assigned = blocks("waitForComments", json!({"designId":design,"timeoutMs":100}));
    for items in [&context, &assigned] {
        assert_eq!(items[0]["type"], "text");
        let images: Vec<_> = items.iter().filter(|v| v["type"] == "image").collect();
        assert_eq!(images.len(), 2);
        assert_eq!(images[0]["data"], crate::base64_encode(&first.png));
        assert_eq!(images[1]["data"], crate::base64_encode(&second.png));
        let label: Value = serde_json::from_str(items[3]["text"].as_str().expect("label")).expect("metadata");
        assert_eq!(label["messageId"], reply.id);
        assert_eq!(label["attachment"]["id"], *id);
    }
    let single = blocks("getCommentContext", json!({"designId":design, "threadId":thread.id, "attachmentId":id}));
    assert_eq!(single.len(), 3);
    assert_eq!(single[2]["data"], crate::base64_encode(&second.png));
    let text = blocks("getCommentContext", json!({"designId":design,"threadId":thread.id,"includeImage":false}));
    assert_eq!(text.len(), 1);
    let record: Value = serde_json::from_str(text[0]["text"].as_str().expect("thread")).expect("thread JSON");
    assert_eq!(record["thread"]["attachmentCount"], 2);
    assert_eq!(record["thread"]["messages"][1]["attachments"][0]["width"], 3);
    assert_eq!(blocks("waitForComments", json!({"designId":design,"timeoutMs":100,"includeImage":false})).len(), 1);
    db.delete_comment(&design, &thread.id).expect("delete thread");
    assert!(db.comment_image(&design, &thread.id, id, ImageSize::Full).is_err());
}

#[test]
fn a_pi_session_claims_the_comment_that_mentions_it() {
    use sheet_db::comments::{Anchor, NewComment, mention};
    let temp = tempfile::tempdir().expect("temp");
    let path = temp.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let open = |client| post(addr, None, &json!({"id":1, "method":"initialize", "params":{"clientInfo":{"name":client}}})).0;
    let (pi, other) = (open("pi"), open("api"));
    let design = db.create("Review").expect("design").id;
    let body = "Tighten the spacing @pi.";
    let note = db.create_comment_thread(&design, NewComment {
        anchor: Anchor::Canvas { page_id: None, at: [10.0, 20.0] },
        label: "Canvas", body, author: "user", assign: mention(body), markup: Vec::new(),
    }).expect("comment");
    let claim = json!({"designId":design, "commentId":note.id});
    assert!(call(addr, &other, "claimComment", claim.clone()).1, "the comment is Pi's");
    let (waiting, err) = call(addr, &pi, "waitForComments", json!({"designId":design, "timeoutMs":100}));
    assert!(!err && waiting[0]["id"] == note.id.as_str(), "{waiting}");
    let (claimed, err) = call(addr, &pi, "claimComment", claim);
    assert!(!err, "{claimed}");
    assert_eq!(db.comment(&design, &note.id).expect("comment").status.agent(), Some("Pi"));
}

#[test]
fn grok_and_prime_sessions_claim_the_comments_that_mention_them() {
    use sheet_db::comments::{Anchor, NewComment, mention};
    let temp = tempfile::tempdir().expect("temp");
    let path = temp.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let open = |route: &str, client: &str| {
        let body = json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{"clientInfo":{"name":client}}});
        ureq::post(&format!("http://{addr}{route}")).send_string(&body.to_string()).expect("initialize")
            .header("Mcp-Session-Id").expect("session").to_owned()
    };
    let grok = open("/mcp", "grok-build");
    // Prime Agent introduces itself as "mcp", the default of the SDK it uses.
    let (prime, unnamed) = (open("/mcp?client=prime-agent", "mcp"), open("/mcp", "mcp"));
    let design = db.create("Review").expect("design").id;
    let post = |body: &str, assign: Option<&str>| db.create_comment_thread(&design, NewComment {
        anchor: Anchor::Canvas { page_id: None, at: [10.0, 20.0] },
        label: "Canvas", body, author: "user", assign, markup: Vec::new(),
    }).expect("comment").id;
    for (body, assign, session, other, name) in [
        ("Tighten this @grok", mention("Tighten this @grok"), &grok, &prime, "Grok"),
        ("Tighten this @cursor", mention("Tighten this @cursor"), &grok, &prime, "Grok"),
        ("Assigned before the rename", Some("cursor"), &grok, &prime, "Grok"),
        ("Tighten this @prime-agent.", mention("Tighten this @prime-agent."), &prime, &unnamed, "Prime"),
        ("Tighten this @prime", mention("Tighten this @prime"), &prime, &grok, "Prime"),
    ] {
        let id = post(body, assign);
        let claim = json!({"designId":design, "commentId":id});
        assert!(call(addr, other, "claimComment", claim.clone()).1, "{body}: not theirs");
        let (claimed, err) = call(addr, session, "claimComment", claim);
        assert!(!err, "{body}: {claimed}");
        assert_eq!(db.comment(&design, &id).expect("comment").status.agent(), Some(name));
    }
}

#[test]
fn a_batch_of_comments_resolves_only_when_its_shared_fix_is_applied() {
    use sheet_db::comments::{Anchor, NewComment};
    let temp = tempfile::tempdir().expect("temp");
    let path = temp.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let open_session = |client| post(addr, None, &json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": client } }
    })).0;
    let sid = open_session("claude");
    let other = open_session("codex");
    let tool = |name, args| {
        let (result, err) = call(addr, &sid, name, args);
        assert!(!err, "{name}: {result}");
        result
    };
    let created = tool("createDesign", json!({ "name": "Review" }));
    let design = created["id"].as_str().expect("design id");
    let frame = tool("createFrame", json!({ "designId": design, "name": "Landing", "width": 300, "height": 100 }));
    let node = frame["frameId"].as_str().expect("frame id");
    let designer = db.create_comment_thread(design, NewComment {
        anchor: Anchor::Node { node_id: node.into(), at: Some([0.5, 0.5]), fallback: None },
        label: "Landing", body: "Change background @claude", author: "user", assign: None, markup: Vec::new(),
    }).expect("designer note");
    let agent = tool("createComment", json!({
        "designId": design, "body": "Add a footer here", "anchor": { "kind": "canvas", "pageId": null, "at": [80, 225] },
        "markup": [{ "kind": "arrow", "from": [75, 200], "to": [80, 225] }]
    }));
    let note = agent["id"].as_str().expect("agent comment id");
    assert_eq!(agent["markup"][0]["kind"], "arrow");
    let notes = [designer.id.as_str(), note];
    db.assign_comments(design, &notes, "claude").expect("send pins together");
    let assigned = tool("waitForComments", json!({ "designId": design, "timeoutMs": 100 }));
    assert_eq!(assigned.as_array().map(Vec::len), Some(notes.len()));
    assert!(assigned[0]["status"]["batchId"].is_string());
    assert!(assigned.as_array().unwrap().iter().all(|c| c["status"]["batchId"] == assigned[0]["status"]["batchId"]));
    assert!(call(addr, &sid, "claimComment", json!({ "designId": design, "commentId": designer.id })).1, "claim the whole job");
    assert!(call(addr, &other, "claimComment", json!({ "designId": design, "commentIds": notes })).1, "return work to its assigned agent");
    let batch = tool("claimComment", json!({ "designId": design, "commentIds": notes }));
    assert_eq!(batch["claimed"].as_array().map(Vec::len), Some(notes.len()));
    assert_eq!(batch["claimed"][0]["status"]["kind"], "working");
    assert!(batch["claimed"][0]["status"]["session"].is_null());
    let revision = db.revision(design).expect("revision");
    let changed = tool("applyWebTransaction", json!({
        "designId": design, "expectedRevision": revision,
        "transaction": { "id": "review-edit", "label": "Adjust background", "operations": [
            { "type": "node.patch", "id": node, "patch": { "kind": "element", "styles": { "background-color": "#eaeaea" } } }
        ]}
    }));
    assert_eq!(changed["applied"], true);
    assert!(call(addr, &other, "resolveComment", json!({ "designId": design, "commentId": note })).1, "only the agent that claimed it");
    assert!(call(addr, &sid, "resolveComment", json!({ "designId": design, "commentId": note, "transactionIds": ["unknown"] })).1);
    for id in notes {
        tool("resolveComment", json!({ "designId": design, "commentId": id, "transactionIds": ["review-edit"] }));
    }
    let resolved = tool("listComments", json!({ "designId": design, "status": "resolved", "pageId": null }));
    assert_eq!(resolved.as_array().map(Vec::len), Some(notes.len()));
    assert_eq!(resolved[0]["status"]["transactionIds"], json!(["review-edit"]));
}

#[test]
fn play_browser_serves_a_read_only_scoped_frame_with_live_revision() {
    fn get(addr: std::net::SocketAddr, path: &str) -> String {
        let mut socket = TcpStream::connect(addr).expect("server connection");
        socket.set_read_timeout(Some(std::time::Duration::from_secs(15))).expect("read timeout");
        write!(socket, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").expect("request");
        let mut response = String::new();
        socket.read_to_string(&mut response).expect("text response");
        response
    }

    let dir = tempfile::tempdir().expect("database directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), crate::Presence::default()).expect("server starts");
    let (sid, _) = post(addr, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "codex" }, "capabilities": {} } }));
    let tool = |name, args| {
        let (value, error) = call(addr, &sid, name, args);
        assert!(!error, "{name}: {value}");
        value
    };
    let created = tool("createDesign", json!({ "name": "Play test" }));
    let design = created["id"].as_str().expect("design id");
    let mut frames = Vec::new();
    for label in ["First frame", "Destination frame", "Private notes"] {
        let result = tool("createFrame", json!({ "designId": design, "name": label, "width": 400, "height": 220 }));
        frames.push(result["frameId"].as_str().expect("frame id").to_owned());
    }
    for (id, text) in frames.iter().zip(["A screen to play", "Another screen", "Scoped out"]) {
        tool("writeHtml", json!({ "designId": design, "parentId": id, "html": format!("<button>{text}</button>") }));
    }
    let saved = tool("setInteractions", json!({
        "designId": design, "nodeId": frames[0], "interactions": [{
            "id": "next", "trigger": { "kind": "click" },
            "action": { "kind": "navigate", "frame": frames[1] }
        }]
    }));
    assert_eq!(tool("getPlayState", json!({ "designId": design }))["playing"], false);
    let url = crate::play::url(addr, dir.path(), design, &frames[0]).expect("local link");
    let path = &url[url.find("/api/play/").expect("play path")..];
    let shell = get(addr, path);
    assert!(shell.starts_with("HTTP/1.1 200") && shell.contains("allow-scripts") && shell.contains("/revision"));
    let frame = get(addr, &format!("{path}/frame"));
    assert!(frame.starts_with("HTTP/1.1 200") && frame.contains("A screen to play") && frame.contains("Another screen"));
    assert!(!frame.contains("Scoped out") && frame.contains("data-sheet-play-frame"));
    let private = sheet_db::b64::encode_url(frames[2].as_bytes());
    assert!(get(addr, &format!("{path}/native?frame={private}")).starts_with("HTTP/1.1 404"));
    assert!(get(addr, &format!("{path}/still/{private}")).starts_with("HTTP/1.1 404"));

    let revision = get(addr, &format!("{path}/revision"));
    assert!(revision.ends_with(&saved["revision"].to_string()));

    let edited = tool("writeHtml", json!({ "designId": design, "parentId": frames[0], "html": "<p>Live edit</p>" }));
    let updated = get(addr, &format!("{path}/revision"));
    assert_ne!(updated, revision);
    assert!(updated.ends_with(&edited["revision"].to_string()));
    assert!(get(addr, &format!("{path}/frame")).contains("Live edit"));
    let bad_path = format!("{path}bad");
    assert!(get(addr, &bad_path).starts_with("HTTP/1.1 404"));
}

mod benchmarks;

#[test]
fn browser_capture_accepts_only_the_extension_and_imports_typed_layers() {
    let dir = tempfile::tempdir().expect("temp");
    let path = dir.path().join("capture.db");
    let addr = crate::spawn("127.0.0.1:0", path.clone(), crate::Presence::default()).expect("server");
    let db = sheet_db::Db::open(&path).expect("database");
    let send = |origin: &str, body: &Value| {
        let body = body.to_string();
        let mut s = TcpStream::connect(addr).expect("connection");
        write!(s, "POST /api/capture HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("write");
        let mut raw = String::new();
        s.read_to_string(&mut raw).expect("response");
        let (head, body) = raw.split_once("\r\n\r\n").expect("HTTP");
        (head.split_whitespace().nth(1).expect("code").to_owned(), serde_json::from_str::<Value>(body).expect("json"))
    };
    let mut capture = json!({"name":"Fixture","width":400,"height":200,"layers":[
        {"name":"box","x":10,"y":20,"width":300,"height":120,"styles":{"border-left-width":"2px","background-image":"url(https://example.org)"},"raster":false},
        {"name":"label","parent":0,"x":32,"y":45,"width":60,"height":18,"styles":{"color":"red","position":"fixed"},"text":"Hello","raster":false}
    ]});
    for origin in ["https://example.org", "null", "chrome-extension://other", "http://localhost"] {
        let (status, result) = send(origin, &capture);
        assert_eq!(status, "403");
        assert!(result["error"].as_str().expect("error").contains(origin), "{result}");
    }
    capture["layers"][1]["parent"] = json!(1);
    assert_eq!(send(crate::capture::ORIGIN, &capture).0, "400");
    assert!(db.list(sheet_db::Listing::Active).expect("list").is_empty());
    capture["layers"][1]["parent"] = json!(0);
    let (status, result) = send(crate::capture::ORIGIN, &capture);
    assert_eq!(status, "200", "{result}");
    let doc = db.get(result["designId"].as_str().expect("id")).expect("design").document;
    let html = doc.to_html();
    assert!(!html.contains("example.org") && !html.contains("fixed"));
    assert!(html.contains("Hello"));
    let label = doc.nodes.keys().find(|id| doc.layer_name(id) == "label").expect("label");
    let styles = &doc.element(label).expect("element").styles;
    assert_eq!(styles["left"], "20px");
    assert_eq!(styles["top"], "25px");
    assert_eq!(styles["width"], "max-content");
    assert_eq!(styles["min-width"], "60px");
    assert_eq!(styles["color"], "red");

    capture["width"] = json!(1920);
    capture["height"] = json!(32_000);
    let (status, result) = send(crate::capture::ORIGIN, &capture);
    assert_eq!(status, "200", "a full-length page: {result}");
    capture["height"] = json!(34_000);
    assert_eq!(send(crate::capture::ORIGIN, &capture).0, "400");

    capture["height"] = json!(200);
    let (status, result) = send("chrome-extension://icmnokbonindkmpchfhdepkjoeahejjh", &capture);
    assert_eq!(status, "200", "the Chrome Web Store build: {result}");
}

#[test]
fn browser_capture_is_logged_under_the_agent_or_person_who_made_it() {
    let db = sheet_db::Db::in_memory().expect("database");
    let body = json!({"name":"Fixture","width":400,"height":200,"layers":[
        {"name":"box","x":10,"y":20,"width":300,"height":120,"styles":{},"raster":false}
    ]});
    let design = db.create("Canvas").expect("design").id;
    let args = json!({"designId":design});
    let (result, ..) = crate::capture::capture_with(&db, "Codex", &args, || (), |_| Ok(serde_json::from_value(body.clone())?)).unwrap_or_else(|e| panic!("{}", e.0));
    let revision = result["revision"].as_i64().expect("revision");
    assert_eq!(db.recent_agent_edit(&design, revision).expect("recent edit").as_deref(), Some("Codex"));

    let result = crate::capture::extension(&db, body.to_string().as_bytes(), false).unwrap_or_else(|e| panic!("{}", e.0));
    let (design, revision) = (result["designId"].as_str().expect("id"), result["revision"].as_i64().expect("revision"));
    assert_eq!(db.revision(design).expect("revision"), Some(revision));
    assert_eq!(db.recent_agent_edit(design, revision).expect("recent edit"), None, "a person's capture is not agent activity");
}

#[test]
fn browser_capture_joins_the_open_design_only_when_asked() {
    let db = sheet_db::Db::in_memory().expect("database");
    let body = json!({"name":"Card","width":40,"height":20,"layers":[
        {"name":"box","x":0,"y":0,"width":40,"height":20,"styles":{"background-color":"red"},"raster":false}
    ]}).to_string();
    let import = |open: bool| crate::capture::extension(&db, body.as_bytes(), open).unwrap_or_else(|e| panic!("{}", e.0));
    let alone = import(true);
    assert!(alone["addedTo"].is_null(), "nothing is open, so it becomes a design");
    let design = db.create("Moodboard").expect("design");
    db.set_editor_focus(&sheet_db::EditorFocus { design_id: design.id.clone(), page_id: None, selection: Vec::new() }).expect("focus");
    let added = import(true);
    assert_eq!((added["designId"].as_str(), added["addedTo"].as_str()), (Some(design.id.as_str()), Some("Moodboard")));
    assert_ne!(import(false)["designId"], added["designId"]);
}

#[test]
fn browser_capture_fits_substituted_fonts_to_the_measured_width() {
    let line = |family: &str, size: f32, spacing: f32| {
        sheet_render::fonts::line_width("coding agent.", family, 400., size, false, spacing)
    };
    let natural = line("Inter", 72., -1.);
    let spaced = |width: f32, words: &str| {
        let db = sheet_db::Db::in_memory().expect("database");
        let body = json!({"name":"Hero","width":1280,"height":200,"layers":[
            {"name":"line","x":10,"y":20,"width":width,"height":84,"raster":false,"text":"coding agent.",
             "styles":{"font-family":"\"Missing Web Font\", Inter","font-size":"72px","font-weight":"400","letter-spacing":"-1px","word-spacing":words}}
        ]});
        let result = crate::capture::extension(&db, body.to_string().as_bytes(), false).unwrap_or_else(|e| panic!("{}", e.0));
        let doc = db.get(result["designId"].as_str().expect("id")).expect("design").document;
        let id = doc.nodes.keys().find(|id| doc.layer_name(id) == "line").expect("line");
        let px = |key: &str| doc.element(id).expect("element").styles[key].trim_end_matches("px").parse::<f32>().expect("px");
        (px("font-size"), px("letter-spacing"))
    };
    let import = |width: f32| spaced(width, "0px");
    assert_eq!(spaced(natural + 20., "20px"), (72., -1.), "room between words is not a font difference");
    assert_eq!(import(natural + 0.4), (72., -1.), "a line that fits is left alone");
    let (size, spacing) = import(natural * 1.03);
    assert_eq!(size, 72., "a narrower font is spaced out");
    assert!((line("Inter", size, spacing) - natural * 1.03).abs() < 1.);
    let (size, spacing) = import(natural * 0.96);
    assert_eq!(size, 72., "a small difference only tightens the letters");
    assert!((line("Inter", size, spacing) - natural * 0.96).abs() < 1.);
    let (size, spacing) = import(natural * 0.8);
    assert!(size < 72. && spacing < -1.);
    assert!((line("Inter", size, spacing) - natural * 0.8).abs() < 1.);
    assert_eq!(import(natural * 0.2), (72., -1.), "a transformed line is not a font substitution");
}

#[test]
fn browser_capture_names_the_drawn_font_and_keeps_the_line_and_effects() {
    let db = sheet_db::Db::in_memory().expect("database");
    let text = |family: &str, baseline: f64| json!({
        "name":"line","x":10,"y":20,"width":60,"height":24,"raster":false,"text":"Hello","baseline":baseline,
        "styles":{"font-family":family,"font-size":"20px","font-weight":"400","line-height":"24px",
            "background-clip":"text","mask-image":"url(https://example.org)","transform":"matrix(1, 0, 0, 1, 0, 0)"}
    });
    let import = |layer: Value| {
        let body = json!({"name":"Text","width":400,"height":200,"layers":[layer]});
        let result = crate::capture::extension(&db, body.to_string().as_bytes(), false).unwrap_or_else(|e| panic!("{}", e.0));
        let doc = db.get(result["designId"].as_str().expect("id")).expect("design").document;
        let id = doc.nodes.keys().find(|id| doc.layer_name(id) == "line").expect("line").clone();
        doc.element(&id).expect("element").styles.clone()
    };
    let drawn = f64::from(sheet_render::fonts::baseline("Hello", "Inter", 400., 20., 24.).expect("baseline"));
    let styles = import(text("\"__Inter_d65c78\", sans-serif", drawn));
    assert_eq!(styles["font-family"], "Inter, \"__Inter_d65c78\", sans-serif");
    assert_eq!(styles["top"], "20px", "the same baseline does not move the line");
    assert_eq!(styles["background-clip"], "text");
    assert!(styles.contains_key("transform") && !styles.contains_key("mask-image"));
    assert_eq!(import(text("Inter", drawn + 2.))["top"], "22px");
    assert_eq!(import(text("\"Missing Mono\", monospace", drawn))["font-family"], "monospace, \"Missing Mono\", monospace");
}

/// A page as Chrome measures it: a picture, and a box holding one line of text.
fn measured_page(text: &str, width: u32, height: u32) -> Value {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(width, height, image::Rgba([180, 40, 40, 255])).write_to(&mut png, image::ImageFormat::Png).expect("screenshot");
    json!({"name":"Fixture","width":width,"height":height,"png":sheet_db::b64::encode(png.get_ref()),"layers":[
        {"name":"picture","x":0,"y":0,"width":80,"height":40,"styles":{},"raster":true},
        {"name":"box","x":10,"y":50,"width":300,"height":60,"styles":{"background-color":"rgb(20, 60, 120)"},"raster":false},
        {"name":"label","parent":1,"x":20,"y":60,"width":200,"height":20,"styles":{"color":"white","font-size":"16px"},"text":text,"raster":false}
    ]})
}

/// `captureWebsite` with `page` in place of Chrome. `meanwhile` runs while Chrome would.
fn capture_page(db: &sheet_db::Db, args: &Value, page: Value, meanwhile: impl FnOnce()) -> Result<(Value, sheet_db::Applied), String> {
    crate::capture::capture_with(db, "Agent", args, || (), |_| {
        meanwhile();
        Ok(serde_json::from_value(page)?)
    }).map(|(reply, applied, ())| (reply, applied)).map_err(|e| e.0)
}

fn edit_design(db: &sheet_db::Db, design: &str, ops: Vec<sheet_model::Operation>) {
    let revision = db.live_design_revision(design).expect("read").expect("revision");
    let applied = db.apply_canvas(design, revision, &sheet_model::Transaction::new("Edit", ops), "editor", None).expect("edit");
    assert!(matches!(applied, sheet_db::Applied::Applied { .. }));
}

#[test]
fn browser_capture_replaces_a_frame_in_place() {
    use sheet_db::Applied;
    use sheet_model::{LayerState, Operation, ops::NodePatch};
    use sheet_render::capture::review;

    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Site").expect("design").id;
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let page = ctx.call("createPage", &json!({"designId":design,"name":"Web","open":true})).unwrap_or_else(|e| panic!("{}", e.0))["pageId"].clone();
    let first = capture_page(&db, &json!({"designId":design,"pageId":page}), measured_page("First", 400, 200), || ()).expect("first capture").0;
    assert!(first.get("replaced").is_none() && first.get("detachedComments").is_none(), "{first}");
    let frame = first["frameId"].as_str().expect("frame").to_owned();
    // What a person did to the frame since, and a neighbour to keep.
    let picture = {
        let doc = db.current_design(&design).expect("design").1;
        doc.index().children(&frame)[0].clone()
    };
    edit_design(&db, &design, vec![
        Operation::NodePatch { id: frame.clone(), patch: NodePatch::Element {
            tag: None,
            attributes: [("data-name", "Home"), ("data-sheet-device", "iphone-18-pro")].map(|(k, v)| (k.to_owned(), Some(v.to_owned()))).into(),
            styles: [("left", "321px"), ("top", "45.5px"), ("border-radius", "12px")].map(|(k, v)| (k.to_owned(), Some(v.to_owned()))).into(),
        } },
        Operation::LayerSetState { id: picture, state: LayerState { hidden: true, locked: false } },
    ]);
    ctx.call("createFrame", &json!({"designId":design,"pageId":page,"name":"Beside"})).unwrap_or_else(|e| panic!("{}", e.0));
    let load = || crate::tools::load(&db, &design).unwrap_or_else(|e| panic!("{}", e.0));
    let compare = |before: &std::sync::Arc<sheet_model::Document>, after: &std::sync::Arc<sheet_model::Document>| {
        let images = |doc| sheet_render::Images::embedded(crate::tools::design_images(&db, doc).asset_source());
        let result = review::compare(before.clone(), &images(before), after.clone(), &images(after)).expect("comparison");
        assert!(!result.incomplete);
        result.changes.iter().map(|c| (c.kind(), c.before.as_ref().map(|f| f.label.clone()), c.after.as_ref().map(|f| f.label.clone()))).collect::<Vec<_>>()
    };

    {
        let (before, revision) = load();
        let args = json!({"designId":design,"replaceId":frame,"expectedRevision":revision});
        let (result, applied) = capture_page(&db, &args, measured_page("Second", 500, 300), || ()).expect("replacement");
        let (after, now) = load();
        assert_eq!(now, revision + 1);
        assert_eq!(result, json!({"designId":design,"revision":now,"frameId":frame,"name":"Home","left":321.0,"top":45.5,"width":500,"height":300,
            "layers":3,"images":1,"textRuns":1,"replaced":true,"detachedComments":0}));

        // Only the size of the frame itself changed. The neighbour did not.
        let mut kept = before.element(&frame).expect("frame").clone();
        assert_eq!(kept.parent_id.as_deref(), page.as_str());
        kept.styles.insert("width".into(), "500px".into());
        kept.styles.insert("height".into(), "300px".into());
        let replaced = after.element(&frame).expect("frame");
        let by_name = |props: &sheet_model::Props| props.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(by_name(&replaced.styles), by_name(&kept.styles));
        assert_eq!(
            (replaced.id.clone(), replaced.parent_id.clone(), replaced.order, replaced.tag.clone(), replaced.attributes.clone()),
            (kept.id.clone(), kept.parent_id.clone(), kept.order, kept.tag.clone(), kept.attributes.clone()),
        );
        let old = before.descendants(&before.index(), &frame);
        let new = after.descendants(&after.index(), &frame);
        assert_eq!((old.len(), new.len()), (4, 4));
        assert!(old.iter().all(|id| !after.nodes.contains_key(id)));
        assert_eq!(before.nodes.len(), after.nodes.len());
        assert!(before.nodes.values().filter(|n| n.id() != frame && !old.contains(&n.id().to_owned())).all(|n| after.nodes.get(n.id()) == Some(n)));
        let html = after.to_html();
        assert!(html.contains("Second") && !html.contains("First"));
        let src = new.iter().find_map(|id| after.element(id)?.attributes.get("src").cloned()).expect("picture");
        assert!(db.asset_bytes(src.trim_start_matches("/api/asset/")).expect("asset").is_some());

        // A frame only one side has reads as Added or Removed. This one is on both.
        let label = Some("Web / Home".to_owned());
        assert_eq!(compare(&before, &after), [("Modified", label.clone(), label)]);

        // Presence reports every layer written, the frame first and the removed ones last.
        let Applied::Applied { changed, inverse, .. } = applied else { panic!("not applied") };
        assert_eq!(changed[0], frame);
        assert!(new.iter().all(|id| changed[1..5].contains(id)) && old.iter().all(|id| changed[5..].contains(id)));

        // One undo brings back every layer, its order and its hidden state.
        db.apply_canvas(&design, now, &inverse, "editor", None).expect("undo");
        let mut undone = (*load().0).clone();
        // The store stamps the time of every save to Main, an undo included.
        undone.metadata.updated_at = before.metadata.updated_at;
        assert!(undone == *before, "undo restores the document exactly");
    }

    // Without replaceId the same page is a second frame.
    let (before, _) = load();
    let added = capture_page(&db, &json!({"designId":design,"pageId":page}), measured_page("Second", 500, 300), || ()).expect("second capture").0;
    assert_ne!(added["frameId"], frame);
    assert_eq!(compare(&before, &load().0), [("Added", None, Some("Web / Fixture".to_owned()))]);
    assert_eq!(crate::tools::touched_nodes("captureWebsite", &json!({"replaceId":frame})), [frame.clone()]);

    // A frame that lost its name takes the name of the page.
    edit_design(&db, &design, vec![Operation::NodePatch { id: frame.clone(), patch: NodePatch::Element {
        tag: None, attributes: [("data-name".to_owned(), Some(" ".to_owned()))].into(), styles: Default::default(),
    } }]);
    let named = capture_page(&db, &json!({"designId":design,"replaceId":frame}), measured_page("Third", 500, 300), || ()).expect("unnamed frame").0;
    assert_eq!(named["name"], "Fixture");
    assert_eq!(load().0.layer_name(&frame), "Fixture");
}

#[test]
fn browser_capture_refuses_a_bad_destination_before_chrome_starts() {
    use sheet_model::{LayerState, Operation};

    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Guards").expect("design").id;
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |name: &str, args: Value| ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0));
    let page = call("createPage", json!({"designId":design,"open":true}))["pageId"].clone();
    let module = "export function Tag() { return <div><i>New</i></div> }";
    let revision = db.revision(&design).expect("read").expect("revision");
    call("importComponent", json!({"designId":design,"expectedRevision":revision,"symbol":"Tag","path":"src/Tag.tsx","code":module}));
    let write = |html: &str| call("writeHtml", json!({"designId":design,"html":html}))["rootIds"][0].as_str().expect("root").to_owned();
    let frame = write("<main style='width:200px;height:100px'><p>Copy</p></main>");
    let instance = write("<Tag></Tag>");
    let holds_instance = write("<main style='width:200px;height:100px'><section><Tag></Tag></section></main>");
    let image = write("<img src='/api/asset/none' style='width:20px;height:20px'>");
    let void_el = write("<br>");
    let audio = write("<audio style='width:200px;height:40px'></audio>");
    let locked = write("<main style='width:200px;height:100px'><p>Copy</p></main>");
    let holds_locked = write("<main style='width:200px;height:100px'><section><p>Copy</p></section></main>");
    let doc = db.current_design(&design).expect("design").1;
    let child = |id: &str| doc.index().children(id)[0].clone();
    let nested = child(&frame);
    let locked_layer = child(&child(&holds_locked));
    let template = doc.components.values().next().expect("component").template_root_ids[0].clone();
    let lock = |id: &str| Operation::LayerSetState { id: id.to_owned(), state: LayerState { locked: true, hidden: false } };
    edit_design(&db, &design, vec![lock(&locked), lock(&locked_layer)]);
    let before = db.get(&design).expect("design").document;
    let revision = db.revision(&design).expect("read").expect("revision");

    // Chrome's own first check rejects this address, so any other error came before it.
    let url = "file:///never-opened";
    let chrome = "Use an HTTP or HTTPS URL";
    let refused = |mut args: Value| {
        args["designId"] = json!(design);
        args["url"] = json!(url);
        ctx.call("captureWebsite", &args).err().unwrap_or_else(|| panic!("accepted {args}")).0
    };
    for (args, reason) in [
        (json!({"replaceId":frame,"pageId":page}), "Choose only one destination"),
        (json!({"replaceId":" "}), "non-blank `replaceId`"),
        (json!({"replaceId":null}), "`replaceId` is required"),
        (json!({"replaceId":"element_gone"}), "not in this design"),
        (json!({"replaceId":page}), "not a top-level frame"),
        (json!({"replaceId":nested}), "not a top-level frame"),
        (json!({"replaceId":image}), "not a top-level frame"),
        (json!({"replaceId":void_el}), "not a top-level frame"),
        (json!({"replaceId":audio}), "not a top-level frame"),
        (json!({"replaceId":frame,"draftId":"draft_1"}), "no drafts"),
        (json!({"replaceId":template}), "is a component or contains one"),
        (json!({"replaceId":instance}), "is a component or contains one"),
        (json!({"replaceId":holds_instance}), "is a component or contains one"),
        (json!({"replaceId":locked}), locked.as_str()),
        (json!({"replaceId":holds_locked}), locked_layer.as_str()),
        (json!({"replaceId":frame,"expectedRevision":revision - 1}), "changed (now at revision"),
        (json!({"expectedRevision":revision + 1}), "changed (now at revision"),
        (json!({"expectedRevision":-1}), "non-negative integer"),
        (json!({"pageId":frame}), "existing page"),
    ] {
        let error = refused(args.clone());
        assert!(error.contains(reason) && !error.contains(chrome), "{args}: {error}");
    }
    for id in [&locked, &holds_locked] {
        assert!(refused(json!({"replaceId":id})).contains("is locked"));
    }
    // Good destinations do reach Chrome.
    for args in [json!({}), json!({"pageId":page}), json!({"replaceId":frame}), json!({"replaceId":frame,"expectedRevision":revision})] {
        assert!(refused(args.clone()).contains(chrome), "{args}");
    }
    // A capture whose only raster crop rounds to zero pixels never erases existing children.
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("png");
    let empty_raster = json!({
        "name": "Tiny", "width": 100, "height": 100,
        "png": crate::base64_encode(&png.into_inner()),
        "layers": [{"name": "dot", "x": 0.0, "y": 0.0, "width": 0.1, "height": 10.0, "raster": true, "styles": {}}],
    });
    let err = capture_page(&db, &json!({"designId":design,"replaceId":frame}), empty_raster.clone(), || ()).expect_err("zero-layer replacement");
    assert!(err.contains("No visible layers survived capture"), "{err}");
    assert!(db.get(&design).expect("design").document == before);
    // Nor does it leave an empty design behind.
    let designs = || db.list(sheet_db::Listing::Active).expect("designs").len();
    let count = designs();
    let err = crate::capture::extension(&db, empty_raster.to_string().as_bytes(), false).expect_err("zero-layer design").0;
    assert!(err.contains("No visible layers survived capture"), "{err}");
    assert_eq!(designs(), count);
}

#[test]
fn browser_capture_never_replaces_edits_made_while_chrome_runs() {
    use sheet_model::{Operation, ops::NodePatch};

    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Race").expect("design").id;
    let first = capture_page(&db, &json!({"designId":design}), measured_page("First", 400, 200), || ()).expect("first capture").0;
    let frame = first["frameId"].as_str().expect("frame");
    let text = {
        let doc = db.current_design(&design).expect("design").1;
        doc.descendants(&doc.index(), frame).into_iter().find(|id| doc.element(id).is_none()).expect("text")
    };
    let read = || crate::tools::load(&db, &design).unwrap_or_else(|e| panic!("{}", e.0));
    let reword = |copy: &str| edit_design(&db, &design, vec![Operation::NodePatch { id: text.clone(), patch: NodePatch::Text { text: copy.to_owned() } }]);
    let revision = read().1;
    for (copy, guard) in [("Reviewed once", json!({"replaceId":frame})), ("Reviewed twice", json!({"replaceId":frame,"expectedRevision":revision + 1})), ("Reviewed again", json!({"expectedRevision":revision + 2}))] {
        let mut args = guard.clone();
        args["designId"] = json!(design);
        let at = read().1;
        let error = capture_page(&db, &args, measured_page("Second", 500, 300), || reword(copy)).expect_err("a stale capture");
        assert!(error.contains(&format!("now at revision {}", at + 1)) && error.contains("retry"), "{guard}: {error}");
        let (doc, now) = read();
        assert_eq!(now, at + 1);
        assert!(doc.to_html().contains(copy) && !doc.to_html().contains("Second"), "{guard}");
    }
    // Adding a frame deletes nothing, so it still lands beside the newer edit.
    let args = json!({"designId":design});
    capture_page(&db, &args, measured_page("Beside", 500, 300), || reword("Newest")).expect("an added frame");
    let html = read().0.to_html();
    assert!(html.contains("Newest") && html.contains("Beside"));
}

#[test]
fn browser_capture_counts_the_open_comments_a_replacement_detaches() {
    use sheet_db::comments::{Anchor, NewComment};

    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Review").expect("design").id;
    let capture = |text: &str| capture_page(&db, &json!({"designId":design}), measured_page(text, 400, 200), || ()).expect("capture").0["frameId"].as_str().expect("frame").to_owned();
    let (frame, other) = (capture("First"), capture("Other"));
    let doc = db.current_design(&design).expect("design").1;
    let layers = doc.descendants(&doc.index(), &frame);
    let outside = doc.index().children(&other)[0].clone();
    let comment = |anchor: Anchor, assign| db.create_comment_thread(&design, NewComment { anchor, label: "Layer", body: "Look here", author: "user", markup: Vec::new(), assign }).expect("comment").id;
    let on = |id: &str| Anchor::Node { node_id: id.to_owned(), at: None, fallback: None };
    let around = |ids: &[&str]| Anchor::Region { page_id: None, rect: [0., 0., 10., 10.], node_ids: ids.iter().map(|&id| id.to_owned()).collect() };

    // Three open threads point at layers that go.
    comment(on(&layers[0]), None);
    comment(on(&layers[1]), Some("claude"));
    comment(around(&[&frame, &layers[2], &outside]), None);
    // The frame and other layers stay, and closed threads need no one.
    comment(on(&frame), None);
    comment(around(&[&frame, &outside]), None);
    comment(on(&outside), None);
    comment(Anchor::Canvas { page_id: None, at: [1., 1.] }, None);
    db.set_comment_resolved(&design, &comment(on(&layers[0]), None), true).expect("resolve");
    db.dismiss_comment(&design, &comment(on(&layers[0]), None)).expect("dismiss");

    // The layers of the first replacement hold no comments, so the second detaches none.
    for count in [3, 0] {
        let args = json!({"designId":design,"replaceId":frame});
        let result = capture_page(&db, &args, measured_page("Second", 400, 200), || ()).expect("replacement").0;
        assert_eq!((&result["replaced"], &result["detachedComments"]), (&json!(true), &json!(count)), "{args}");
    }
}

#[test]
#[ignore = "requires Chrome or SHEET_CHROME"]
fn chrome_captures_a_rendered_page_into_one_frame() {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("fixture");
    let url = format!("http://{}/", server.server_addr());
    let fixture = std::thread::spawn(move || {
        let request = server.recv_timeout(std::time::Duration::from_secs(12)).expect("request").expect("navigation");
        let html = r#"<title>Fixture</title><style>body{margin:0}main{background:#124578;height:1200px;color:white}footer{background:red}</style>
            <main>Editable <b>heading</b><input value="private"><input type="submit" value="Search"><svg width="24" height="24"><circle cx="12" cy="12" r="10"/></svg></main>
            <footer>Below fold</footer>"#;
        let header = tiny_http::Header::from_bytes("Content-Type", "text/html").expect("header");
        request.respond(tiny_http::Response::from_string(html).with_header(header)).expect("fixture");
    });
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Canvas").expect("design");
    let args = json!({"designId":design.id,"url":url,"width":640,"height":480,"fullPage":true});
    let (result, ..) = crate::capture::capture(&db, "Codex", &args, || ()).unwrap_or_else(|e| panic!("{}", e.0));
    fixture.join().expect("fixture");
    assert_eq!(db.recent_agent_edit(&design.id, design.revision + 1).expect("recent edit").as_deref(), Some("Codex"));
    assert_eq!(result["images"], 1);
    assert_eq!(result["textRuns"], 4);
    assert_eq!(result["revision"], design.revision + 1);
    let doc = db.get(&design.id).expect("design").document;
    assert_eq!(doc.roots.len(), 1);
    let html = doc.to_html();
    assert!(html.contains("Editable") && html.contains("heading") && html.contains("Below fold") && html.contains("Search"));
    assert!(html.contains("/api/asset/") && !html.contains("private"));
}

#[test]
#[ignore = "requires Chrome or SHEET_CHROME"]
fn chrome_captures_an_updated_page_into_the_same_frame() {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("fixture");
    let url = format!("http://{}/", server.server_addr());
    let fixture = std::thread::spawn(move || {
        let mut versions = ["Old headline", "New headline"].into_iter().peekable();
        while versions.peek().is_some() {
            let request = server.recv_timeout(std::time::Duration::from_secs(12)).expect("request").expect("navigation");
            let headline = if request.url() == "/" { versions.next().expect("version") } else { "" };
            let html = format!("<title>Fixture</title><style>body{{margin:0}}main{{background:#124578;height:300px;color:white}}</style><main>{headline}</main>");
            let header = tiny_http::Header::from_bytes("Content-Type", "text/html").expect("header");
            request.respond(tiny_http::Response::from_string(html).with_header(header)).expect("fixture");
        }
    });
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Canvas").expect("design").id;
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |args: Value| ctx.call("captureWebsite", &args).unwrap_or_else(|e| panic!("{}", e.0));
    let first = call(json!({"designId":design,"url":url,"width":640,"height":480}));
    let second = call(json!({"designId":design,"url":url,"width":800,"height":600,"replaceId":first["frameId"],"expectedRevision":first["revision"]}));
    fixture.join().expect("fixture");
    assert_eq!((&second["frameId"], &second["replaced"], &second["width"]), (&first["frameId"], &json!(true), &json!(800)));
    let doc = db.get(&design).expect("design").document;
    assert_eq!(doc.roots, [first["frameId"].as_str().expect("frame")]);
    let html = doc.to_html();
    assert!(html.contains("New headline") && !html.contains("Old headline"));
}

#[test]
fn write_html_returns_named_ids_for_data_name_elements() {
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Named").expect("design");
    let pages = crate::canvas_layout::PageCache::default();
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &pages };
    let written = ctx.call("writeHtml", &json!({
        "designId": design.id,
        "html": "<style>.s{color:#fff}</style><div data-name='Shell' class='s'><main data-name='Stage'></main><aside data-name='Queue'></aside><p>Plain</p></div>",
    })).unwrap_or_else(|e| panic!("{}", e.0));
    let shell = written["rootIds"][0].as_str().expect("shell id");
    assert_eq!(written["namedIds"]["Shell"], shell);
    assert!(written["namedIds"]["Stage"].as_str().is_some());
    assert!(written["namedIds"]["Queue"].as_str().is_some());
    assert!(written["namedIds"].as_object().is_some_and(|m| m.len() == 3));
    assert!(written["stylesheetIds"].as_array().is_some_and(|a| a.len() == 1));

    let plain = ctx.call("writeHtml", &json!({
        "designId": design.id,
        "parentId": shell,
        "html": "<span>Unnamed</span>",
    })).unwrap_or_else(|e| panic!("{}", e.0));
    assert!(plain.get("namedIds").is_none());
}

#[test]
fn write_html_keeps_the_layer_when_a_replacement_holds_no_markup() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let design = call(addr, &sid, "createDesign", json!({"name":"Replace"})).0["id"].clone();
    let written = call(addr, &sid, "writeHtml", json!({"designId":design,"html":"<main style='width:200px;height:100px'><p>Keep me</p></main>"})).0;
    let frame = &written["rootIds"][0];
    let read = || call(addr, &sid, "getWebDocument", json!({"designId":design})).0;
    let before = read();
    let css = "<style>main{color:red}</style>";
    for html in [css, " <style>main{color:red}</style> ", "<!-- later -->", " <!-- later --> ", "   ", "\t", " \n "] {
        for extra in [json!({}), json!({"cssScope":"local"}), json!({"preview":"final"})] {
            let mut args = json!({"designId":design,"replaceId":frame,"html":html,"idempotencyKey":"swap","expectedRevision":1});
            args.as_object_mut().expect("arguments").extend(extra.as_object().cloned().expect("options"));
            let (reply, failed) = call(addr, &sid, "writeHtml", args);
            let kept = read()["document"]["nodes"].get(frame.as_str().expect("frame")).is_some();
            assert!(failed && kept, "{html:?} {extra}: failed={failed} kept={kept} {reply}");
            assert!(reply.as_str().is_some_and(|e| e.contains("replacement markup") && e.contains("nothing was changed")), "{reply}");
        }
    }
    assert_eq!(read(), before);

    // The refusals left the retry key free, and CSS alone still appends.
    let (swap, failed) = call(addr, &sid, "writeHtml", json!({"designId":design,"replaceId":frame,"html":"<main>New</main>","idempotencyKey":"swap","expectedRevision":1}));
    assert!(!failed && swap["revision"] == 2, "{swap}");
    let (styles, failed) = call(addr, &sid, "writeHtml", json!({"designId":design,"html":css}));
    assert!(!failed && styles["applied"] == true && styles["rules"] == 1, "{styles}");
    disconnect(addr, &sid);
}

#[test]
fn agent_guidance_does_not_take_revision_zero_for_a_blank_design() {
    let context = listed_tool("context")["description"].as_str().expect("context description");
    for text in [crate::INSTRUCTIONS, context] {
        let line = text.lines().find(|line| line.contains("revision 0"));
        assert!(line.is_none(), "Git imports hold layers at revision 0, but agents are told: {line:?}");
        assert!(text.contains("blank:true"));
    }
    for tool in crate::tool_catalog::listed().as_array().expect("listed tools") {
        assert!(!tool.to_string().contains("revision 0"), "incorrect guidance in {}", tool["name"]);
    }
    assert!(crate::TOOLS_JSON.contains("blank:true"));
}

#[test]
fn write_html_warns_about_css_it_keeps_but_does_not_draw() {
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Unrendered").expect("design").id;
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |name, args: Value| ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0));
    let html = "<style>.a{float:left;direction:rtl;margin-inline-start:auto}</style><div class='a' style='vertical-align:super;unicode-bidi:isolate'>A</div>";
    let written = call("writeHtml", json!({"designId":design,"html":html}));
    let warnings = written["warnings"].as_array().expect("warnings");
    let warning = warnings.iter().filter_map(Value::as_str).find(|w| w.contains("does not draw")).expect("unrendered warning");
    assert!(warning.contains("`float`") && warning.contains("`vertical-align`"), "{warning}");
    assert!(!warning.contains("direction") && !warning.contains("inline") && !warning.contains("unicode-bidi"), "{warning}");
    let plain = call("writeHtml", json!({"designId":design,"html":"<p dir='rtl' style='text-align:right'>שלום</p>"}));
    assert_eq!(plain["warnings"], json!([]), "{plain}");

    // Component placement styles and slot content count too.
    let module = r#"export function Tag({children}: {children?: ReactNode}) { return <div><i>{children}</i></div> }"#;
    let revision = plain["revision"].clone();
    call("importComponent", json!({"designId":design,"expectedRevision":revision,"symbol":"Tag","path":"src/Tag.tsx","code":module}));
    let placed = call("writeHtml", json!({"designId":design,"html":"<Tag style='float:left'><b style='hyphens:auto'>Slot</b></Tag>"}));
    let warning = placed["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|w| w.contains("does not draw")).unwrap_or_default();
    assert!(warning.contains("`float`") && warning.contains("`hyphens`"), "{placed}");
}

#[test]
fn comment_context_reads_a_comment_on_main_without_a_draft() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let design = call(addr, &sid, "createDesign", json!({"name": "Review"})).0["id"].clone();
    let frame = call(addr, &sid, "createFrame", json!({"designId": design, "width": 300, "height": 200})).0;
    let thread = call(addr, &sid, "createComment", json!({"designId": design, "nodeId": frame["frameId"], "body": "Spacing"})).0["id"].clone();
    let (context, failed) = call(addr, &sid, "getCommentContext", json!({"designId": design, "commentId": thread, "includeImage": false}));
    assert!(!failed, "getCommentContext refused a comment on Main: {context}");
    assert_eq!(context["thread"]["id"], thread);
}

#[test]
fn the_insert_shader_tool_lists_every_shader() {
    let tool = listed_tool("insert");
    let ops = tool["inputSchema"]["properties"]["op"]["enum"].as_array().expect("insert operations");
    assert!(ops.iter().any(|op| op == "insertShader"));
    let named: Vec<_> = tool["inputSchema"]["properties"]["shader"]["enum"].as_array().expect("shader enum")
        .iter().map(|v| v.as_str().expect("shader name")).collect();
    assert_eq!(named, sheet_shaders::all().iter().map(|s| s.name.as_str()).collect::<Vec<_>>());
}

#[test]
fn list_comments_leaves_subtree_html_out_unless_asked() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let tool = |name: &str, args: Value| {
        let (value, failed) = call(addr, &sid, name, args);
        assert!(!failed, "{name}: {value}");
        value
    };
    let design = tool("createDesign", json!({"name": "Orders"}))["id"].clone();
    let rows: String = (1..=200).map(|i| format!("<li><span>Order {i}</span><span>Paid</span></li>")).collect();
    let written = tool("writeHtml", json!({"designId": design, "html": format!("<main><section data-name='Orders'><ul data-name='Rows'>{rows}</ul></section></main>")}));
    let containers = [&written["rootIds"][0], &written["namedIds"]["Orders"], &written["namedIds"]["Rows"]];
    for node in containers {
        tool("createComment", json!({"designId": design, "nodeId": node, "body": "Tighten the rows"}));
    }

    let compact = tool("listComments", json!({"designId": design}));
    let threads = compact.as_array().expect("threads");
    assert_eq!(threads.len(), containers.len());
    for thread in threads {
        assert_eq!(thread["html"], Value::Null, "a listing carries no subtree unless asked");
        assert_eq!(thread["nodeExists"], true);
        assert_eq!(thread["body"], "Tighten the rows");
    }
    assert!(!compact.to_string().contains("Order 200"), "no field repeats the rows");
    assert_eq!(tool("listComments", json!({"designId": design, "includeHtml": false})), compact);

    let mut full = tool("listComments", json!({"designId": design, "includeHtml": true}));
    for thread in full.as_array_mut().expect("threads") {
        let context = tool("getCommentContext", json!({"designId": design, "commentId": thread["id"], "includeImage": false}));
        let html = thread["html"].take();
        assert!(html.as_str().is_some_and(|h| h.contains("Order 1<") && h.contains("Order 200<")), "{html}");
        assert_eq!(html, context["nodes"][0]["html"]);
    }
    assert_eq!(full, compact, "HTML is the only difference");

    let listed = listed_tool("review");
    assert_eq!(listed["inputSchema"]["properties"]["includeHtml"], json!({"type": "boolean", "default": false}));
}

#[test]
fn comment_context_describes_one_revision_while_another_agent_writes() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let (reader, writer) = (client(addr, "codex"), client(addr, "claude"));
    let tool = |sid: &str, name: &str, args: Value| {
        let (value, failed) = call(addr, sid, name, args);
        assert!(!failed, "{name}: {value}");
        value
    };
    let design = tool(&reader, "createDesign", json!({"name": "Review"}))["id"].clone();
    // Every anchored node holds the whole list, so a read spends its time between the
    // document it describes and the styles it reports. A commit lands there on most reads.
    let names: Vec<_> = (0..20).map(|i| format!("Layer {i}")).collect();
    let open: String = names.iter().map(|name| format!("<div data-name='{name}'>")).collect();
    let rows: String = (0..200).map(|i| format!("<p>Row {i}</p>")).collect();
    let written = tool(&reader, "writeHtml", json!({"designId": design, "html": format!("{open}{rows}{}", "</div>".repeat(names.len()))}));
    let ids: Vec<_> = names.iter().map(|name| written["namedIds"][name].clone()).collect();
    let outer = ids[0].as_str().expect("outer layer");
    // Each commit records its own revision as the width.
    let resize = |revision: i64| tool(&writer, "applyWebTransaction", json!({
        "designId": design, "expectedRevision": revision,
        "transaction": {"id": format!("resize-{revision}"), "label": "Resize", "operations": [{
            "type": "node.patch", "id": outer, "patch": {"kind": "element", "styles": {"width": format!("{}px", 1000 + revision + 1)}}
        }]},
    }))["revision"].as_i64().expect("saved revision");
    let first = resize(written["revision"].as_i64().expect("revision"));
    let thread = tool(&reader, "createComment", json!({
        "designId": design, "body": "Too wide", "anchor": {"kind": "region", "pageId": null, "rect": [0, 0, 400, 300], "nodeIds": ids}
    }))["id"].clone();

    // A fixed number of reads, and a writer that stops with the reader: a failure on
    // either side ends the test instead of leaving the other one running.
    let reads = std::thread::scope(|scope| {
        let reads = scope.spawn(|| (0..24).map(|_| {
            tool(&reader, "getCommentContext", json!({"designId": design, "commentId": thread, "includeImage": false}))
        }).collect::<Vec<_>>());
        let mut revision = first;
        while !reads.is_finished() { revision = resize(revision); }
        reads.join().expect("every read succeeds while the design changes")
    });
    let mut seen = std::collections::BTreeSet::new();
    let mut torn = Vec::new();
    for context in &reads {
        let revision = context["revision"].as_i64().expect("revision");
        let width = format!("{}px", 1000 + revision);
        seen.insert(revision);
        assert!(context["nodes"][0]["html"].as_str().is_some_and(|h| h.contains(&format!("width:{width}"))), "the HTML is from revision {revision}");
        let (styled, drawn) = (&context["computed"]["revision"], &context["computed"]["nodes"][outer]["styles"]["width"]);
        if *styled != revision || *drawn != width {
            torn.push(format!("revision {revision} ({width}) came with styles from {styled} ({drawn})"));
        }
    }
    assert!(seen.len() > 1, "the other agent committed between reads");
    assert!(torn.is_empty(), "{} of {} reads mixed two revisions: {torn:#?}", torn.len(), reads.len());
}

#[test]
fn repeated_section_rewrites_keep_comments_ids_and_one_copy_of_the_rules() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let run = |name: &str, args: Value| {
        let (reply, failed) = call(addr, &sid, name, args);
        assert!(!failed, "{name}: {reply}");
        reply
    };
    let design = run("createDesign", json!({"name": "Rewrites"}))["id"].clone();
    let section = |ids: [&str; 3], edit: usize| format!(
        "<style>.card{{padding:{edit}px}}</style><section data-name='Plans' data-sheet-node='{}'>\
         <div class='card' data-name='Card' data-sheet-node='{}'><h2 data-name='Title' data-sheet-node='{}'>Pro {edit}</h2></div></section>",
        ids[0], ids[1], ids[2],
    );
    let first = run("writeHtml", json!({"designId": design, "html": section(["", "", ""], 0), "cssScope": "local"}));
    let named = |reply: &Value, name: &str| reply["namedIds"][name].as_str().unwrap_or_default().to_owned();
    let [plans, card, title] = ["Plans", "Card", "Title"].map(|name| named(&first, name));
    run("createComment", json!({"designId": design, "nodeId": title, "body": "Shorter name?"}));
    let document = || run("getWebDocument", json!({"designId": design}));
    let before = document();
    let ids = |read: &Value| read["document"]["nodes"].as_object().expect("nodes").keys().cloned().collect::<Vec<_>>();
    // A comment elsewhere names a layer this section does not own.
    let aside = run("writeHtml", json!({"designId": design, "html": "<aside>Aside</aside>"}))["rootIds"][0].clone();

    for edit in 1..=5 {
        let reply = run("writeHtml", json!({
            "designId": design, "replaceId": plans, "html": section([&plans, &card, &title], edit), "cssScope": "local",
        }));
        assert_eq!(reply["rootIds"], json!([plans]), "edit {edit}");
        assert_eq!([named(&reply, "Card"), named(&reply, "Title")], [card.clone(), title.clone()]);
    }
    let css = run("getWebCSS", json!({"designId": design}))["css"].as_str().expect("css").to_owned();
    assert_eq!(css.matches(".card").count(), 1, "{css}");
    assert!(css.contains("padding:5px"), "{css}");
    let html = run("getWebHTML", json!({"designId": design}))["html"].as_str().expect("html").to_owned();
    assert!(html.contains(&format!("data-sheet-node=\"{title}\"")) && html.contains("Pro 5"), "{html}");
    let threads = run("listComments", json!({"designId": design, "includeHtml": true}));
    let thread = &threads.as_array().or_else(|| threads["comments"].as_array()).expect("threads")[0];
    assert_eq!(thread["nodeExists"], true, "{thread}");
    assert!(thread["html"].as_str().is_some_and(|html| html.contains("Pro 5")), "{thread}");

    // The section cannot claim the aside.
    let reply = run("writeHtml", json!({
        "designId": design, "replaceId": plans, "cssScope": "local",
        "html": format!("<section><b data-name='Taken' data-sheet-node={aside}>Taken</b></section>"),
    }));
    assert_ne!(named(&reply, "Taken"), aside.as_str().expect("aside"));
    let after = document();
    assert!(ids(&after).iter().any(|id| *id == aside), "{after}");
    assert!(ids(&before).contains(&plans) && ids(&after).contains(&plans));
}

#[test]
fn reads_stay_lean_unless_more_is_asked_for() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let (sid, _) = post(addr, None, &json!({"id":1, "method":"initialize", "params":{"clientInfo":{"name":"codex"}}}));
    let tool = |name: &str, args: Value| {
        let (value, err) = call(addr, &sid, name, args);
        assert!(!err, "{name}: {value}");
        value
    };
    let design = tool("createDesign", json!({"name":"Lean"}))["id"].clone();
    let written = tool("writeHtml", json!({"designId":design,"html":"<div>First</div><div>Second</div>"}));
    let html = tool("getWebHTML", json!({"designId":design,"rootId":written["rootIds"][0]}))["html"].to_string();
    assert!(html.contains("First") && !html.contains("Second"), "{html}");
    assert!(call(addr, &sid, "getWebHTML", json!({"designId":design,"rootId":"nope"})).1);
    assert!(tool("listDesigns", json!({}))[0].get("openHint").is_none());

    let presets = tool("listFramePresets", json!({}));
    let paper = presets.as_array().expect("groups").iter().find(|g| g["id"] == "paper").expect("paper");
    assert!(paper.get("presets").is_none() && paper["omitted"].as_u64() > Some(0), "{paper}");
    let paper = tool("listFramePresets", json!({"group":"paper"}));
    assert_eq!(paper[0]["presets"][0]["name"], "A4");
    assert!(call(addr, &sid, "listFramePresets", json!({"group":"poster"})).1);

    let (message, err) = call(addr, &sid, "getWebDocument", json!({"designId":design,"nodesOnly":true}));
    assert!(err && message.to_string().contains(written["rootIds"][0].as_str().expect("root")), "{message}");

    // A second agent's presence is noted once on reads, and on every write.
    let (other, _) = post(addr, None, &json!({"id":1, "method":"initialize", "params":{"clientInfo":{"name":"claude"}}}));
    let footer = |name: &str, args: Value| {
        let (_, r) = post(addr, Some(&other), &operation_request(2, name, args));
        r["result"]["content"][1]["text"].as_str().map(str::to_owned)
    };
    let names_codex = |note: Option<String>| note.is_some_and(|n| n.starts_with("Also working in this design: Codex:"));
    assert!(names_codex(footer("getWebCSS", json!({"designId":design}))));
    assert_eq!(footer("getWebCSS", json!({"designId":design})), None);
    assert!(names_codex(footer("setText", json!({"designId":design,"nodeId":written["rootIds"][0],"text":"Mine"}))));

    // Each design keeps its own record of what was said.
    let second = tool("createDesign", json!({"name":"Second"}))["id"].clone();
    tool("getWebCSS", json!({"designId":second}));
    assert!(names_codex(footer("getWebCSS", json!({"designId":second}))));
    assert_eq!(footer("getWebCSS", json!({"designId":design})), None);
    assert_eq!(footer("getWebCSS", json!({"designId":second})), None);
}

#[test]
fn a_replacement_agent_under_a_reused_name_is_noted_on_the_next_read() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let observer = client(addr, "codex");
    let (created, _) = call(addr, &observer, "createDesign", json!({"name":"Roster"}));
    let design = created["id"].as_str().expect("design").to_owned();
    let notes = |sid: &str| {
        let (_, r) = post(addr, Some(sid), &mcp_request(2, "inspect", json!({"op":"getWebCSS","designId":design})));
        let footer = r["result"]["content"][1]["text"].as_str();
        assert!(footer.is_none_or(|n| n.starts_with("Also working in this design: Claude:")) || sid != observer, "{r}");
        usize::from(footer.is_some())
    };
    let first = client(addr, "claude");
    notes(&first);
    assert_eq!(notes(&observer), 1);
    assert_eq!(notes(&observer), 0, "the same company is not repeated");
    disconnect(addr, &first);
    let second = client(addr, "claude");
    notes(&second);
    assert_eq!(notes(&observer), 1, "a new session took the released name");
    assert_eq!(notes(&observer), 0);
}

#[test]
fn heavy_reads_take_fields_a_scope_and_a_budget() {
    let dir = tempfile::tempdir().expect("directory");
    let addr = crate::spawn("127.0.0.1:0", dir.path().join("sheet.db"), Default::default()).expect("server");
    let sid = client(addr, "codex");
    let tool = |name: &str, args: Value| {
        let (value, err) = call(addr, &sid, name, args);
        assert!(!err, "{name}: {value}");
        value
    };
    let design = tool("createDesign", json!({"name":"Budget"}))["id"].clone();
    let write = |class: &str| tool("writeHtml", json!({"designId":design,"html":format!(
        "<style>:root{{--{class}:red;--{class}-idle:blue}}.{class}{{color:var(--{class})}}</style><main data-name='{class}'><p class='{class}'>{}</p></main>", "Copy ".repeat(200),
    )}))["rootIds"][0].as_str().expect("root").to_owned();
    let (first, second) = (write("one"), write("two"));
    let read = |name: &str, mut args: Value| { args["designId"] = design.clone(); tool(name, args) };

    let whole = read("getWebDocument", json!({}));
    let some = read("getWebDocument", json!({"fields":["stylesheets","roots","roots"]}));
    assert_eq!(some["revision"], whole["revision"]);
    assert_eq!(some["document"], json!({"roots":whole["document"]["roots"],"stylesheets":whole["document"]["stylesheets"],"stylesheetOrder":whole["document"]["stylesheetOrder"]}));
    let nodes = read("getWebDocument", json!({"rootId":first,"fields":["nodes"]}))["document"].clone();
    assert_eq!(nodes.as_object().expect("document").len(), 1);
    assert_eq!(nodes["nodes"].as_object().expect("nodes").len(), 3);

    // A rule or variable the subtree cannot use is left out.
    let css = read("getWebCSS", json!({"rootId":first}))["css"].as_str().expect("css").to_owned();
    assert!(css.contains("--one:red") && css.contains(".one{") && !css.contains("two") && !css.contains("idle"), "{css}");
    assert!(read("getWebCSS", json!({}))["css"].as_str().is_some_and(|css| css.contains(".two{") && css.contains("--one-idle")));

    for name in ["getWebDocument", "getWebHTML"] {
        let over = read(name, json!({"maxBytes":600}));
        assert_eq!((&over["status"], &over["revision"]), (&json!("tooLarge"), &whole["revision"]), "{name}: {over}");
        assert!(over["bytes"].as_u64() > Some(600) && over.to_string().len() <= 600, "{name}: {over}");
        assert_eq!(over["layers"], json!([{"id":first,"name":"one","layers":3},{"id":second,"name":"two","layers":3}]), "{name}");
        let within = read(name, json!({"maxBytes":100_000}));
        assert_eq!(within, read(name, json!({})), "{name}");
    }
    // maxBytes on getWebHTML accounts for JSON escaping, not just raw html.len().
    let raw_html = read("getWebHTML", json!({"rootId":first}));
    let html_len = raw_html["html"].as_str().expect("html").len();
    let json_len = raw_html.to_string().len();
    assert!(json_len > html_len, "escaped HTML JSON must exceed raw html length");
    let tight = read("getWebHTML", json!({"rootId":first,"maxBytes":html_len.max(512)}));
    assert_eq!(tight["status"], "tooLarge", "raw html.len() must not bypass JSON maxBytes: {tight}");
    assert_eq!(tight["bytes"], json!(json_len));
    // Scoped getWebDocument preserves full Document shape without cloning.
    let scoped = read("getWebDocument", json!({"rootId":first}));
    assert_eq!(scoped["document"]["roots"], json!([first]));
    assert_eq!(scoped["document"]["nodes"].as_object().expect("nodes").len(), 3);
    assert_eq!(scoped["document"]["stylesheets"], whole["document"]["stylesheets"]);

    // Scoped CSS on a nested layer preserves inherited ancestor and html/body wrapper rules while pruning unrelated siblings.
    let themed = tool("writeHtml", json!({"designId":design,"html":
        "<style>body{--body-ink:teal}.theme{--accent:green}.label{color:var(--accent);border-color:var(--body-ink)}.other{color:orange}</style><section class='theme'><span data-name='Label' class='label'>Hi</span></section>"
    }));
    let label_id = themed["namedIds"]["Label"].as_str().expect("label");
    let nested_css = read("getWebCSS", json!({"rootId":label_id}))["css"].as_str().expect("css").to_owned();
    assert!(
        nested_css.contains("body{--body-ink:teal}")
            && nested_css.contains(".theme{--accent:green}")
            && nested_css.contains(".label{")
            && !nested_css.contains(".other")
            && !nested_css.contains(".two"),
        "{nested_css}"
    );

    // Incoming sibling interactions (toggleClass / playAnimation) keep targeted rules, keyframes and their variables.
    let interactive = tool("writeHtml", json!({"designId":design,"html":
        "<style>:root{--pulse-bg:purple;--unused-bg:black}.active{color:red}@keyframes pulse{to{background:var(--pulse-bg)}}@keyframes unused{to{opacity:0}}</style><button data-name='Trigger'>Go</button><div data-name='Panel'>Body</div>"
    }));
    let trigger = interactive["namedIds"]["Trigger"].as_str().expect("trigger");
    let panel = interactive["namedIds"]["Panel"].as_str().expect("panel");
    tool("setInteractions", json!({"designId":design,"nodeId":trigger,"interactions":[
        {"id":"a","trigger":{"kind":"click"},"action":{"kind":"toggleClass","target":panel,"class":"active"}},
        {"id":"b","trigger":{"kind":"focus"},"action":{"kind":"playAnimation","target":panel,"name":"pulse"}}
    ]}));
    let panel_css = read("getWebCSS", json!({"rootId":panel}))["css"].as_str().expect("css").to_owned();
    assert!(
        panel_css.contains(".active{color:red}")
            && panel_css.contains("@keyframes pulse")
            && panel_css.contains("--pulse-bg:purple")
            && !panel_css.contains("@keyframes unused")
            && !panel_css.contains("--unused-bg"),
        "{panel_css}"
    );
    for (name, args) in [
        ("getWebDocument", json!({"fields":[]})),
        ("getWebDocument", json!({"fields":["revision"]})),
        ("getWebDocument", json!({"fields":["nodes"],"rootId":first,"nodesOnly":true})),
        ("getWebDocument", json!({"cursor":"1.a"})),
        ("getWebHTML", json!({"maxBytes":1})),
        ("getWebCSS", json!({"maxBytes":"all"})),
        ("getWebCSS", json!({"rootId":"nope"})),
    ] {
        let mut args = args;
        args["designId"] = design.clone();
        assert!(call(addr, &sid, name, args.clone()).1, "{name} {args}");
    }
}

#[test]
fn dry_run_reports_new_frame_overflow_without_writing() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let design = db.create("Overflow").expect("design").id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let sid = client(addr, "codex");
    let (initial, error) = call(addr, &sid, "writeHtml", json!({
        "designId":design,
        "html":"<div style='width:100px;height:80px'><div data-name='first' style='height:30px'></div><div data-name='last' style='height:40px;width:120px'></div></div>"
    }));
    assert!(!error, "{initial}");
    let frame = &initial["rootIds"][0];
    let mut args = json!({
        "designId":design,"expectedRevision":initial["revision"],"dryRun":true,
        "transaction":{"id":"grow","label":"Grow first row","operations":[
            {"type":"node.patch","id":initial["namedIds"]["first"],"patch":{"kind":"element","styles":{"height":"60px"}}}
        ]}
    });
    let run = |args: &Value| call(addr, &sid, "applyWebTransaction", args.clone());
    let (plain, error) = run(&args);
    assert!(!error && plain.get("frameOverflow").is_none(), "{plain}");
    args["checkOverflowIn"] = frame.clone();
    let (preview, error) = run(&args);
    assert!(!error, "{preview}");
    assert_eq!(preview["frameOverflow"], json!({
        "frameId":frame,"total":1,"warnings":[
            {"nodeId":initial["namedIds"]["last"],"edge":"bottom","pixels":20.0}
        ]
    }));
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["valid"], true);

    let mut exact_fit = args.clone();
    exact_fit["transaction"]["operations"][0]["patch"]["styles"]["height"] = json!("40px");
    let (clean, error) = run(&exact_fit);
    assert!(!error, "{clean}");
    assert_eq!(clean["frameOverflow"], json!({"frameId":frame,"total":0,"warnings":[]}));

    let mut image = args.clone();
    image["transaction"]["operations"][0]["patch"] = json!({
        "kind":"element","tag":"img","attributes":{"src":"https://example.invalid/test.png"}
    });
    let (unresolved, error) = run(&image);
    assert!(!error, "{unresolved}");
    assert_eq!(unresolved["frameOverflow"]["incomplete"], true, "{unresolved}");

    let mut nested = args.clone();
    nested["checkOverflowIn"] = initial["namedIds"]["first"].clone();
    assert!(run(&nested).1);
    args["dryRun"] = json!(false);
    assert!(run(&args).1);
    assert_eq!(json!(db.current_design(&design).unwrap().0.revision), initial["revision"]);
}

#[test]
fn dry_run_frame_overflow_handles_multipage_and_moves_across_frames() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let design = db.create("MultiOverflow").expect("design").id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let sid = client(addr, "codex");

    // Multi-frame Page 1: moving a tall child from F0 into F1 must report overflow on F1.
    let (p1, err) = call(addr, &sid, "writeHtml", json!({
        "designId": design,
        "html": "<div data-name='F0' style='position:absolute;left:0px;top:0px;width:200px;height:200px'><div data-name='Tall' style='height:150px'>t</div></div>\
                 <div data-name='F1' style='position:absolute;left:240px;top:0px;width:200px;height:100px'><div data-name='Base' style='height:40px'>b</div></div>"
    }));
    assert!(!err, "{p1}");
    let (moved, err) = call(addr, &sid, "applyWebTransaction", json!({
        "designId": design, "expectedRevision": p1["revision"], "dryRun": true,
        "checkOverflowIn": p1["namedIds"]["F1"],
        "transaction": {"id": "mv", "label": "Move in", "operations": [
            {"type": "node.move", "id": p1["namedIds"]["Tall"], "parentId": p1["namedIds"]["F1"], "order": 1000}
        ]}
    }));
    assert!(!err, "{moved}");
    assert_eq!(moved["frameOverflow"], json!({
        "frameId": p1["namedIds"]["F1"],
        "total": 1,
        "warnings": [{"nodeId": p1["namedIds"]["Tall"], "edge": "bottom", "pixels": 90.0}]
    }));

    // Page 2 frame: repeated checks preserve Page 2 parent context.
    let (p2, err) = call(addr, &sid, "createPage", json!({"designId": design, "name": "Page 2", "width": 800, "height": 600}));
    assert!(!err, "{p2}");
    let (p2w, err) = call(addr, &sid, "writeHtml", json!({
        "designId": design, "pageId": p2["pageId"],
        "html": "<div data-name='P2F' style='width:200px;height:100px'><div data-name='A' style='height:40px'>a</div><div data-name='B' style='height:40px'>b</div></div>"
    }));
    assert!(!err, "{p2w}");
    let grow = |h, revision: &Value| json!({
        "designId": design, "expectedRevision": revision,
        "transaction": {"id": format!("p2_{h}"), "label": "Grow", "operations": [
            {"type": "node.patch", "id": p2w["namedIds"]["A"], "patch": {"kind": "element", "styles": {"height": format!("{h}px")}}}
        ]}
    });
    let preview = |h, revision: &Value| {
        let mut args = grow(h, revision);
        args["dryRun"] = json!(true);
        args["checkOverflowIn"] = p2w["namedIds"]["P2F"].clone();
        let (out, err) = call(addr, &sid, "applyWebTransaction", args);
        assert!(!err && out["fresh"] == true, "{out}");
        out["frameOverflow"].clone()
    };
    for h in [80, 90] {
        assert_eq!(preview(h, &p2w["revision"]), json!({
            "frameId": p2w["namedIds"]["P2F"],
            "total": 1,
            "warnings": [{"nodeId": p2w["namedIds"]["B"], "edge": "bottom", "pixels": (h + 40 - 100) as f64}]
        }));
    }

    // Once saved, B already crosses the bottom edge. The old baseline must expire.
    let (saved, err) = call(addr, &sid, "applyWebTransaction", grow(80, &p2w["revision"]));
    assert!(!err && saved["applied"] == true, "{saved}");
    assert_eq!(preview(90, &saved["revision"])["total"], 0);
}

#[test]
fn dry_run_frame_overflow_preserves_fractional_offsets() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("db");
    let design = db.create("Fractional positions").expect("design").id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).expect("server");
    let sid = client(addr, "codex");
    let (initial, error) = call(addr, &sid, "writeHtml", json!({
        "designId":design,
        "html":"<div style='position:relative;left:0px;width:100px;height:100px'>\
                <div style='position:relative;left:64.001px;width:36px;height:10px'></div>\
                <div data-name='outside' style='position:relative;left:0.25px;width:100px;height:20px'></div>\
                <div data-name='inset' style='position:relative;left:10px;width:90px;height:20px'></div>\
                <div data-name='flush' style='position:relative;width:100px;height:20px'></div>\
                <div style='position:relative;left:32px;width:68px;height:20px'>\
                <div data-name='nested' style='position:relative;left:32px;width:36px;height:20px'></div></div></div>"
    }));
    assert!(!error, "{initial}");
    let frame = &initial["rootIds"][0];
    let flush = &initial["namedIds"]["flush"];
    let preview = |id: &Value, left: &str| {
        let (out, error) = call(addr, &sid, "applyWebTransaction", json!({
            "designId":design,"expectedRevision":initial["revision"],"dryRun":true,"checkOverflowIn":frame,
            "transaction":{"id":"move","label":"Move","operations":[
                {"type":"node.patch","id":id,"patch":{"kind":"element","styles":{"position":"relative","left":left}}}
            ]}
        }));
        assert!(!error, "{out}");
        out["frameOverflow"].clone()
    };
    // Translating the frame leaves the existing quarter-pixel crossing unchanged.
    assert_eq!(preview(frame, "0.375px")["total"], 0);
    // Both inset layers fit even when adding nested offsets loses precision.
    for left in ["64.02px", "0.02px", "120.1px"] {
        assert_eq!(preview(frame, left)["total"], 0, "{left}");
    }
    let nested = &initial["namedIds"]["nested"];
    assert_eq!(preview(nested, "32.25px")["warnings"], json!([
        {"nodeId":nested,"edge":"right","pixels":0.25}
    ]));
    assert_eq!(preview(flush, "0.25px")["warnings"], json!([
        {"nodeId":flush,"edge":"right","pixels":0.25}
    ]));
}

#[test]
fn mcp_pdf_pages_preserve_order_scope_and_file_safety() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).unwrap();
    let design = db.create("Deck").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).unwrap();
    let sid = client(addr, "codex");
    let (written, err) = call(addr, &sid, "writeHtml", json!({
        "designId":design, "html":"<div style='width:120px;height:60px;background:red'></div><div style='width:40px;height:80px'><img src='/api/asset/missing' width='20' height='20'/></div>"
    }));
    assert!(!err, "{written}");
    let ids = &written["rootIds"];
    let roots = json!([ids[1], ids[0], ids[1], null]);
    let export = |args| call(addr, &sid, "exportDesign", args);
    let mut args = json!({"designId":design,"format":"pdf","rootIds":roots,"pixelRatio":2});
    let (legacy, err) = export(args.clone());
    assert!(!err && legacy["pageCount"] == 4);
    args["format"] = json!("pdf-deck");
    let (file, err) = export(args.clone());
    assert!(!err && file["pageCount"] == 4);
    assert_eq!(file["data"], legacy["data"]);
    assert_eq!(file["mimeType"], "application/pdf");
    assert!(file["filename"].as_str().unwrap().ends_with(".pdf"));
    assert_eq!(file["revision"], written["revision"]);
    assert_eq!(file["complete"], false);
    assert_eq!(file["encoding"], "base64");
    assert!(file.get("width").is_none() && file.get("height").is_none());
    for (i, page) in file["pages"].as_array().unwrap().iter().enumerate() {
        assert_eq!(page["page"], i + 1);
        assert_eq!(page["rootId"], roots[i]);
        assert_eq!(page["complete"], i == 1);
    }
    assert_eq!(file["pages"][0]["width"], 80);
    assert_eq!(file["pages"][1]["height"], 120);
    assert_eq!(file["skippedImages"].as_array().unwrap().len(), 1);
    for i in [0, 2, 3] {
        assert_eq!(file["pages"][i]["skippedImages"], file["skippedImages"]);
    }
    assert_eq!(file["pages"][1]["skippedImages"], json!([]));
    let pdf = sheet_db::b64::decode(file["data"].as_str().unwrap()).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("/Count 4 "));
    let target = dir.path().join("deck.pdf");
    args["path"] = json!(target);
    let (saved, err) = export(args.clone());
    assert!(!err && saved.get("data").is_none());
    assert_eq!(std::fs::read(&target).unwrap(), pdf);
    assert!(export(args.clone()).1);
    args["confirmed"] = json!(true);
    std::fs::write(&target, b"original").unwrap();
    let mut missing = args.clone();
    missing.as_object_mut().unwrap().remove("rootIds");
    assert!(export(missing).1);
    for bad in [json!([]), Value::Null, json!("one"), json!([1]), json!([" "]), json!([ids[0],"missing"]), json!(vec![Value::Null; 33])] {
        let mut invalid = args.clone();
        invalid["rootIds"] = bad;
        assert!(export(invalid).1);
    }
    for (key, value) in [("rootId", ids[0].clone()), ("format", json!("png")), ("format", json!("svg"))] {
        let mut invalid = args.clone();
        invalid[key] = value;
        assert!(export(invalid).1);
    }
    assert_eq!(std::fs::read(&target).unwrap(), b"original");
    assert!(!export(args.clone()).1);
    assert_eq!(std::fs::read(&target).unwrap(), pdf);

    // The first page leaves too few pixels for the second, which fits by itself.
    let (large, err) = call(addr, &sid, "writeHtml", json!({
        "designId":design, "html":"<div style='width:4000px;height:4000px'></div>"
    }));
    assert!(!err);
    let mut over = args.clone();
    over["rootIds"] = json!([ids[0], large["rootIds"][0]]);
    let missing = dir.path().join("not-created.pdf");
    let mut new_file = over.clone();
    new_file["path"] = json!(missing);
    assert!(export(new_file).1);
    assert!(!missing.exists());
    let (message, err) = export(over);
    assert!(err && message.as_str().unwrap().contains("PDF page 2: PDF pixel budget exceeded"));
    assert_eq!(std::fs::read(&target).unwrap(), pdf);
}

#[test]
fn mcp_pdf_pages_enforce_cumulative_pixel_and_byte_limits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).unwrap();
    let design = db.create("DeckLimits").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).unwrap();
    let sid = client(addr, "codex");
    let (written, err) = call(addr, &sid, "writeHtml", json!({
        "designId":design,
        "html":"<div style='width:120px;height:60px;background:red'></div><div style='width:120px;height:60px;background:blue'></div><div style='width:100px;height:8200px;background:green'></div>"
    }));
    assert!(!err, "{written}");
    let ids = &written["rootIds"];
    let doc = std::sync::Arc::new(db.get(&design).unwrap().document);
    let view = crate::screenshots::View::from_args(&json!({"pixelRatio": 1}));
    let two = json!([ids[0], ids[1]]);

    let mut meta = json!({});
    let pixel_err = view.pdf_pages_with_limits(&db, doc.clone(), &two, true, 10_000, 8 * 1024 * 1024, &mut meta).unwrap_err().0;
    assert!(pixel_err.starts_with("PDF page 2:"), "{pixel_err}");

    let mut meta = json!({});
    let inline_err = view.pdf_pages_with_limits(&db, doc.clone(), &two, true, 64_000_000, 100, &mut meta).unwrap_err().0;
    assert_eq!(inline_err, "PDF exceeds 8 MiB inline. Pass an absolute path or export fewer pages.");

    let mut meta = json!({});
    let disk_err = view.pdf_pages_with_limits(&db, doc.clone(), &two, false, 64_000_000, 100, &mut meta).unwrap_err().0;
    assert_eq!(disk_err, "PDF exceeds 64 MiB. Use fewer pages or a lower pixelRatio.");

    let mut meta = json!({});
    let full = view.pdf_pages_with_limits(&db, doc.clone(), &two, true, 64_000_000, 8 * 1024 * 1024, &mut meta).unwrap_or_else(|e| panic!("{}", e.0));
    let mut meta = json!({});
    let assembled_err = view.pdf_pages_with_limits(&db, doc, &two, true, 64_000_000, full.len() - 1, &mut meta).unwrap_err().0;
    assert_eq!(assembled_err, "PDF exceeds 8 MiB inline. Pass an absolute path or export fewer pages.");

    let target = dir.path().join("kept.pdf");
    std::fs::write(&target, b"keep").unwrap();
    let (res, err) = call(addr, &sid, "exportDesign", json!({
        "designId":design,"format":"pdf","rootIds":[ids[0], ids[2]],"path":target,"confirmed":true
    }));
    assert!(err, "{res}");
    assert!(res.as_str().unwrap_or_default().contains("PDF page 2:"), "{res}");
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
}

#[test]
fn mcp_export_design_svg_and_pdf_keep_scope_and_overwrite_guards() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let design = sheet_db::Db::open(&path).unwrap().create("Documents").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).unwrap();
    let sid = client(addr, "codex");
    let (written, err) = call(addr, &sid, "writeHtml", json!({
        "designId":design,
        "html":"<div style='width:120px;height:60px;background:red'>Hello</div><div>Neighbour</div>"
    }));
    assert!(!err, "{written}");
    for (format, mime, encoding) in [("svg", "image/svg+xml", "utf8"), ("pdf", "application/pdf", "base64")] {
        let mut args = json!({"designId":design,"rootId":written["rootIds"][0],"format":format,"pixelRatio":2});
        let export = |args: &Value| call(addr, &sid, "exportDesign", args.clone());
        let (inline, error) = export(&args);
        assert!(!error, "{inline}");
        assert_eq!(inline["mimeType"], mime);
        assert_eq!(inline["encoding"], encoding);
        assert_eq!(inline["revision"], written["revision"]);
        let data = inline["data"].as_str().unwrap();
        let bytes = if format == "svg" {
            assert!(data.contains("viewBox=\"0 0 120 60\"") && data.contains("Hello") && !data.contains("Neighbour"));
            data.as_bytes().to_vec()
        } else {
            let pdf = sheet_db::b64::decode(data).unwrap();
            assert!(pdf.starts_with(b"%PDF-1.4") && pdf.ends_with(b"%%EOF\n"));
            assert!(String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 90 45]"));
            pdf
        };
        assert_eq!(inline["bytes"], bytes.len());
        let file = dir.path().join(format!("frame.{format}"));
        args["path"] = json!(file);
        let (saved, error) = export(&args);
        assert!(!error && saved.get("data").is_none(), "{saved}");
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        std::fs::write(&file, b"original").unwrap();
        assert!(export(&args).1);
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
        args["confirmed"] = json!(true);
        assert!(!export(&args).1);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        args["rootId"] = json!("missing");
        assert!(export(&args).1);
    }
}

#[test]
fn mcp_document_exports_report_omissions_without_repeating_sources() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let design = sheet_db::Db::open(&path).unwrap().create("References").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).unwrap();
    let sid = client(addr, "codex");
    let (written, err) = call(addr, &sid, "writeHtml", json!({
        "designId":design,
        "html":r#"<div style="width:140px;height:100px">
            <img data-name="Missing" src="file:///private/fixture.png" style="width:30px;height:30px">
            <svg width="40" height="40"><image href="file:///private/nested.png" width="20" height="20"/></svg>
            <svg width="10" height="10"><circle cx="5" cy="5" r="4"/></svg>
        </div>"#
    }));
    assert!(!err, "{written}");
    for format in ["svg", "pdf"] {
        let mut args = json!({"designId":design,"format":format,"rootId":written["rootIds"][0]});
        let (inline, err) = call(addr, &sid, "exportDesign", args.clone());
        assert!(!err && inline["complete"] == false, "{format}");
        assert_eq!(inline["skippedImages"][0]["nodeId"], written["namedIds"]["Missing"]);
        assert_eq!(inline["skippedImages"][0]["reason"], "blocked");
        assert!(!inline.to_string().contains("/private/"));
        if format == "svg" {
            assert!(inline["data"].as_str().unwrap().contains("<circle"));
            assert!(inline["warnings"].as_array().unwrap().iter().any(|note| note.as_str().unwrap().contains("Inline SVG")));
            let file = dir.path().join("safe.svg");
            args["path"] = json!(file);
            let (saved, err) = call(addr, &sid, "exportDesign", args);
            assert!(!err && saved["warnings"] == inline["warnings"]);
            assert_eq!(std::fs::read_to_string(file).unwrap(), inline["data"]);
        }
    }
}

#[test]
fn mcp_document_exports_check_nested_svg_without_losing_spaced_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let design = sheet_db::Db::open(&path).unwrap().create("Nested artwork").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).unwrap();
    let sid = client(addr, "codex");
    let png = dir.path().join("embedded.png");
    image::RgbImage::from_pixel(2, 3, image::Rgb([255, 0, 0])).save(&png).unwrap();
    let data = crate::base64_encode(&std::fs::read(png).unwrap());
    let html = format!(r#"<div style="width:80px;height:80px"><svg width="50" height="50"><image href="data:image/png;base64,{data}" width="30" height="30"/></svg></div>"#);
    let (written, err) = call(addr, &sid, "writeHtml", json!({"designId":design,"html":html,"preview":"final"}));
    assert!(!err, "{written}");
    assert_eq!(written["preview"]["complete"], true);
    assert_eq!(written["finished"], true);
    let with_attrs = |attrs: &str, inner: &str, format: &str| {
        let html = format!(r#"<div style="width:80px;height:80px"><svg width="50" height="50" {attrs}>{inner}</svg></div>"#);
        let (written, err) = call(addr, &sid, "writeHtml", json!({"designId":design,"html":html}));
        assert!(!err, "{written}");
        let (result, err) = call(addr, &sid, "exportDesign", json!({
            "designId":design,"rootId":written["rootIds"][0],"format":format
        }));
        assert!(!err, "{format}");
        result
    };
    let export = |inner: &str, format: &str| with_attrs("", inner, format);
    for gap in ["", " "] {
        let file = export(&format!(r#"<rect width="5" height="5"/>{gap}<circle cx="10" cy="10" r="5"/>"#), "svg");
        assert_eq!(file["complete"], true);
        assert!(file["data"].as_str().unwrap().contains("<circle"));
    }
    let styled = export(r#"<rect style="--ink:#111;color:var(--ink)" width="5" height="5"/>"#, "svg");
    assert_eq!(styled["complete"], true);
    assert!(styled["data"].as_str().unwrap().contains("--ink"));
    let file = export(r#"<rect width="25" height="20" style="background-image:image-set('relative.png' 1x)"/>"#, "svg");
    assert_eq!(file["complete"], false);
    assert!(!file.to_string().contains("relative.png"));
    let pdf = export(r#"<image href="/api/asset/missing" width="30" height="30"/>"#, "pdf");
    assert_eq!(pdf["complete"], false);
    assert_eq!(pdf["skippedImages"][0]["reason"], "unverified");
    assert!(!pdf.to_string().contains("/api/asset/missing"));
    let filter = export(r#"<defs><filter id="f"><feImage href="/api/asset/missing"/></filter></defs><rect width="20" height="20" filter="url(#f)"/>"#, "pdf");
    assert_eq!(filter["complete"], false);
    assert_eq!(filter["skippedImages"][0]["reason"], "unverified");
    for (tag, attr) in [
        ("g", r#"style="opacity:0""#), ("g", r#"display="none""#), ("defs", r#"display="none""#),
        ("g", r#"visibility="hidden""#), ("g", r#"style="visibility:hidden""#),
    ] {
        let group = format!(r#"<{tag} {attr}><image id="p" href="/api/asset/missing" width="30" height="30"/></{tag}>"#);
        let hidden = export(&group, "pdf");
        assert_eq!(hidden["complete"], true);
        assert_eq!(hidden["skippedImages"], json!([]));
        let refs = r##"<use href="#p"/><use href="#p"/>"##;
        for inner in [format!("{group}{refs}"), format!("{refs}{group}")] {
            let used = export(&inner, "pdf");
            assert_eq!(used["complete"], false);
            assert_eq!(used["skippedImages"].as_array().unwrap().len(), 1);
        }
    }
    for (attr, tag) in [("fill", "pattern"), ("stroke", "pattern"), ("mask", "mask"), ("filter", "filter"), ("marker-start", "marker")] {
        let image = if tag == "filter" { "feImage" } else { "image" };
        let inner = format!(r#"<defs display="none"><{tag} id="paint"><{image} href="/api/asset/missing"/></{tag}></defs><rect width="20" height="20" {attr}="url(#paint)"/>"#);
        let file = export(&inner, "pdf");
        assert_eq!(file["skippedImages"][0]["reason"], "unverified", "{attr}");
    }
    let chain = export(r##"<defs display="none"><pattern id="a"><image href="/api/asset/missing"/></pattern><pattern id="b" href="#a"/></defs><rect width="20" height="20" fill="url(#b)"/>"##, "pdf");
    assert_eq!(chain["complete"], false);
    let pattern = r#"<defs><pattern display="none" id="p"><image href="/api/asset/missing"/></pattern></defs>"#;
    let root = with_attrs(r#"fill="url(#p)""#, &format!(r#"{pattern}<rect width="20" height="20"/>"#), "pdf");
    assert_eq!(root["complete"], false);
    let unused = export(&format!(r#"{pattern}<g visibility="hidden" fill="url(#p)"><rect width="20" height="20"/></g>"#), "pdf");
    assert_eq!(unused["complete"], true);
    for (inner, complete) in [
        (r#"<g fill="url(#p)"><rect fill="lime" width="20" height="20"/></g>"#, true),
        (r#"<g fill="url(#p)"><rect width="20" height="20"/></g>"#, false),
        (r#"<g fill="url(#p)"><g fill="none"><rect fill="inherit" width="20" height="20"/></g></g>"#, true),
        (r#"<g stroke="url(#p)"><line x2="20" y2="20"/></g>"#, false),
        (r#"<g fill="url(#p)"><line x2="20" y2="20"/></g>"#, true),
        (r#"<g fill="url(#p)"><text y="20">A</text></g>"#, false),
        (r##"<defs><rect id="r" width="20" height="20"/></defs><use href="#r" fill="url(#p)"/>"##, false),
        (r##"<defs><rect id="r" width="20" height="20"/></defs><g fill="url(#p)"><use href="#r" fill="lime"/></g>"##, true),
        (r##"<defs><pattern id="q"><rect width="20" height="20"/></pattern></defs><g fill="url(#p)"><rect fill="url(#q)" width="20" height="20"/></g>"##, true),
    ] {
        assert_eq!(export(&format!("{pattern}{inner}"), "pdf")["complete"], complete, "{inner}");
    }
    let hidden = export(r#"<style>.gone{display:none}</style><rect width="5" height="5"/><circle class="gone" r="5"/>"#, "svg");
    assert_eq!(hidden["complete"], true, "{hidden}");
    assert!(!hidden["data"].as_str().unwrap().contains("<circle"));
    for tag in ["defs", "symbol", "pattern", "mask", "marker"] {
        let unused = export(&format!(r#"<{tag}><image href="/api/asset/missing"/></{tag}>"#), "pdf");
        assert_eq!(unused["complete"], true, "{tag}");
    }
    let removed = export(r##"<defs style="display:none"><image id="p" href="/api/asset/missing"/></defs><use href="#p"/>"##, "pdf");
    assert_eq!(removed["complete"], true);
    let inherited = export(&format!(r#"{pattern}<g visibility="hidden" fill="url(#p)"><rect visibility="visible" width="20" height="20"/></g>"#), "pdf");
    assert_eq!(inherited["complete"], false);
    let restored = export(r##"<defs><g id="x" visibility="hidden"><image visibility="visible" href="/api/asset/missing"/></g></defs><use visibility="hidden" href="#x"/>"##, "pdf");
    assert_eq!(restored["complete"], false);
    let links = export(r##"<defs><rect id="ok" width="20" height="20"/><image id="bad" href="/api/asset/missing"/></defs><use href="#ok" xlink:href="#bad"/>"##, "pdf");
    assert_eq!(links["complete"], true);
    let symbol = export(r##"<symbol display="NONE" id="s"><image href="/api/asset/missing"/></symbol><use href="#s"/>"##, "pdf");
    assert_eq!(symbol["complete"], true);
    let upper = export(r#"<defs><mask id="m"><image href="/api/asset/missing"/></mask></defs><rect mask="URL(#m)" width="30" height="30"/>"#, "pdf");
    assert_eq!(upper["complete"], false);
    let via_use = export(&format!(r##"{pattern}<defs><g id="x" visibility="hidden"><rect visibility="visible" width="30" height="30"/></g></defs><g visibility="hidden" fill="url(#p)"><use href="#x"/></g>"##), "pdf");
    assert_eq!(via_use["complete"], false);
    let duplicate = export(r##"<defs><rect id="d"/><image id="d" href="/api/asset/missing"/></defs><use href="#d"/>"##, "pdf");
    assert_eq!(duplicate["complete"], false);
    let primitive = export(r#"<defs><filter id="f" visibility="hidden"><feImage display="none" href="/api/asset/missing"/></filter></defs><rect visibility="hidden" filter="url(#f)" width="30" height="30"/>"#, "pdf");
    assert_eq!(primitive["complete"], false);
    let paint = export(r#"<defs><pattern id="pat" visibility="hidden"><image href="/api/asset/missing"/></pattern></defs><rect fill="url(#pat)" width="30" height="30"/>"#, "pdf");
    assert_eq!(paint["complete"], false);
    let trimmed = export(r##"<defs><image id=" d " href="/api/asset/missing"/><view id="d"/></defs><use href="#d"/>"##, "pdf");
    assert_eq!(trimmed["complete"], false);
    for attr in [r#"display="NONE""#, r#"opacity="0""#] {
        let suppressed = export(&format!(r##"{pattern}<defs><g id="x" visibility="hidden"><rect visibility="visible" width="30" height="30"/></g></defs><g visibility="hidden" fill="url(#p)"><use {attr} href="#x"/></g>"##), "pdf");
        assert_eq!(suppressed["complete"], true);
    }
    for (attrs, tag, extra) in [
        (r#"xmlns="""#, "g", ""),
        (r#"xmlns:s="http://www.w3.org/2000/svg""#, "s:g", ""),
        ("", "g", r#"<lineargradient id="r"/>"#),
    ] {
        let inner = format!(r##"<defs><{tag} id="r"><image href="/api/asset/missing"/></{tag}>{extra}</defs><use href="#r"/>"##);
        assert_eq!(with_attrs(attrs, &inner, "pdf")["complete"], false, "{attrs}");
    }
    let foreign = export(&format!(r##"{pattern}<defs><g id="x" visibility="hidden"><rect visibility="visible"/></g></defs><g visibility="hidden" fill="url(#p)"><use xmlns="urn:other" href="#x"/></g>"##), "pdf");
    assert_eq!(foreign["complete"], true);
    let ns = r#"xmlns:s="http://www.w3.org/2000/svg" xmlns:l="http://www.w3.org/1999/xlink""#;
    let alias = with_attrs(ns, r##"<defs><image s:id="t" href="/api/asset/missing"/><s:use id="r" l:href="#t"/></defs><use href="#r"/>"##, "pdf");
    assert_eq!(alias["complete"], false);
    let wrapped = with_attrs(ns, &format!(r##"{pattern}<defs><g id="x" visibility="hidden"><rect visibility="visible"/></g></defs><g visibility="hidden" fill="url(#p)"><g xmlns="urn:other"><s:use l:href="#x"/></g></g>"##), "pdf");
    assert_eq!(wrapped["complete"], true);
    // Attributes keep authored order, so whichever of the alias and the plain key comes last wins.
    for prefix in ["a", "s"] {
        let attrs = format!(r#"xmlns:{prefix}="http://www.w3.org/2000/svg""#);
        let image = with_attrs(&attrs, &format!(r#"<image {prefix}:display="none" display="inline" href="/api/asset/missing" width="32" height="32"/>"#), "pdf");
        assert_eq!(image["complete"], false);
        let image = with_attrs(&attrs, &format!(r#"<image display="inline" {prefix}:display="none" href="/api/asset/missing" width="32" height="32"/>"#), "pdf");
        assert_eq!(image["complete"], true);
        let solid = with_attrs(&attrs, &format!(r#"{pattern}<rect {prefix}:fill="url(#p)" fill="lime" width="30" height="30"/>"#), "pdf");
        assert_eq!(solid["complete"], true);
        let patterned = with_attrs(&attrs, &format!(r#"{pattern}<rect fill="lime" {prefix}:fill="url(#p)" width="30" height="30"/>"#), "pdf");
        assert_eq!(patterned["complete"], false);
    }
    let stripped = with_attrs(r#"xmlns:data-svg="http://www.w3.org/2000/svg""#, r##"<defs><rect id="ok"/><image id="r" href="/api/asset/missing"/></defs><use data-svg:href="#ok" href="#r"/>"##, "pdf");
    assert_eq!(stripped["complete"], false);
    for (opacity, hidden) in [("-inf", false), ("-infinity", false), ("-inf%", false), ("0 %", true), ("-1", true)] {
        let image = with_attrs(ns, &format!(r#"<image s:opacity="{opacity}" href="/api/asset/missing" width="32" height="32"/>"#), "pdf");
        assert_eq!(image["complete"], hidden, "{opacity}");
    }
    let opaque = with_attrs(ns, r#"<image s:opacity="0" s:style="opacity:1" href="/api/asset/missing" width="32" height="32"/>"#, "pdf");
    assert_eq!(opaque["complete"], false);
    let styled_paint = with_attrs(ns, &format!(r#"{pattern}<rect fill="url(#p)" s:fill="lime" s:style="fill:url(#p)" width="30" height="30"/>"#), "pdf");
    assert_eq!(styled_paint["complete"], false);
    for css in ["opacity:1!important;opacity:0", "opacity:0;/* comment */ opacity:1", "--x:[a;opacity:0!important;];opacity:1", "**opacity:0!important;opacity:1"] {
        let file = with_attrs(ns, &format!(r#"<image s:style="{css}" href="/api/asset/missing" width="32" height="32"/>"#), "pdf");
        assert_eq!(file["complete"], false);
    }
    let overridden = with_attrs(ns, &format!(r#"{pattern}<rect s:style="fill:url(#p) ! important;fill:lime" width="30" height="30"/>"#), "pdf");
    assert_eq!(overridden["complete"], false);
    let restored_inline = with_attrs(ns, &format!(r#"{pattern}<g s:style="visibility:hidden" fill="url(#p)"><rect s:style="visibility:visible" width="30" height="30"/></g>"#), "pdf");
    assert_eq!(restored_inline["complete"], false);
    let computed = with_attrs(ns, r#"<g visibility="hidden"><image visibility="visible" s:visibility="hidden" href="/api/asset/missing"/></g>"#, "pdf");
    assert_eq!(computed["complete"], false);
    for value in ["inherit", "unset"] {
        let hidden = with_attrs(ns, &format!(r#"{pattern}<g visibility="hidden" fill="url(#p)"><rect s:style="visibility:{value}" width="30" height="30"/></g>"#), "pdf");
        assert_eq!(hidden["complete"], true);
    }
    let invisible = export(r##"<image id="p" visibility="hidden" href="/api/asset/missing"/><use href="#p"/>"##, "pdf");
    assert_eq!(invisible["complete"], true);
    let cycle = export(r##"<use id="loop" href="#loop"/>"##, "pdf");
    assert_eq!(cycle["skippedImages"], json!([]));
}

/// CSS on an SVG can name a `<mask>` inside it, which then cuts the whole box: `mask:url(#m)`.
#[test]
fn mcp_document_exports_check_the_masks_that_css_names_in_an_svg() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let design = sheet_db::Db::open(&path).unwrap().create("Masked artwork").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).unwrap();
    let sid = client(addr, "codex");
    let export = |attrs: &str, inner: &str, format: &str| {
        let html = format!(r#"<div style="width:80px;height:80px"><svg width="50" height="50" {attrs}>{inner}<rect width="50" height="50"/></svg></div>"#);
        let (written, err) = call(addr, &sid, "writeHtml", json!({"designId":design,"html":html}));
        assert!(!err, "{written}");
        let (file, err) = call(addr, &sid, "exportDesign", json!({"designId":design,"rootId":written["rootIds"][0],"format":format}));
        assert!(!err, "{file}");
        file
    };
    let masks = r#"<defs><mask id="m"><image href="/api/asset/missing"/></mask><mask id="n"><rect width="25" height="50" fill="white"/></mask></defs>"#;
    for format in ["pdf", "svg"] {
        let file = export(r#"style="mask:url(#m)""#, masks, format);
        assert_eq!(file["complete"], false, "{format}");
        assert!(!file.to_string().contains("/api/asset/missing"));
    }
    let file = export(r#"style="mask:url(#m)""#, masks, "pdf");
    assert_eq!(file["skippedImages"].as_array().unwrap().len(), 1);
    assert_eq!(file["skippedImages"][0]["reason"], "unverified");
    for (attrs, complete) in [
        ("", true),
        (r#"style="mask:url(#n)""#, true),
        // Any of its layers counts.
        (r#"style="mask-image:url(#n),linear-gradient(#000,#000),url(#m)""#, false),
        (r#"style="-webkit-mask:url('#m') no-repeat""#, false),
        // CSS wins over the attribute, whatever it names instead.
        (r#"mask="url(#m)""#, false),
        (r#"mask="url(#n)" style="mask:url(#m)""#, false),
        (r#"mask="url(#m)" style="mask:url(#n)""#, true),
        (r#"mask="url(#m)" style="mask:linear-gradient(#000,#000)""#, true),
    ] {
        assert_eq!(export(attrs, masks, "pdf")["complete"], complete, "{attrs}");
    }
    // What the mask is made of counts too, wherever it is, and what is around it can't hide it.
    for (inner, complete) in [
        (r##"<image id="p" visibility="hidden" href="/api/asset/missing"/><mask id="m"><use href="#p" visibility="visible"/></mask>"##, true),
        (r##"<defs><image id="p" href="/api/asset/missing"/></defs><mask id="m"><use href="#p"/></mask>"##, false),
        (r#"<mask id="n"><image href="/api/asset/missing"/></mask><mask id="m"><rect width="50" height="50" fill="white" mask="url(#n)"/></mask>"#, false),
        (r#"<g visibility="hidden" opacity="0"><mask id="m"><image href="/api/asset/missing"/></mask></g>"#, false),
        (r#"<mask id="m"><image visibility="hidden" href="/api/asset/missing"/></mask>"#, true),
    ] {
        assert_eq!(export(r#"style="mask:url(#m)""#, inner, "pdf")["complete"], complete, "{inner}");
    }
}

#[test]
fn mcp_document_exports_replace_invalid_xml_characters_with_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.db");
    let design = sheet_db::Db::open(&path).unwrap().create("XML").unwrap().id;
    let addr = crate::spawn("127.0.0.1:0", path, Default::default()).unwrap();
    let sid = client(addr, "codex");
    for inner in ["A&#27;B", r#"<svg width="20" height="20"><rect width="10" height="10" aria-label="first&#12;second"/></svg>"#] {
        let html = format!(r#"<div style="width:80px;height:80px">{inner}</div>"#);
        let (written, err) = call(addr, &sid, "writeHtml", json!({"designId":design,"html":html}));
        assert!(!err, "{written}");
        let (file, err) = call(addr, &sid, "exportDesign", json!({"designId":design,"rootId":written["rootIds"][0],"format":"svg"}));
        assert!(!err && file["complete"] == false, "{file}");
        assert!(file["warnings"][0].as_str().unwrap().contains("XML"));
        assert!(file["data"].as_str().unwrap().contains(char::REPLACEMENT_CHARACTER));
    }
}

#[test]
fn disabling_background_access_cancels_a_launch_waiting_for_the_app_port() {
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().expect("library");
    let path = dir.path().join("sheet.db");
    let settings = dir.path().join("settings.json");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("app port");
    let addr = listener.local_addr().expect("address").to_string();
    let db = path.clone();
    let launch = std::thread::spawn(move || crate::background::run(db, &addr));
    // The first attempt opens the library after checking the default preference.
    let until = Instant::now() + Duration::from_secs(5);
    while !path.exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(path.exists());
    std::fs::write(settings, r#"{"backgroundAgents":false}"#).expect("disable background server");
    assert_eq!(launch.join().expect("background launch"), 0);
}

#[test]
fn the_app_takes_the_address_from_a_background_server_and_agents_keep_their_sessions() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("sheet.db");
    let other = dir.path().join("other.db");
    assert_ne!(crate::background::sessions_path(&path), crate::background::sessions_path(&other));
    let (stop, stopped) = std::sync::mpsc::sync_channel(1);
    let (addr, handle) = crate::serve("127.0.0.1:0", path.clone(), Default::default(), Some(stop)).expect("background");
    let codex = client(addr, "codex");
    let claude = client(addr, "claude-code");
    disconnect(addr, &claude);
    assert!(!crate::background::used(&path));

    let foreign = ureq::post(&format!("http://{addr}{}", crate::background::STOP)).set("Origin", "https://example.com").call();
    assert!(matches!(foreign, Err(ureq::Error::Status(403, _))));
    assert!(stopped.try_recv().is_err());

    // Another library must not stop this background server or steal its address.
    assert!(crate::background::claim(&addr.to_string(), other.clone(), Default::default()).is_err());
    assert!(stopped.try_recv().is_err());

    ureq::post(&format!("http://{addr}{}", crate::background::STOP))
        .set(crate::background::LIBRARY_HEADER, &crate::background::library_id(&path))
        .call().expect("asked to stop");
    stopped.recv_timeout(std::time::Duration::from_secs(2)).expect("stopping");
    handle.finish().expect("saved");
    assert!(crate::background::used(&path));

    let presence = crate::Presence::default();
    let next = crate::spawn("127.0.0.1:0", path.clone(), presence.clone()).expect("app");
    let read = mcp_request(1, "context", json!({"op":"listDesigns"})).to_string();
    let (status, _, reply) = mcp_http(next, "POST", Some(&codex), &read);
    assert_eq!(status, 200);
    let (designs, failed) = call_result(&reply);
    assert!(!failed && designs.is_array(), "{reply}");
    assert_eq!(mcp_http(next, "POST", Some(&claude), &read).0, 404);
    assert!(presence.connected_clients(sheet_db::now_ms()).contains(&crate::AgentKind::Codex));
    // Snapshot was consumed on restore: an ungraceful restart after DELETE must not revive codex.
    disconnect(next, &codex);
    let after_crash = crate::spawn("127.0.0.1:0", path.clone(), Default::default()).expect("after crash");
    assert_eq!(mcp_http(after_crash, "POST", Some(&codex), &read).0, 404);
    assert!(crate::background::used(&path));

    // Only a background server gives its address away.
    let refused = ureq::post(&format!("http://{next}{}", crate::background::STOP))
        .set(crate::background::LIBRARY_HEADER, &crate::background::library_id(&path))
        .call();
    assert!(matches!(refused, Err(ureq::Error::Status(404, _))));
    assert!(crate::background::claim(&next.to_string(), path, Default::default()).is_err());
}

#[test]
fn phone_frames_report_scaled_insets_and_validate_overrides_before_writing() {
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Mobile").expect("design").id;
    let agent = crate::Agent { chat: None, session: String::new(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let call = |name, args: Value| ctx.call(name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0));
    let presets = call("listFramePresets", json!({"group":"phone"}));
    assert!(presets[0]["presets"].as_array().unwrap().iter().any(|p| p["name"] == "Google Pixel 11" && p["device"]["platform"] == "Android"));
    let ios = call("createFrame", json!({"designId":design,"preset":"iPhone 18 Pro"}));
    assert_eq!(ios["device"]["statusBar"], json!({"time":"9:41","battery":100,"signal":4,"wifi":true,"tone":"auto"}));
    assert_eq!(ios["device"]["safeArea"]["top"], 62.);
    let bar = json!({"time":"21:05","battery":61,"signal":2,"wifi":false,"tone":"light"});
    let pixel = call("createFrame", json!({"designId":design,"preset":"Android","width":206,"height":462,"statusBar":bar}));
    assert_eq!(pixel["device"]["statusBar"], bar);
    assert_eq!(pixel["device"]["safeArea"], json!({"top":30.0,"bottom":12.0,"left":0,"right":0}));
    assert_eq!(pixel["device"]["id"], "pixel-11");
    let id = pixel["frameId"].as_str().unwrap();
    let (doc, revision) = crate::tools::load(&db, &design).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(revision, 2);
    assert_eq!(doc.element(id).unwrap().attributes["data-sheet-status-time"], "21:05");
    for bad in [json!({"time":"24:00"}), json!({"time":"9:60"}), json!({"battery":101}), json!({"signal":5}),
        json!({"tone":"blue"}), json!({"wifi":"yes"}), json!({"visible":false}), json!(false)]
    {
        assert!(ctx.call("createFrame", &json!({"designId":design, "preset":"Google Pixel 11", "statusBar":bad})).is_err(), "{bad}");
    }
    assert!(ctx.call("createFrame", &json!({"designId":design, "preset":"Desktop", "statusBar":bar})).is_err());
    let desktop = call("createFrame", json!({"designId":design,"preset":"Desktop"}));
    assert_eq!(desktop["revision"], 3);
    assert!(desktop.get("device").is_none());
}

#[test]
fn sparse_cold_inspection_does_not_replace_the_page_or_reuse_a_stale_proof() {
    use crate::canvas_layout::{Boxes, PageCache};
    use sheet_model::{Node, Transaction, html::Target};
    use std::sync::Arc;

    let db = sheet_db::Db::in_memory().expect("db");
    let cache = PageCache::default();
    let blank = sheet_model::Document::empty("boards", "Boards", 0.);
    let html = (0..160).map(|i| format!(
        "<main style='position:absolute;bottom:15px;left:{}px;width:120px;height:80px;color:#0f5a77'><div style='width:50%;height:4px'></div></main>",
        i * 150
    )).collect::<String>();
    let plan = blank.import_html(&html, Target::Append { parent: None }).expect("html");
    let mut doc = Arc::new(blank.apply(&Transaction::new("Insert", plan.operations)).expect("insert").document);
    let other = &plan.roots[1];
    let target = &plan.roots[140];
    let child = doc.index().children(target)[0].clone();
    let ids = [target.clone(), child.clone()].into();
    for mode in ["absolute", "flow", "flatten"] {
        if mode != "absolute" {
            let Some(Node::Element(e)) = Arc::make_mut(&mut doc).nodes.get_mut(other) else { panic!("root") };
            if mode == "flow" {
                e.styles.insert("position".into(), "relative".into());
                e.styles.insert("height".into(), "2048px".into());
            } else {
                e.styles.insert("position".into(), "absolute".into());
                e.styles.insert("display".into(), "contents".into());
            }
        }
        let sparse = Boxes::new(&doc, &db, &cache).style_boxes(&None, &ids);
        assert_eq!(sparse.rect(&plan.roots[0]).is_none(), mode == "absolute");
        let full = Boxes::new(&doc, &db, &cache).page(&None).clone();
        assert!(full.rect(&plan.roots[0]).is_some());
        let env = sheet_css::Env { viewport: sheet_render::page_box(&doc, &None) };
        let all = sheet_css::StyledTree::inspect(&doc, &None, env, &ids, &full.sizes, Default::default());
        let scoped = sparse.inspect(&doc, &None, &ids);
        for id in &ids {
            assert_eq!(sparse.rect(id), full.rect(id));
            assert_eq!(scoped[id].effective, all[id].effective);
            assert_eq!(scoped[id].declared, all[id].declared);
        }
        assert_eq!(scoped[&child].sources["color"].declaration, all[&child].sources["color"].declaration);
    }
}

#[test]
fn scoped_style_reads_preserve_inheritance_sources_and_cross_frame_rules() {
    use crate::canvas_layout::{Boxes, PageCache};
    use sheet_model::{Transaction, html::Target};

    for css in [
        ":root{--ink:#1749ad}main{color:var(--ink)}",
        ":root{--ink:#1749ad}main+main{color:var(--ink)}main:nth-child(3){color:#9e531f}",
        ":root{--ink:#1749ad}main{container-type:inline-size}@container(min-width:100px){span{color:var(--ink)}}",
    ] {
        let db = sheet_db::Db::in_memory().expect("db");
        let id = db.create("Inspection").expect("design").id;
        let blank = db.get(&id).expect("read").document;
        let body = (0..5).map(|i| format!(
            "<main style='position:absolute;top:10px;left:{}px;width:120px;height:80px'><span>Label</span></main>", i * 150
        )).collect::<String>();
        let plan = blank.import_html(&format!("<style>{css}</style>{body}"), Target::Append { parent: None }).expect("html");
        db.apply(&id, 0, &Transaction::new("Insert", plan.operations), "test").expect("save");
        let (_, doc) = db.current_design(&id).expect("load");
        let cache = PageCache::default();
        let geometry = Boxes::new(&doc, &db, &cache).page(&None).clone();
        let index = doc.index();
        let ids = [plan.roots[1].clone(), index.children(&plan.roots[1])[0].clone(), index.children(&plan.roots[2])[0].clone()].into();
        let env = sheet_css::Env { viewport: sheet_render::page_box(&doc, &None) };
        let full = sheet_css::StyledTree::inspect(&doc, &None, env, &ids, &geometry.sizes, Default::default());
        let scoped = geometry.inspect(&doc, &None, &ids);
        assert_eq!(scoped.len(), 3);
        for id in &ids {
            assert_eq!(scoped[id].effective, full[id].effective, "{css}");
            assert_eq!(scoped[id].declared, full[id].declared, "{css}");
            assert_eq!(scoped[id].sources.len(), full[id].sources.len());
            for (key, source) in &full[id].sources {
                assert_eq!(scoped[id].sources[key].declaration, source.declaration);
                assert_eq!(scoped[id].sources[key].variables, source.variables);
            }
        }
    }
}

#[test]
fn a_chat_write_carries_its_session_tag_without_changing_the_public_agent_label() {
    let dir = tempfile::tempdir().expect("library");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("open");
    let shared = crate::Shared::new(path, Default::default());
    let id = db.create("Card").expect("design").id;
    let input = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"mcp"}}}),
        mcp_request(2, "writeHtml", json!({"designId":id,"html":"<div>Card</div>","expectedRevision":0})),
    ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    let mut out = Vec::new();
    let tag = "chat_abcde12345abcde12345abcde1234567";
    db.begin_chat(tag, &sheet_db::EditorFocus { design_id: id.clone(), ..Default::default() }).expect("turn");
    crate::serve_stdio_as(&shared, &db, input.as_bytes(), &mut out, Some(&format!("codex.{tag}")));
    let edits = db.edits_between(&id, 0, 1).expect("log").expect("revision");
    assert_eq!(edits[0].chat.as_deref(), Some(tag));
    assert_eq!(db.recent_agent_edit(&id,1).expect("activity").as_deref(),Some("Codex"));
}

#[test]
fn chat_scope_survives_server_handoff_and_in_flight_disconnect() {
    let dir = tempfile::tempdir().expect("library");
    let path = dir.path().join("sheet.db");
    let db = sheet_db::Db::open(&path).expect("open");
    let shared = crate::Shared::new(path.clone(), Default::default());
    let tag = "chat_abcde12345abcde12345abcde1234567";
    let client = format!("codex.{tag}");
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}).to_string();
    let agent = crate::mcp(&shared, &db, &init, None, Some(&client)).2.expect("session");
    assert_eq!(agent.chat.as_deref(), Some(tag));
    crate::background::save(&path, &shared.sessions).expect("handoff");
    let next = crate::Shared::new(path.clone(), Default::default());
    crate::background::restore(&path, &next.sessions);
    let restored = next.agent(&agent.session).expect("restored");
    assert_eq!(restored.chat.as_deref(), Some(tag));
    let design = db.create("Inbox").expect("design").id;
    let write = mcp_request(2, "writeHtml", json!({"designId":design,"html":"<div>Card</div>","expectedRevision":0})).to_string();
    // A worker can already hold the Arc when the transport is removed.
    assert!(next.disconnect(&restored.session));
    let reply = crate::mcp(&next,&db,&write,Some(&restored),None).1.expect("reply");
    assert!(call_result(&reply).1, "an inactive turn must be refused");
    assert_eq!(db.revision(&design).expect("read"),Some(0));
    db.begin_chat(tag, &sheet_db::EditorFocus {design_id:design.clone(),..Default::default()}).expect("scope");
    let reply = crate::mcp(&next,&db,&write,Some(&restored),None).1.expect("reply");
    assert!(!call_result(&reply).1,"{reply}");
    assert!(db.chat_owns_range(&design,tag,0,1).expect("writer"));
    let invalid = json!([{"id":"invalid","client":"codex","lastSeen":sheet_db::now_ms(),"chat":"chat_bad"}]);
    std::fs::write(crate::background::sessions_path(&path),invalid.to_string()).expect("write");
    crate::background::restore(&path,&next.sessions);
    assert!(next.agent("invalid").is_none());
}
