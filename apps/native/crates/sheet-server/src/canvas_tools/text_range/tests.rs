use serde_json::{Value, json};

use crate::{Agent, AgentKind, tools::Ctx};

#[test]
fn guarded_edits_and_retries_keep_run_ids_and_respect_the_draft() {
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Poster").expect("design").id;
    let ctx = Ctx {
        db: &db, addr: None, screenshots: &Default::default(), presence: &Default::default(), pages: &Default::default(),
        agent: &Agent { session: "writer".into(), name: "Editor".into(), kind: AgentKind::Other },
    };
    let call = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).map_err(|e| e.0)
    };
    let first = call("writeHtml", json!({
        "html":"<style>:root{--blue:#2248e8;--signal:var(--blue);--gap:4px}</style><p>Radio Hall</p>"
    })).expect("write");
    let title = &first["rootIds"][0];
    let draft = db.create_draft(&design, "Experiment").expect("draft");
    let tool = "styleTextRange";
    let request = json!({
        "nodeId":title, "start":6, "end":10, "color":"var(--signal)", "expectedRevision":1, "idempotencyKey":"signal"
    });
    let mut missing = request.clone();
    missing.as_object_mut().expect("object").remove("expectedRevision");
    assert!(call(tool, missing).is_err());
    let mut missing = request.clone();
    missing.as_object_mut().expect("object").remove("idempotencyKey");
    assert!(call(tool, missing).is_err());
    for (k, v) in [
        ("color", json!("var(--gap)")), ("color", json!("var(--unknown)")), ("color", json!("#abc;opacity:0")),
        ("end", json!(99)), ("start", json!(-1)), ("start", json!("1")), ("fontWeight", json!(0)),
        ("expectedRevision", json!("1")), ("dryRun", json!(true)), ("idempotencyKey", json!(" ")), ("operations", json!([])),
    ] {
        let mut invalid = request.clone();
        invalid[k] = v;
        assert!(call(tool, invalid).is_err(), "{k}");
    }
    assert_eq!(db.revision(&design).expect("unchanged"), Some(1));
    let formatted = call(tool, request.clone()).expect("format");
    let run = &formatted["runIds"][0];
    assert_eq!(formatted["revision"], 2);
    assert!(formatted["changedNodeIds"].as_array().expect("changed").contains(run));
    assert!(call("setText", json!({"nodeId":title,"text":"Flatten"})).is_err());
    let mut stale = request.clone();
    stale["idempotencyKey"] = json!("late");
    assert_eq!(call(tool, stale).expect("stale"), json!({"applied":false,"reason":"stale","revision":2}));
    let mut collision = request.clone();
    collision["color"] = json!("#abc");
    assert!(call(tool, collision).is_err());
    let bold = call(tool, json!({
        "nodeId":run, "start":0, "end":4, "fontWeight":700, "expectedRevision":2, "idempotencyKey":"bold"
    })).expect("bold");
    assert_eq!(bold["runIds"], formatted["runIds"]);
    assert_eq!(bold["revision"], 3);
    let duplicate = call(tool, request.clone()).expect("retry");
    assert_eq!(duplicate["runIds"], formatted["runIds"]);
    assert_eq!(duplicate["duplicate"], true);
    assert_eq!(duplicate["currentRevision"], 3);
    assert_eq!(duplicate["changedNodeIds"], json!([]));
    let mut branch = request;
    branch["draftId"] = json!(draft.id);
    branch["expectedRevision"] = json!(draft.revision);
    let own = call(tool, branch).expect("draft edit");
    assert_eq!(own["revision"], 1);
    assert_ne!(own["runIds"], formatted["runIds"]);
    let (head, doc) = db.current_design(&design).expect("main");
    let run = run.as_str().expect("run id");
    assert_eq!(head.revision, 3);
    assert_eq!(doc.inline_text(run).expect("text").text, "Hall");
    assert_eq!(doc.element(run).expect("run").styles["color"], "var(--signal)");
    assert_eq!(doc.element(run).expect("run").styles["font-weight"], "700");
}

#[test]
fn colour_tokens_must_reach_the_selected_text_through_the_cascade() {
    let db = sheet_db::Db::in_memory().expect("database");
    let design = db.create("Scoped").expect("design").id;
    let ctx = Ctx {
        db: &db, addr: None, screenshots: &Default::default(), presence: &Default::default(), pages: &Default::default(),
        agent: &Agent { session: "writer".into(), name: "Editor".into(), kind: AgentKind::Other },
    };
    let call = |name, mut args: Value| {
        args["designId"] = json!(design);
        ctx.call(name, &args).map_err(|e| e.0)
    };
    let written = call("writeHtml", json!({
        "html":"<style>.other{--signal:#2248e8}.scoped{--local:#e82222}</style><p class='other'>Other</p><p>Plain text</p><p class='scoped'>Scoped text</p>"
    })).expect("write");
    let request = |node: &Value, color: &str, revision| json!({
        "nodeId":node, "start":0, "end":5, "color":color, "expectedRevision":revision, "idempotencyKey":color,
    });
    assert!(call("styleTextRange", request(&written["rootIds"][1], "var(--signal)", 1)).is_err());
    assert_eq!(db.revision(&design).expect("revision"), Some(1));
    let scoped = call("styleTextRange", request(&written["rootIds"][2], "var(--local)", 1)).expect("scoped token");
    let run = scoped["runIds"][0].as_str().expect("run");
    assert_eq!(db.get(&design).expect("doc").document.element(run).expect("run").styles["color"], "var(--local)");
}
