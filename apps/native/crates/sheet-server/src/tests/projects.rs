use serde_json::{Value, json};
use sheet_db::{Db, repository::projects::Scope};

#[test]
fn agents_create_designs_in_open_projects_only() {
    let tmp = tempfile::tempdir().expect("project");
    let root = tmp.path().canonicalize().expect("path");
    std::fs::create_dir(root.join("src")).expect("source");
    let db = Db::in_memory().expect("db");
    let agent = crate::Agent { session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &Default::default() };
    let call = |name: &str, args: Value| ctx.call(name, &args);

    assert!(call("createDesign", json!({"name": "Early", "project": root})).is_err());
    assert!(db.project_heads().expect("heads").is_empty(), "nothing was created");
    db.open_project(&root).expect("open");
    db.set_current_project(None).expect("all designs");
    let made = call("createDesign", json!({"name": "Landing", "project": root.join("src")})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(made["project"], json!(root));
    db.sync_projects(Scope::Edits).expect("sync");
    let listed = call("listDesigns", json!({})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(listed[0]["files"], json!(root.join("designs/landing")));
    let local = call("createDesign", json!({"name": "Scratch"})).unwrap_or_else(|e| panic!("{}", e.0));
    assert_eq!(local["project"], Value::Null);
}
