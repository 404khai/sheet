//! UI kits end to end: the server binary, which starts its own kit reader.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

#[test]
fn an_agent_lists_a_kit_and_places_its_jsx() {
    let dir = tempfile::tempdir().expect("directory");
    let code = r#"
        const kit = sheet.listUiKits({ kit: 'shadcn', component: 'button' });
        const { id } = sheet.createDesign({ name: 'Kit' });
        const card = sheet.insertUiKit({ designId: id, code: '<Card><CardHeader className="text-center sm:text-left"><CardTitle>Team</CardTitle></CardHeader><CardFooter><Button variant="outline">Invite</Button></CardFooter></Card>' });
        const button = sheet.insertUiKit({ designId: id, component: 'button', props: { variant: 'destructive' } });
        const html = sheet.getWebHTML({ designId: id, rootId: card.rootIds[0] }).html;
        const refused = [
            { component: 'button', props: { variant: 'nope' } },
            { component: 'buton' },
            { code: '<Nothing />' },
            { component: 'button', parentId: 'gone' },
            {},
        ].map((args) => { try { sheet.insertUiKit({ designId: id, ...args }); return 'accepted'; } catch (e) { return String(e.message ?? e); } });
        return { variants: kit.props.variant.options, card, button, html, refused, components: sheet.listComponents({ designId: id }) };
    "#;
    let input = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"codex"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"execute","arguments":{"code":code}}}),
    ].map(|r| r.to_string()).join("\n");
    let mut server = Command::new(env!("CARGO_BIN_EXE_sheet-mcp")).args(["--stdio", "--code"])
        .env("SHEET_DATA_DIR", dir.path()).env_remove("SHEET_SQLITE_PATH")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("server");
    server.stdin.take().expect("stdin").write_all(input.as_bytes()).expect("requests");
    let out = server.wait_with_output().expect("replies");
    let out = String::from_utf8_lossy(&out.stdout);
    let reply: Value = serde_json::from_str(out.lines().nth(1).expect("reply")).expect("JSON");
    let said = reply["result"]["content"][0]["text"].as_str().expect("text");
    assert_ne!(reply["result"]["isError"], true, "{said}");
    let got: Value = serde_json::from_str(said).expect("result");

    assert!(got["variants"].as_array().is_some_and(|v| v.contains(&json!("outline"))));
    assert_eq!(got["card"]["instances"].as_array().map(Vec::len), Some(1), "{}", got["card"]);
    assert!(got["card"]["namedIds"]["Card Title"].is_string());
    assert_eq!(got["button"]["instances"][0]["component"], got["card"]["instances"][0]["component"], "one Button in the design");
    assert!(got["html"].as_str().is_some_and(|h| h.contains("text-align:left") && !h.contains("text-align:center")), "{}", got["html"]);
    for (refusal, hint) in got["refused"].as_array().expect("refusals").iter().zip(["does not take variant", "listUiKits", "no <Nothing>", "cannot hold layers", "Pass `code`"]) {
        assert!(refusal.as_str().is_some_and(|r| r.contains(hint)), "{refusal} should say {hint}");
    }
}
