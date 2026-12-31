use serde_json::{Value, json};
use sheet_db::Db;

use crate::tools::Ctx;
use crate::web::{HOST, device_id};
use crate::{Agent, AgentKind};

fn call(db: &Db, name: &str, args: Value) -> Result<Value, String> {
    let agent = Agent { chat: None, session: String::new(), kind: AgentKind::Other, name: "Agent".into() };
    Ctx { db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() }
        .call(name, &args)
        .map_err(|e| e.0)
}

fn library() -> (tempfile::TempDir, Db, String) {
    let dir = tempfile::tempdir().expect("data dir");
    let db = Db::open(&dir.path().join("sheet.db")).expect("database");
    let design = db.create("Shared").expect("design").id;
    (dir, db, design)
}

#[test]
fn share_design_publishes_a_view_only_link_and_stop_takes_it_down() {
    let (_dir, db, design) = library();
    let device = device_id(&db).expect("device");
    let shared = call(&db, "shareDesign", json!({ "designId": design })).expect("shared");
    assert_eq!(shared["public"], true);
    assert_eq!(shared["localOnly"], false);
    assert_eq!(shared["url"], format!("https://{HOST}/d/{device}/{design}"));
    assert!(db.is_public(&design).expect("visibility"));
    assert_eq!(db.public_designs().expect("public designs"), vec![design.clone()]);

    let one = call(&db, "listShares", json!({ "designId": design })).expect("listed");
    assert_eq!(one["public"], true);
    assert_eq!(one["url"], shared["url"]);
    let all = call(&db, "listShares", json!({})).expect("listed");
    let shares = all["shares"].as_array().expect("shares");
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0]["designId"], design);
    assert_eq!(shares[0]["name"], "Shared");
    assert_eq!(shares[0]["url"], shared["url"]);

    let refused = call(&db, "stopSharing", json!({ "designId": design })).expect_err("unconfirmed");
    assert!(refused.contains("confirmed: true"), "{refused}");
    assert!(db.is_public(&design).expect("still public"), "an unconfirmed stop changes nothing");

    let stopped = call(&db, "stopSharing", json!({ "designId": design, "confirmed": true })).expect("stopped");
    assert_eq!(stopped["public"], false);
    assert!(!db.is_public(&design).expect("visibility"));
    let after = call(&db, "listShares", json!({ "designId": design })).expect("listed");
    assert_eq!(after["public"], false);
    assert_eq!(after["url"], Value::Null);
    assert!(call(&db, "listShares", json!({})).expect("listed")["shares"].as_array().expect("shares").is_empty());
}

#[test]
fn shares_refuse_missing_designs_without_changing_visibility() {
    let (dir, db, design) = library();
    let refused = |name: &str, args: Value| call(&db, name, args).expect_err("refused");
    assert!(refused("shareDesign", json!({ "designId": "missing" })).contains("missing"));
    assert!(refused("stopSharing", json!({ "designId": "missing", "confirmed": true })).contains("missing"));
    assert!(refused("listShares", json!({ "designId": "missing" })).contains("missing"));
    assert!(refused("shareDesign", json!({})).contains("designId"));
    assert!(db.public_designs().expect("public designs").is_empty());
    assert!(!dir.path().join("handoff.key").exists(), "sharing uses no hand-off key");
    assert!(call(&db, "listShares", json!({})).expect("listed")["shares"].as_array().expect("shares").is_empty());
    let _ = design;
}

#[test]
fn archived_designs_are_refused_with_the_restore_step() {
    let (_dir, db, design) = library();
    db.set_archived(&design, true).expect("archive");
    let refused = call(&db, "shareDesign", json!({ "designId": design })).expect_err("archived");
    assert!(refused.contains("archived") && refused.contains("Restore"), "{refused}");
    assert!(!db.is_public(&design).expect("still private"));
}
