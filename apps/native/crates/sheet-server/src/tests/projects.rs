use serde_json::{Value, json};
use sheet_db::{Db, repository::projects::Scope};

#[test]
fn agents_create_designs_in_open_projects_only() {
    let tmp = tempfile::tempdir().expect("project");
    let root = tmp.path().canonicalize().expect("path");
    std::fs::create_dir(root.join("src")).expect("source");
    let db = Db::in_memory().expect("db");
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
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

#[test]
fn a_design_read_from_files_is_not_listed_as_blank() {
    let tmp = tempfile::tempdir().expect("project");
    let root = tmp.path().canonicalize().expect("path");
    let author = Db::in_memory().expect("author");
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &author, addr: None, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &Default::default() };
    author.open_project(&root).expect("open");
    let id = ctx.call("createDesign", &json!({"name": "Imported", "project": root})).unwrap_or_else(|e| panic!("{}", e.0))["id"].as_str().expect("id").to_owned();
    ctx.call("createFrame", &json!({"designId": id, "name": "Details", "width": 320, "height": 480})).unwrap_or_else(|e| panic!("{}", e.0));
    author.sync_projects(Scope::Edits).expect("write files");

    let db = Db::in_memory().expect("reader");
    db.open_project(&root).expect("open");
    db.sync_projects(Scope::Edits).expect("read files");
    let scratch = db.create("Scratch").expect("design").id;
    let ctx = crate::tools::Ctx { db: &db, ..ctx };
    let row = |id: &str| {
        let rows = ctx.call("listDesigns", &json!({})).unwrap_or_else(|e| panic!("{}", e.0));
        rows.as_array().expect("designs").iter().find(|d| d["id"] == id).expect("listed").clone()
    };
    let imported = row(&id);
    assert!(db.get(&id).expect("imported").document.node_count() > 0);
    assert!(imported.get("blank").is_none(), "{imported}");
    assert_eq!(row(&scratch)["blank"], true);
    ctx.call("writeHtml", &json!({"designId": scratch, "html": "<main/>"})).unwrap_or_else(|e| panic!("{}", e.0));
    assert!(row(&scratch).get("blank").is_none());
}
