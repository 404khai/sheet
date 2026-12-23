//! Code mode end to end: the server binary, which starts its own script workers.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn request(id: usize, method: &str, params: Value) -> String {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string()
}

fn run(id: usize, name: &str, code: &str) -> String {
    request(id, "tools/call", json!({"name":name,"arguments":{"code":code}}))
}

fn serve(input: &[String]) -> Vec<Value> {
    let dir = tempfile::tempdir().expect("directory");
    let mut server = Command::new(env!("CARGO_BIN_EXE_sheet-mcp")).args(["--stdio", "--code"])
        .env("SHEET_DATA_DIR", dir.path()).env_remove("SHEET_SQLITE_PATH")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("server");
    server.stdin.take().expect("stdin").write_all(input.join("\n").as_bytes()).expect("requests");
    let out = server.wait_with_output().expect("replies");
    assert!(out.status.success(), "the server must outlive every script");
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).expect("reply")).collect()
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
