//! Code mode end to end: the server binary, which starts its own script workers.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn request(id: usize, method: &str, params: Value) -> String {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string()
}

fn run(id: usize, name: &str, code: &str) -> String {
    request(id, "tools/call", json!({"name":name,"arguments":{"code":code}}))
}

fn serve(input: &[String]) -> Vec<Value> {
    serve_in(tempfile::tempdir().expect("directory").path(), input)
}

fn serve_in(dir: &Path, input: &[String]) -> Vec<Value> {
    let mut server = Command::new(env!("CARGO_BIN_EXE_sheet-mcp")).args(["--stdio", "--code"])
        .env("SHEET_DATA_DIR", dir).env_remove("SHEET_SQLITE_PATH")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("server");
    server.stdin.take().expect("stdin").write_all(input.join("\n").as_bytes()).expect("requests");
    let out = server.wait_with_output().expect("replies");
    assert!(out.status.success(), "the server must outlive every script");
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).expect("reply")).collect()
}

#[test]
fn code_mode_discovers_and_exports_a_pdf_deck() {
    let replies = serve(&[
        run(1, "search", "const p = tools.find(t => t.name === 'exportDesign').inputSchema.properties; return [p.format.enum.includes('pdf-deck'), p.rootIds.maxItems]"),
        run(2, "execute", r#"const d = sheet.createDesign({name:'Deck'});
            const w = sheet.writeHtml({designId:d.id, html:'<div style="width:40px;height:40px;background:red"></div>'});
            const result = sheet.exportDesign({designId:d.id, format:'pdf-deck', rootIds:[w.rootIds[0],null]});
            return [result.pageCount,result.mimeType,result.encoding,result.pages[1].rootId]"#),
    ]);
    assert_eq!(replies[0]["result"]["content"][0]["text"], "[true,32]");
    assert_eq!(replies[1]["result"]["content"][0]["text"], r#"[2,"application/pdf","base64",null]"#);
}

#[test]
fn two_tools_reach_every_operation() {
    let replies = serve(&[
        request(1, "initialize", json!({"clientInfo":{"name":"codex"}})),
        request(2, "tools/list", json!({})),
        run(3, "search", "return tools.filter(t => t.name === 'writeHtml').map(t => t.inputSchema.required)"),
        run(4, "execute", "const d = sheet.createDesign({name:'Code'}); const w = sheet.writeHtml({designId:d.id, html:'<div style=\"width:40px;height:40px;background:red\">Hi</div>', preview:'frame'}); return {id:d.id, revision:w.revision}"),
        run(5, "execute", "sheet.createDesign({name:'Kept'}); sheet.writeHtml({})"),
        run(6, "execute", "return sheet.listDesigns().length"),
        run(7, "execute", "return 'x'.repeat(100000)"),
    ]);
    let result = |i: usize| &replies[i]["result"];
    let text = |i: usize| result(i)["content"][0]["text"].as_str().expect("text");

    let tools = result(1)["tools"].as_array().expect("tools");
    assert_eq!(tools.iter().map(|t| t["name"].as_str().unwrap_or("")).collect::<Vec<_>>(), ["search", "execute"]);
    assert!(result(1).to_string().len() < 3_000);
    assert_eq!(text(2), r#"[["designId","html"]]"#);
    assert!(text(3).contains("\"revision\":1"), "{}", text(3));
    assert_eq!(result(3)["content"][1]["type"], "image");
    assert_eq!(result(4)["isError"], true);
    assert!(text(4).contains("createDesign ran, writeHtml failed"), "{}", text(4));
    assert_eq!(text(5), "2");
    assert!(text(6).contains("byte limit"), "{}", text(6));
}

#[test]
fn hostile_scripts_fail_without_taking_the_server_down() {
    let nested = format!("return {}{}", "[".repeat(100_000), "]".repeat(100_000));
    let scripts = [
        nested.as_str(),
        "let a = []; for (let i = 0; i < 200000; i++) a = [a]; return a",
        "function f() { return f() } return f()",
        "for (;;) {}",
        "for (let i = 0; i < 1e5; i++) for (let j = 0; j < 1e5; j++) {}",
        "let s = 'x'; for (let i = 0; i < 40; i++) s += s; return s.length",
        "return 'x'.repeat(2 ** 30).length",
        "return Array.prototype.indexOf.call({ length: 2 ** 40 }, 1)",
        "return /^(a+)+$/.test('a'.repeat(40) + 'b')",
    ];
    let mut input: Vec<_> = scripts.iter().enumerate().map(|(i, code)| run(i, "execute", code)).collect();
    input.push(run(scripts.len(), "execute", "return 'alive'"));
    let replies = serve(&input);
    for (script, reply) in scripts.iter().zip(&replies) {
        let shown: String = script.chars().take(60).collect();
        assert_eq!(reply["result"]["isError"], true, "{shown}");
    }
    assert_eq!(replies[scripts.len()]["result"]["content"][0]["text"], "\"alive\"");
}

#[test]
fn a_record_keeps_its_value_beside_attachment_labels() {
    use sheet_db::comments::{Anchor, NewComment, NewImage};
    let dir = tempfile::tempdir().expect("directory");
    let db = sheet_db::Db::open(&dir.path().join("sheet.db")).expect("database");
    let design = db.create("References").expect("design").id;
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(3, 2, image::Rgba([42, 12, 81, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("PNG");
    let note = NewComment {
        anchor: Anchor::Node { node_id: "removed".into(), at: None, fallback: None },
        label: "Card", body: "Match the colors", author: "user", markup: vec![], assign: Some("codex"),
    };
    let picture = NewImage { name: "ref.png".into(), thumbnail: png.clone(), png };
    let thread = db.create_comment_with_images(&design, note, &[picture]).expect("comment").id;
    drop(db);

    let code = format!(
        "const c = sheet.getCommentContext({{designId:'{design}', threadId:'{thread}'}}); const w = sheet.waitForComments({{designId:'{design}', timeoutMs:100}}); return [c.thread.id, w[0].id]"
    );
    let replies = serve_in(dir.path(), &[request(1, "initialize", json!({"clientInfo":{"name":"codex"}})), run(2, "execute", &code)]);
    let content = replies[1]["result"]["content"].as_array().expect("content");
    assert_eq!(content[0]["text"], json!([thread, thread]).to_string(), "{}", replies[1]);
    let labels = content.iter().skip(1).filter(|b| b["text"].as_str().is_some_and(|t| t.contains("ref.png"))).count();
    assert!(labels >= 1 && content.iter().any(|b| b["type"] == "image"), "{}", replies[1]);
}

#[test]
fn a_huge_thrown_error_is_cut_to_the_result_limit() {
    let replies = serve(&[
        run(1, "execute", "sheet.createDesign({name:'Kept'}); throw 'é'.repeat(100000)"),
        run(2, "search", "throw 'é'.repeat(100000)"),
    ]);
    for reply in &replies {
        let text = reply["result"]["content"][0]["text"].as_str().expect("text");
        assert_eq!(reply["result"]["isError"], true);
        assert!(text.len() <= 48 * 1024, "{}", text.len());
        assert!(text.contains("cut off"));
    }
    assert!(replies[0].to_string().contains("createDesign ran"));
}

/// One request to a running server; returns the session it opened and the reply.
fn post(addr: &str, path: &str, session: &str, body: &str) -> (String, Value) {
    let mut stream = TcpStream::connect(addr).expect("connect");
    let header = if session.is_empty() { String::new() } else { format!("Mcp-Session-Id: {session}\r\n") };
    write!(stream, "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("send");
    let mut reply = String::new();
    stream.read_to_string(&mut reply).expect("reply");
    let (head, body) = reply.split_once("\r\n\r\n").expect("response");
    let opened = head.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ")).unwrap_or_default().to_owned();
    (opened, serde_json::from_str(body).expect("JSON"))
}

/// The server over HTTP, stopped when dropped.
struct Server(std::process::Child);

impl Server {
    fn start(dir: &Path) -> (Server, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sheet-mcp"))
            .env("SHEET_DATA_DIR", dir).env("SHEET_MCP_ADDR", "127.0.0.1:0")
            .stderr(Stdio::piped()).spawn().expect("server");
        let mut ready = String::new();
        BufReader::new(child.stderr.take().expect("stderr")).read_line(&mut ready).expect("address");
        let addr = ready.split_once("http://").and_then(|(_, rest)| rest.split_once("/mcp")).expect("address").0.to_owned();
        (Server(child), addr)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn every_crossing_in_a_script_is_reported() {
    let dir = tempfile::tempdir().expect("directory");
    let (server, addr) = Server::start(dir.path());
    let open = |name: &str| post(&addr, "/mcp", "", &request(1, "initialize", json!({"clientInfo":{"name":name}}))).0;
    let (first, second) = (open("codex"), open("claude"));
    let tool = |name: &str, args: Value| {
        let reply = post(&addr, "/mcp", &first, &request(2, "tools/call", json!({"name":name,"arguments":args}))).1;
        serde_json::from_str::<Value>(reply["result"]["content"][0]["text"].as_str().expect("text")).expect("JSON")
    };
    let design = tool("createDesign", json!({"name":"Two writers"}))["id"].clone();
    let roots = tool("writeHtml", json!({"designId":design,"html":"<div>One</div><div>Two</div>"}))["rootIds"].clone();
    let texts: Vec<_> = (0..2).map(|i| tool("setText", json!({"designId":design,"nodeId":roots[i],"text":"Mine"}))["textNodeId"].clone()).collect();
    let code = format!("for (const id of {}) sheet.setText({{designId:{design}, nodeId:id, text:'Theirs'}}); return 2", json!(texts));
    let reply = post(&addr, "/mcp?mode=code", &second, &run(3, "execute", &code)).1;
    drop(server);
    let note = reply["result"]["content"][1]["text"].as_str().expect("note");
    // The roster names nodes too, so look only at the warning.
    let warning = note.split_once("crossed another agent's work: ").and_then(|(_, rest)| rest.split_once(". It was applied")).expect("warning").0;
    for id in &texts {
        assert!(warning.contains(id.as_str().expect("id")), "{note}");
    }
}

#[test]
fn a_selection_read_is_noted_under_the_design_it_read() {
    let dir = tempfile::tempdir().expect("directory");
    let (_server, addr) = Server::start(dir.path());
    let open = |name: &str| post(&addr, "/mcp", "", &request(1, "initialize", json!({"clientInfo":{"name":name}}))).0;
    let (first, second) = (open("codex"), open("claude"));
    let design = |name: &str| {
        let reply = post(&addr, "/mcp", &first, &request(2, "tools/call", json!({"name":"createDesign","arguments":{"name":name}}))).1;
        let id = serde_json::from_str::<Value>(reply["result"]["content"][0]["text"].as_str().expect("text")).expect("JSON")["id"].as_str().expect("id").to_owned();
        post(&addr, "/mcp", &first, &request(3, "tools/call", json!({"name":"getWebCSS","arguments":{"designId":id}})));
        id
    };
    let (shown, asked) = (design("Open in the editor"), design("Asked for"));
    let db = sheet_db::Db::open(&dir.path().join("sheet.db")).expect("database");
    db.set_editor_focus(&sheet_db::EditorFocus { design_id: shown.clone(), page_id: None, selection: vec![] }).expect("focus");
    let code = format!("sheet.getWebCSS({{designId:'{asked}'}}); return sheet.getSelection({{designId:'{asked}'}}).designId");
    let reply = post(&addr, "/mcp?mode=code", &second, &run(4, "execute", &code)).1;
    assert_eq!(reply["result"]["content"][0]["text"], json!(shown).to_string(), "{reply}");
    let note = reply["result"]["content"][1]["text"].as_str().expect("note");
    for id in [&shown, &asked] {
        assert!(note.contains(&format!("Design {id}. Also working")), "{note}");
    }
}

#[test]
fn attachment_labels_count_toward_the_result_limit() {
    use sheet_db::comments::{Anchor, NewComment, NewImage};
    let dir = tempfile::tempdir().expect("directory");
    let db = sheet_db::Db::open(&dir.path().join("sheet.db")).expect("database");
    let design = db.create("References").expect("design").id;
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(3, 2, image::Rgba([42, 12, 81, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("PNG");
    let note = NewComment {
        anchor: Anchor::Node { node_id: "removed".into(), at: None, fallback: None },
        label: "Card", body: "Match the colors", author: "user", markup: vec![], assign: None,
    };
    let picture = NewImage { name: "ref.png".into(), thumbnail: png.clone(), png };
    let thread = db.create_comment_with_images(&design, note, &[picture]).expect("comment").id;
    drop(db);

    // One script returns a little less than the limit, one a little more than leaves room for labels.
    let code = |length: usize| format!("sheet.getCommentContext({{designId:'{design}', threadId:'{thread}'}}); return 'x'.repeat({length})");
    let replies = serve_in(dir.path(), &[run(1, "execute", &code(40_000)), run(2, "execute", &code(49_150))]);
    for reply in &replies {
        let content = reply["result"]["content"].as_array().expect("content");
        let text: usize = content.iter().filter_map(|b| b["text"].as_str()).map(str::len).sum();
        assert!(text <= 48 * 1024, "{text}");
    }
    let content = replies[0]["result"]["content"].as_array().expect("content");
    assert!(content.iter().any(|b| b["type"] == "image"));
}

#[test]
fn a_huge_operation_name_does_not_crowd_out_the_error() {
    let replies = serve(&[run(1, "execute", "try { __call('x'.repeat(100000), '{}') } catch (e) {} throw 'boom'")]);
    let text = replies[0]["result"]["content"][0]["text"].as_str().expect("text");
    assert!(text.len() <= 48 * 1024, "{}", text.len());
    assert!(text.contains("boom") && text.contains("Already run"), "{}", &text[..200]);
}

/// The text blocks of a reply, and whether it is an error.
fn said(reply: &Value) -> (String, bool) {
    let content = reply["result"]["content"].as_array().expect("content");
    let text: Vec<_> = content.iter().filter_map(|b| b["text"].as_str()).collect();
    (text.join("\n"), reply["result"]["isError"] == true)
}

#[test]
fn every_way_of_writing_a_script_runs_it_once() {
    let scripts = [
        "async () => { sheet.createDesign({name:'arrow'}); return 1 }",
        "async () => {\n  await sheet.createDesign({name:'semicolon'});\n  return 1;\n}; // done",
        "() => { sheet.createDesign({name:'plain'}); return 1 }",
        "async function main() { sheet.createDesign({name:'declared'}); return 1 }",
        "async (api) => { api.createDesign({name:'argument'}); return 1 };",
        "const d = await sheet.createDesign({name:'awaited'}); return 1",
        "sheet.createDesign({name:'expression'}); 1",
        "(async () => { await null; sheet.createDesign({name:'invoked'}); return 1 })()",
        "await (sheet.createDesign({name:'parenthesised'})); return 1",
    ];
    let mut input: Vec<_> = scripts.iter().enumerate().map(|(i, code)| run(i, "execute", code)).collect();
    input.push(run(90, "execute", "return sheet.listDesigns().map(d => d.name).sort()"));
    input.push(run(91, "search", "async (tools) => tools.length > 50"));
    let replies = serve(&input);
    for (script, reply) in scripts.iter().zip(&replies) {
        assert_eq!(said(reply), ("1".into(), false), "{script}");
    }
    let names = json!(["argument", "arrow", "awaited", "declared", "expression", "invoked", "parenthesised", "plain", "semicolon"]);
    assert_eq!(said(&replies[scripts.len()]).0, names.to_string());
    assert_eq!(said(&replies[scripts.len() + 1]).0, "true");
}

#[test]
fn what_a_script_logs_comes_back() {
    let replies = serve(&[
        run(1, "execute", "console.log('made', {n: 1}); console.warn('careful'); return 2"),
        run(2, "execute", "console.log('before'); throw new Error('boom')"),
        run(3, "execute", "for (let i = 0; i < 100000; i++) console.log('line ' + i); return 3"),
    ]);
    let (text, failed) = said(&replies[0]);
    assert!(!failed && text.starts_with("2\n") && text.contains("made {\"n\":1}\ncareful"), "{text}");
    let (text, failed) = said(&replies[1]);
    assert!(failed && text.contains("boom") && text.contains("before"), "{text}");
    let (text, failed) = said(&replies[2]);
    assert!(!failed && text.len() <= 48 * 1024 && text.contains("line 0"), "{}", text.len());
}

#[test]
fn async_failures_are_never_reported_as_success() {
    let scripts = [
        "[1].forEach(async () => sheet.writeHtml({})); return 1",
        "async () => { throw new Error('boom') }",
        "await sheet.writeHtml({})",
        "await new Promise(() => {})",
        "const again = () => Promise.resolve().then(again); await again()",
    ];
    let mut input: Vec<_> = scripts.iter().enumerate().map(|(i, code)| run(i, "execute", code)).collect();
    input.push(run(90, "execute", "try { await Promise.reject(1) } catch {} return 'handled'"));
    input.push(run(91, "execute", "const unused = 1"));
    let replies = serve(&input);
    for (script, reply) in scripts.iter().zip(&replies) {
        assert!(said(reply).1, "{script}: {reply}");
    }
    assert_eq!(said(&replies[scripts.len()]), ("\"handled\"".into(), false));
    let (text, _) = said(&replies[scripts.len() + 1]);
    assert!(text.contains("no operation ran"), "{text}");
}

#[test]
fn logs_fit_in_whatever_the_result_leaves() {
    let code = |length: usize| format!("console.log('y'.repeat(5000)); return 'x'.repeat({length})");
    let replies = serve(&[run(1, "execute", &code(48_894)), run(2, "execute", &code(40_000))]);
    for reply in &replies {
        let (text, failed) = said(reply);
        assert!(!failed && text.len() <= 48 * 1024 + 1, "{}", text.len());
    }
    assert!(said(&replies[1]).0.contains("Console:\nyyy"));
}

#[test]
fn a_parenthesised_await_still_waits() {
    let replies = serve(&[run(1, "execute", "const n = await (Promise.resolve(1)); return n + 1")]);
    assert_eq!(said(&replies[0]), ("2".into(), false));
}

#[test]
fn a_script_is_read_by_its_syntax_not_its_spelling() {
    // Each script with what it should answer.
    let scripts = [
        ("async function main() { sheet.createDesign({name:'a'}); return 1 };", "1"),
        ("function main() { sheet.createDesign({name:'b'}); return 1 }; // done", "1"),
        ("(0); await (sheet.createDesign({name:'c'})); return 1", "1"),
        ("const note = 'await'; 2", "2"),
        ("// await the result\nconst n = 1; n + 1", "2"),
        ("const awaited = 3; awaited", "3"),
        ("const get = async () => { await null; return 4 }; get()", "4"),
        ("const f = () => 5; const n = f(); function g() { return n }; g()", "5"),
    ];
    let mut input: Vec<_> = scripts.iter().enumerate().map(|(i, (code, _))| run(i, "execute", code)).collect();
    input.push(run(90, "execute", "return sheet.listDesigns().map(d => d.name).sort()"));
    let replies = serve(&input);
    for ((script, expected), reply) in scripts.iter().zip(&replies) {
        assert_eq!(said(reply), ((*expected).to_owned(), false), "{script}");
    }
    assert_eq!(said(&replies[scripts.len()]).0, json!(["a", "b", "c"]).to_string(), "each ran once");
}

#[test]
fn logs_survive_a_script_that_is_stopped() {
    let replies = serve(&[
        run(1, "execute", "console.log('before time'); return Array.prototype.indexOf.call({ length: 2 ** 40 }, 1)"),
        run(2, "execute", "console.log('before memory'); let s = 'x'; for (let i = 0; i < 40; i++) s += s; return s.length"),
    ]);
    for (reply, line) in replies.iter().zip(["before time", "before memory"]) {
        let (text, failed) = said(reply);
        assert!(failed && text.contains(line), "{text}");
    }
}

#[test]
fn nothing_the_script_wrote_runs_after_its_result() {
    let replies = serve(&[
        run(1, "execute", "if (globalThis.__logs) __logs.join = () => { sheet.createDesign({name:'late'}); return '' }; console.log('a'); return 1"),
        run(2, "execute", "return sheet.listDesigns().length"),
    ]);
    assert!(!said(&replies[0]).1);
    assert_eq!(said(&replies[1]).0, "0");
}

#[test]
fn pictures_come_before_logs_in_the_text_budget() {
    use sheet_db::comments::{Anchor, NewComment, NewImage};
    let dir = tempfile::tempdir().expect("directory");
    let db = sheet_db::Db::open(&dir.path().join("sheet.db")).expect("database");
    let design = db.create("References").expect("design").id;
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(3, 2, image::Rgba([42, 12, 81, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).expect("PNG");
    let note = NewComment {
        anchor: Anchor::Node { node_id: "removed".into(), at: None, fallback: None },
        label: "Card", body: "Match the colors", author: "user", markup: vec![], assign: None,
    };
    let picture = NewImage { name: "ref.png".into(), thumbnail: png.clone(), png };
    let thread = db.create_comment_with_images(&design, note, &[picture]).expect("comment").id;
    drop(db);

    // Room for the label or the whole log, not both.
    let code = format!("sheet.getCommentContext({{designId:'{design}', threadId:'{thread}'}}); console.log('y'.repeat(4000)); return 'x'.repeat(45000)");
    let replies = serve_in(dir.path(), &[run(1, "execute", &code)]);
    let content = replies[0]["result"]["content"].as_array().expect("content");
    assert!(content.iter().any(|b| b["type"] == "image"), "the picture was left out");
    let text: usize = content.iter().filter_map(|b| b["text"].as_str()).map(str::len).sum();
    assert!(text <= 48 * 1024, "{text}");
    assert!(said(&replies[0]).0.contains("Console:"));
}

#[test]
fn a_declared_function_cannot_replace_what_the_script_was_given() {
    let replies = serve(&[
        run(1, "search", "async function tools(api) { return api.length > 50 };"),
        run(2, "execute", "function sheet(api) { return typeof api.listDesigns };"),
        run(3, "execute", "function __finish() { return 1 }; // done"),
    ]);
    for (reply, expected) in replies.iter().zip(["true", "\"function\"", "1"]) {
        assert_eq!(said(reply), (expected.to_owned(), false), "{reply}");
    }
}

#[test]
fn a_body_with_return_keeps_its_arguments() {
    let replies = serve(&[
        run(1, "execute", "return arguments.length"),
        run(2, "execute", "const n = await Promise.resolve(2); return n + arguments.length"),
    ]);
    assert_eq!(said(&replies[0]), ("0".into(), false));
    assert_eq!(said(&replies[1]), ("2".into(), false));
}

#[test]
fn logs_already_sent_are_kept_when_a_script_is_stopped() {
    // Far more lines than the server takes in at once, then work it cannot interrupt.
    let replies = serve(&[run(1, "execute", "for (let i = 0; i < 300; i++) console.log('line ' + i); return Array.prototype.indexOf.call({ length: 2 ** 40 }, 1)")]);
    let (text, failed) = said(&replies[0]);
    assert!(failed && text.contains("line 299"), "{text}");
}
