use std::collections::HashSet;
use std::fmt::Write;

use serde_json::{Value, json};
use sheet_db::{Db, EditorFocus};

use crate::tools::{CONTENT_KEY, Ctx, Out};
use crate::{Agent, AgentKind, Shared};

struct Fixture {
    db: Db,
    design: String,
    shared: Shared,
    agent: Agent,
}

impl Fixture {
    fn new() -> Self {
        let db = Db::in_memory().expect("database");
        let design = db.create("Night Shift").expect("design").id;
        let shared = Shared::new(Default::default(), Default::default());
        let agent = Agent { chat: None, session: "reader".into(), kind: AgentKind::Other, name: "Reader".into() };
        Self { db, design, shared, agent }
    }

    fn request(&self, name: &str, mut args: Value) -> Out {
        if !matches!(name, "getSelection" | "listShaders") { args["designId"] = json!(self.design); }
        let ctx = Ctx {
            db: &self.db, addr: None, pages: &self.shared.pages, screenshots: &self.shared.screenshots,
            presence: &self.shared.presence, agent: &self.agent,
        };
        let (reply, note) = self.shared.call_tool(&ctx, name, &args);
        assert!(note.is_none());
        let value = reply?;
        match value[CONTENT_KEY][0]["text"].as_str() {
            Some(text) => Ok(serde_json::from_str(text)?),
            None => Ok(value),
        }
    }

    fn call(&self, name: &str, args: Value) -> Value {
        self.request(name, args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
    }
}

#[test]
fn replay_unrelated_growth_and_find_record_1599() {
    let f = Fixture::new();
    let small = f.call("createFrame", json!({"name":"Small","width":400,"height":70}));
    let only = f.call("writeHtml", json!({
        "parentId":small["frameId"], "html":"<div data-name='Only' style='font-size:20px'>Only here</div>"
    }));
    let read = json!({"rootId":only["rootIds"][0],"nodesOnly":true});
    let before = f.call("getWebDocument", read.clone());
    let catalog = f.call("createPage", json!({"name":"Catalog","open":true}));
    let frame = f.call("createFrame", json!({"pageId":catalog["pageId"],"name":"Long list","width":500,"height":24000}));
    let mut tones = json!({});
    let mut html = String::from("<style>");
    for i in 0..200 {
        tones[format!("tone-{i}")] = json!(format!("#{:06x}", 24576 + i * 17));
        write!(html, ".row{i}{{color:var(--tone-{i});font-size:14px;line-height:20px}}").expect("style");
    }
    html.push_str("</style><section>");
    for i in 0..1600 {
        let text = if i == 1599 { "Find my label".to_string() } else { format!("Aircheck {i}") };
        write!(html, "<div class=\"row{}\" data-name=\"Record {i:04}\">{text}</div>", i % 200).expect("record");
    }
    html.push_str("</section>");
    let all = f.call("setVariables", json!({"variables":tones}));
    assert_eq!(all["variables"].as_object().expect("all variables").len(), 200);
    let changed = f.call("setVariables", json!({"variables":{"tone-45":"#7641D5"},"changedOnly":true}));
    assert_eq!(changed["variables"], json!({"tone-45":"#7641D5"}));
    assert!(changed.to_string().len() < 150);
    let written = f.call("writeHtml", json!({"parentId":frame["frameId"],"html":html}));
    assert_eq!(written["nodes"], 3201);
    assert_eq!(written["rules"], 200);
    let after = f.call("getWebDocument", read);
    assert_eq!(after["nodes"], before["nodes"]);
    assert_eq!(after["total"], 2);
    assert!(before.to_string().len() < 1000 && after.to_string().len() < 1000);
    let full = f.call("getWebDocument", json!({"rootId":only["rootIds"][0]}));
    assert!(full["document"]["stylesheets"].to_string().contains(".row199"));
    assert!(!after.to_string().contains(".row199"));
    let same = f.call("getWebDocument", json!({"ifChangedSince":after["revision"]}));
    assert_eq!(same["status"], "unchanged");
    assert!(same.get("document").is_none());
    let found = f.call("getTreeSummary", json!({"query":"Find my label"}));
    let target = &found["matches"][0];
    assert_eq!(found["total"], 1);
    assert_eq!(target["name"], "Record 1599");
    assert_eq!(target["match"]["field"], "text");
    assert_eq!(target["frameId"], frame["frameId"]);
    assert_eq!(target["pageId"], catalog["pageId"]);
    assert_eq!(target["path"], json!(["Catalog","Long list","section","Record 1599"]));
    assert_eq!(f.call("getTreeSummary", json!({"pageId":null,"query":"Find my label"}))["total"], 0);
    let named = f.call("getTreeSummary", json!({"pageId":catalog["pageId"],"query":"record 1599","field":"name"}));
    assert_eq!(named["matches"][0]["id"], target["id"]);
    let exact = f.call("getWebDocument", json!({"nodeIds":[target["id"],target["match"]["textNodeId"]]}));
    assert_eq!(exact["nodes"][target["match"]["textNodeId"].as_str().expect("id")]["text"], "Find my label");
    let shallow = f.call("getTreeSummary", json!({"rootId":frame["frameId"],"depth":2}));
    assert_eq!(shallow["total"], 2);
    assert!(shallow["outline"].as_str().is_some_and(|s| s.contains("(+1600 children)")));

    let mut args = json!({"rootId":frame["frameId"]});
    let mut lines = Vec::new();
    loop {
        let tree = f.call("getTreeSummary", args.clone());
        assert!(tree.to_string().len() <= 8192);
        assert_eq!(tree["total"], 1602);
        let outline = tree["outline"].as_str().expect("outline");
        assert!((1..=50).contains(&outline.lines().count()));
        lines.extend(outline.lines().map(str::to_owned));
        assert!(lines.len() <= 1602);
        if tree["truncated"] == false { break; }
        args["cursor"] = tree["nextCursor"].clone();
    }
    assert_eq!(lines.len(), 1602);
    for (i, line) in lines[2..].iter().enumerate() { assert!(line.contains(&format!("Record {i:04}"))); }
}

#[test]
fn byte_budget_handles_escapes_oversized_rows_and_cursor_changes() {
    let f = Fixture::new();
    let mut html = format!("<main><div class='{}'>Row 0</div>", "wide ".repeat(600));
    for i in 1..12 { write!(html, "<b data-name='N {i}'>Row {i} — \"✓\" \\</b>").expect("row"); }
    html.push_str("</main>");
    let source = f.call("writeHtml", json!({"html":html}));
    let root = &source["rootIds"][0];
    let subtree = f.call("getWebDocument", json!({"rootId":root,"nodesOnly":true,"limit":1}));
    let next = f.call("getWebDocument", json!({"rootId":root,"nodesOnly":true,"cursor":subtree["nextCursor"],"maxBytes":1024}));
    let (id, _) = next["nodes"].as_object().expect("nodes").iter().find(|(_, row)| row["oversized"] == true).expect("oversized row");
    assert!(next.to_string().len() <= 1024);
    assert!(f.call("getWebDocument", json!({"nodeIds":[id]}))["nodes"][id]["attributes"]["class"].as_str().is_some_and(|s| s.len() > 2000));
    let exact = f.call("getWebDocument", json!({"rootId":root}));
    let mut ids = HashSet::new();
    let mut page = subtree.clone();
    loop {
        for key in page["nodes"].as_object().expect("nodes").keys() { assert!(ids.insert(key.clone())); }
        if page["truncated"] == false { break; }
        page = f.call("getWebDocument", json!({"rootId":root,"nodesOnly":true,"cursor":page["nextCursor"],"maxBytes":1024}));
        assert!(page.to_string().len() <= 1024);
    }
    assert_eq!(ids, exact["document"]["nodes"].as_object().expect("nodes").keys().cloned().collect());
    let first = f.call("getTreeSummary", json!({"rootId":root,"limit":1}));
    let second = f.call("getTreeSummary", json!({"rootId":root,"maxBytes":700,"cursor":first["nextCursor"]}));
    assert!(second["outline"].as_str().is_some_and(|s| s.contains("oversized") && s.contains(id)));
    assert!(second.to_string().len() <= 700);

    let mut args = json!({"query":"row","maxBytes":1024});
    let first = f.call("getTreeSummary", args.clone());
    assert_eq!(first["total"], 12);
    let cursor = &first["nextCursor"];
    assert!(cursor.is_string());
    for changed in [
        json!({"query":"Row 1","cursor":cursor}), json!({"query":"row","rootId":root,"cursor":cursor}),
        json!({"query":"row","pageId":null,"cursor":cursor}), json!({"query":"row","field":"name","cursor":cursor}),
        json!({"query":"row","cursor":"2.bad"}), json!({"query":"row","depth":1,"cursor":cursor}),
    ] {
        assert!(f.request("getTreeSummary", changed).is_err());
    }
    let mut ids = HashSet::new();
    loop {
        let result = f.call("getTreeSummary", args.clone());
        assert!(result.to_string().len() <= 1024);
        for row in result["matches"].as_array().expect("matches") {
            assert!(ids.insert(row["id"].as_str().expect("id").to_owned()));
        }
        if result["truncated"] == false { break; }
        args["cursor"] = result["nextCursor"].clone();
    }
    assert_eq!(ids.len(), 12);
    let changed = f.call("writeHtml", json!({"html":"<div>Another</div>"}));
    assert!(f.request("getTreeSummary", json!({"query":"row","cursor":cursor})).is_err());
    assert!(f.request("getWebDocument", json!({"rootId":root,"nodesOnly":true,"cursor":subtree["nextCursor"]})).is_err());
    assert!(f.request("getWebDocument", json!({
        "rootId":root,"nodesOnly":true,"cursor":subtree["nextCursor"],"ifChangedSince":changed["revision"]
    })).is_err());
}

#[test]
fn authored_token_and_resolved_style_search_follow_the_cascade() {
    let f = Fixture::new();
    f.call("setVariables", json!({
        "variables":{"signal":"#2248E8","signal-alt":"#fff","alias":"var(--signal)"},
        "modes":{"night":{"signal":"#14161B"}}
    }));
    let source = f.call("writeHtml", json!({"html":"
        <style>.mark {background:var(--signal)}</style>
        <main><div class='mark' data-name='Signal'></div><div style='background:var(--alias)' data-name='Grooves'></div>
        <div data-theme='night'><div class='mark' data-name='Night'></div></div>
        <div style='background:var(--signal-alt)'></div></main>"}));
    let styles = f.call("getTreeSummary", json!({"field":"style","query":"#2248e8","property":"background-color"}));
    assert_eq!(styles["total"], 2, "{styles}");
    assert_eq!(styles["matches"][0]["match"]["authored"], "var(--signal)");
    assert_eq!(styles["matches"][1]["match"]["authored"], "var(--alias)");
    let tokens = f.call("getTreeSummary", json!({"field":"token","query":"--signal","rootId":source["rootIds"][0]}));
    assert_eq!(tokens["total"], 2);
    assert_eq!(tokens["matches"][0]["name"], "Signal");
    assert_eq!(tokens["matches"][1]["name"], "Night");
    let night = f.call("getTreeSummary", json!({"field":"style","query":"rgb(20, 22, 27)"}));
    assert_eq!(night["total"], 1, "{night}");
    assert_eq!(night["matches"][0]["name"], "Night");
    let delta = f.call("setVariables", json!({"changedOnly":true,"rename":{"signal":"blue"},"variables":{"signal-alt":null}}));
    assert_eq!(delta["variables"], json!({"blue":"#2248E8","signal":null,"signal-alt":null,"alias":"var(--blue)"}));
    assert_eq!(delta["modes"], json!({"night":{"signal":null,"blue":"#14161B"}}));
    let removed = f.call("setVariables", json!({"changedOnly":true,"deleteModes":["night"]}));
    assert_eq!(removed["modes"], json!({"night":null}));
    assert_eq!(removed["variables"], json!({}));
}

#[test]
fn an_empty_selection_only_marks_a_verified_blank_target() {
    let f = Fixture::new();
    f.db.set_editor_focus(&EditorFocus { design_id: f.design.clone(), ..Default::default() }).expect("focus");
    let compact = json!({"compact":true,"maxBytes":512});
    assert_eq!(f.call("getSelection", compact.clone())["blank"], true);
    assert_eq!(f.call("getSelection", json!({}))["blank"], true);
    assert!(f.call("getSelection", json!({"designId":"another"})).get("blank").is_none());
    f.call("writeHtml", json!({"html":"<main>Existing</main>"}));
    assert!(f.call("getSelection", compact).get("blank").is_none());
    let imported = f.db.get(&f.design).expect("document").document;
    assert!(!crate::tools::is_blank(&imported, 0));
}

#[test]
fn partial_styles_are_opt_in_and_compact_selection_is_guarded() {
    let f = Fixture::new();
    let written = f.call("writeHtml", json!({"html":"<section data-name='Board'><div style='font-weight:700'>Secret</div></section><div>Other</div>"}));
    let roots: Vec<String> = serde_json::from_value(written["rootIds"].clone()).expect("roots");
    let found = f.call("getTreeSummary", json!({"query":"secret"}));
    let target = &found["matches"][0];
    let text = target["match"]["textNodeId"].as_str().expect("leaf");
    let ids = json!([target["id"], "bad", text]);
    assert!(f.request("getComputedStyles", json!({"nodeIds":ids})).is_err());
    let partial = f.call("getComputedStyles", json!({"nodeIds":ids,"partial":true,"includeSources":true}));
    let valid = &partial["nodes"][target["id"].as_str().expect("element")];
    assert!(valid["box"].is_array(), "{partial}");
    assert_eq!(valid["effective"]["font-weight"], "700");
    assert_eq!(partial["errors"]["bad"]["reason"], "notFound");
    assert_eq!(partial["errors"][text]["parentId"], target["id"]);
    assert_eq!(partial["nodes"].as_object().expect("nodes").len(), 3);
    let mut focus = EditorFocus { design_id:f.design.clone(), selection:roots, ..Default::default() };
    f.db.set_editor_focus(&focus).expect("focus");
    let full = f.call("getSelection", json!({"designId":"another"}));
    assert!(full["selection"][0]["html"].as_str().is_some_and(|s| s.contains("Secret")));
    let other = Agent { chat: None, session:"another".into(), kind:AgentKind::Other, name:"Another".into() };
    f.shared.presence.begin(&f.design, &other, "setText", &focus.selection, None);
    let mismatch = f.call("getSelection", json!({"designId":"another","strict":true}));
    assert_eq!(mismatch, json!({"open":true,"status":"mismatch","reason":"design","selection":[]}));
    assert!(!mismatch.to_string().contains("Secret"));
    f.shared.presence.disconnect(&other.session);
    let mut args = json!({"strict":true,"designId":f.design,"draftId":null,"compact":true,"limit":1});
    let compact = f.call("getSelection", args.clone());
    assert_eq!(compact["selection"][0]["frameId"], focus.selection[0]);
    assert!(compact["selection"][0].get("html").is_none());
    assert!(!compact.to_string().contains("Secret"));
    args["cursor"] = compact["nextCursor"].clone();
    assert_eq!(f.call("getSelection", args.clone())["selection"][0]["id"], focus.selection[1]);
    focus.selection.reverse();
    f.db.set_editor_focus(&focus).expect("selection changed");
    assert!(f.request("getSelection", args).is_err());
}

#[test]
fn component_outline_exposes_prop_and_painted_override_without_losing_slots() {
    let f = Fixture::new();
    let code = "export function Station({label,children}: {label: string; children?: ReactNode}) { return <div><strong>{label}</strong><div>{children}</div></div> }";
    let imported = f.call("importComponent", json!({"expectedRevision":0,"symbol":"Station","path":"src/Station.tsx","code":code}));
    let placed = f.call("writeHtml", json!({"html":"<Station label='Live now'><span>Studio 3</span></Station>"}));
    let search = f.call("getTreeSummary", json!({"field":"component","query":"station"}));
    assert_eq!(search["total"], 1);
    let instance = &search["matches"][0]["instanceId"];
    assert_eq!(search["matches"][0]["id"], placed["rootIds"][0]);
    assert_eq!(search["matches"][0]["componentId"], imported["componentId"]);
    assert_eq!(f.call("getTreeSummary", json!({"field":"component","query":imported["componentId"]}))["total"], 1);
    let copy = f.call("getTreeSummary", json!({"query":"Live now","field":"text"}));
    let text = &copy["matches"][0]["match"]["textNodeId"];
    let result = f.call("applyWebTransaction", json!({"expectedRevision":placed["revision"], "transaction":{
        "id":"override","label":"Status copy","operations":[{
            "type":"instance.setOverride","instanceId":instance,"id":text,"override":{"kind":"text","text":"Mic check"}
        }]
    }}));
    assert_eq!(result["applied"], true);
    let tree = f.call("getTreeSummary", json!({}));
    let line = tree["outline"].as_str().expect("outline");
    for expected in ["label=\"Live now\"", "overrides", "Mic check", "[slot]", "Studio 3", instance.as_str().expect("instance"), text.as_str().expect("id")] {
        assert!(line.contains(expected), "{line}");
    }
    assert_eq!(f.call("getTreeSummary", json!({"query":"Mic check"}))["total"], 1);
}

#[test]
fn shader_names_and_labels_expand_individually() {
    let f = Fixture::new();
    let compact = f.call("listShaders", json!({"compact":true}));
    let full = f.call("listShaders", json!({"compact":false}));
    assert_eq!(f.call("listShaders", json!({})), compact, "names are the default");
    assert_eq!(compact.as_array().expect("names").len(), full.as_array().expect("specs").len());
    assert!(compact[0].get("params").is_none());
    assert!(compact[0]["label"].is_string());
    let spec = f.call("listShaders", json!({"shader":compact[0]["name"]}));
    assert_eq!(spec, json!([full[0]]));
    assert!(compact.to_string().len() * 5 < full.to_string().len());
}

#[test]
fn font_preflight_reports_axes_real_faces_and_no_system_paths() {
    let f = Fixture::new();
    let result = f.call("checkFonts", json!({"families":["Inter","IBM Plex Mono","Missing Sheet Font"],"weight":500}));
    let fonts = &result["fonts"];
    assert_eq!(fonts[0]["axes"]["wght"], json!([100.0, 900.0]));
    assert_eq!(fonts[1]["weights"], json!([400, 500, 700]));
    assert_eq!(fonts[1]["embeddable"], true);
    assert_eq!(fonts[1]["rendered"][0]["substituted"], false);
    assert_eq!(fonts[2]["available"], false);
    assert_eq!(fonts[2]["rendered"][0]["substituted"], true);
    assert!(!result.to_string().contains(".ttf"));
    assert!(f.request("checkFonts", json!({"families":["Inter"],"weight":-1})).is_err());
}

#[test]
fn component_receipts_explain_what_will_be_cleared_and_bad_batches_are_atomic() {
    let f = Fixture::new();
    let code = "export function Station({label,children}: {label: string; children?: ReactNode}) { return <div><strong>{label}</strong><div>{children}</div></div> }";
    f.call("importComponent", json!({"expectedRevision":0,"symbol":"Station","path":"src/Station.tsx","code":code}));
    let placed = f.call("writeHtml", json!({"html":"<Station label='On air'><span>Studio 3</span></Station><Station label='Standby'/>"}));
    assert_eq!(placed["instanceCount"], 2);
    let id = &placed["instances"][0]["instanceId"];
    let read = || f.call("getComponent", json!({"instanceId":id,"includeCode":false}));
    let original = read();
    assert!(original.get("code").is_none());
    assert_eq!(original["instance"]["rootId"], placed["rootIds"][0]);
    let text = &original["instance"]["textBindings"][0]["nodeId"];
    let update = json!({"type":"instance.setProps","instanceId":id,"props":{"label":"Live now"}});
    let invalid = json!({"type":"instance.setProps","instanceId":placed["instances"][1]["instanceId"],"props":{"label":814}});
    let result = f.request("applyWebTransaction", json!({"expectedRevision":2,
        "transaction":{"id":"bad","label":"Batch","operations":[update,invalid]}})).expect_err("reject batch");
    assert!(result.0.contains("operations[1]"), "{}", result.0);
    assert_eq!(original, read());
    let result = f.call("applyWebTransaction", json!({"expectedRevision":2,
        "transaction":{"id":"mask","label":"Mask","operations":[{"type":"instance.setOverride","instanceId":id,
            "id":text,"override":{"kind":"text","text":"Mic check"}}]}}));
    assert_eq!(result["maskingOverrides"][0]["prop"], "label");
    let masked = read();
    assert_eq!(masked["instance"]["textBindings"][0]["visibleText"], "Mic check");
    assert_eq!(masked["instance"]["textBindings"][0]["overridden"], true);
    let reset = f.call("resetInstance", json!({"expectedRevision":3,"instanceId":id,"dryRun":true}));
    assert!(reset["changes"].as_array().expect("changes").iter().any(|v| v["action"] == "Remove"));
    assert!(f.request("resetInstance", json!({"expectedRevision":3,"instanceId":id})).is_err());
    assert!(f.request("resetInstance", json!({"expectedRevision":3,"instanceId":id,"slot":"","confirmed":true})).is_err());
    assert_eq!(masked, read());
    let preview = f.call("applyWebTransaction", json!({"expectedRevision":3,"dryRun":true,
        "transaction":{"id":"update","label":"Update","operations":[update]}}));
    assert_eq!(preview["clearedOverrideIds"], json!([text]));
    let result = f.call("setText", json!({"nodeId":text,"expectedRevision":3,"text":"Live now"}));
    assert_eq!(result["edit"], "prop");
    assert_eq!(result["clearedOverrideIds"], json!([text]));
    assert_eq!(read()["instance"]["props"]["label"], "Live now");
    assert_eq!(f.call("getTreeSummary", json!({"query":"Studio 3"}))["total"], 1);
}

#[test]
fn invalid_read_options_fail_closed_and_cannot_turn_into_a_write() {
    let f = Fixture::new();
    let before = f.call("listVariables", json!({}));
    assert!(f.request("setVariables", json!({"variables":{"blue":"#123"},"changedOnly":"yes"})).is_err());
    assert_eq!(before, f.call("listVariables", json!({})));
    for args in [
        json!({"limit":0}), json!({"maxBytes":0}), json!({"pageId":"missing"}), json!({"rootId":"missing"}),
        json!({"query":"  "}), json!({"field":"style"}), json!({"query":"text","field":"bad"}),
    ] {
        assert!(f.request("getTreeSummary", args).is_err());
    }
    assert!(f.request("getWebDocument", json!({"limit":1})).is_err());
    assert!(f.request("getWebDocument", json!({"nodesOnly":true})).is_err());
    assert!(f.request("getComputedStyles", json!({"partial":true,"nodeIds":[false]})).is_err());
}

#[test]
fn search_preserves_the_matched_text_after_unicode_case_expansion() {
    let f = Fixture::new();
    let html = format!("<div data-name='Long'>{}Résumé</div>", "İ".repeat(150));
    f.call("writeHtml", json!({"html":html}));
    let result = f.call("getTreeSummary", json!({"query":"RÉSUMÉ","field":"text"}));
    assert_eq!(result["total"], 1);
    assert!(result["matches"][0]["match"]["value"].as_str().is_some_and(|s| s.ends_with("Résumé")));
}

#[test]
fn search_folds_final_sigma_and_finds_hidden_authored_tokens() {
    let f = Fixture::new();
    f.call("setVariables", json!({"variables":{"signal":"#2248E8"}}));
    let written = f.call("writeHtml", json!({"html":"<main><div data-name='ΟΣ'>ΟΣ</div><div data-name='Muted' style='background-color:var(--signal)'></div></main>"}));
    let names = f.call("getTreeSummary", json!({"query":"Σ","field":"name"}));
    assert_eq!(names["total"], 1, "{names}");
    assert_eq!(names["matches"][0]["match"]["value"], "ΟΣ");
    let text = f.call("getTreeSummary", json!({"query":"σ","field":"text"}));
    assert_eq!(text["total"], 1, "{text}");
    let root = written["rootIds"][0].as_str().expect("root");
    let muted = f.db.get(&f.design).expect("design").document.index().children(root)[1].clone();
    let revision = f.db.revision(&f.design).expect("revision").expect("design");
    let state = sheet_model::LayerState { locked: false, hidden: true };
    let hide = sheet_model::Transaction::new("Hide", vec![sheet_model::Operation::LayerSetState { id: muted.clone(), state }]);
    f.db.apply(&f.design, revision, &hide, "editor").expect("hide");
    let tokens = f.call("getTreeSummary", json!({"field":"token","query":"--signal","property":"background-color"}));
    assert_eq!(tokens["total"], 1, "{tokens}");
    assert_eq!(tokens["matches"][0]["id"], json!(muted));
    assert_eq!(tokens["matches"][0]["match"]["authored"], "var(--signal)");
}

#[test]
fn conditional_reads_validate_their_targets_before_reporting_unchanged() {
    let f = Fixture::new();
    f.call("writeHtml", json!({"html":"<div>One</div>"}));
    let revision = f.call("getWebDocument", json!({}))["revision"].as_i64().expect("revision");
    for since in [revision, revision + 5] {
        assert!(f.request("getWebDocument", json!({"ifChangedSince":since,"rootId":"missing"})).is_err(), "{since}");
        assert!(f.request("getWebDocument", json!({"ifChangedSince":since,"nodeIds":[]})).is_err(), "{since}");
        assert!(f.request("getWebDocument", json!({"ifChangedSince":since,"nodesOnly":true,"rootId":"missing"})).is_err(), "{since}");
    }
    assert_eq!(f.call("getWebDocument", json!({"ifChangedSince":revision}))["status"], "unchanged");
}

#[test]
fn strict_selection_arguments_are_checked_without_an_open_editor() {
    let f = Fixture::new();
    assert!(f.request("getSelection", json!({"strict":true})).is_err());
    assert!(f.request("getSelection", json!({"draftId":"d"})).is_err());
    assert_eq!(f.call("getSelection", json!({"strict":true,"designId":f.design}))["open"], false);
}
