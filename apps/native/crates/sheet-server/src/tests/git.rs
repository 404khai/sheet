use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

fn git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git").current_dir(path).args(args).output().expect("git");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).expect("utf8").trim().to_owned()
}

#[test]
fn agents_publish_only_the_requested_version_and_branch_to_a_configured_remote() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    git(root, &["init", "-q", "-b", "billing"]);
    git(root, &["init", "-q", "--bare", "published.git"]);
    for (key, value) in [("user.name", "Sheet"), ("user.email", "sheet@example.test"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/no-hooks")] {
        git(root, &["config", key, value]);
    }
    git(root, &["remote", "add", "origin", "./published.git"]);
    let db = sheet_db::Db::in_memory().expect("db");
    let agent = crate::Agent { session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let ctx = crate::tools::Ctx { db: &db, addr: None, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &Default::default() };
    let call = |name: &str, args: &Value| ctx.call(name, args).unwrap_or_else(|err| panic!("{name}: {}", err.0));
    let id = db.create("Checkout").expect("design").id;
    let read = json!({"designId": id});
    assert_eq!(call("gitStatus", &read)["connected"], false);
    db.connect_repository(&id, None, root).expect("connect");
    let initial = call("gitStatus", &read);
    assert_eq!(initial["remotes"], json!(["origin"]));
    assert!(initial["head"].is_null());
    call("renameDesign", &json!({"designId":id, "name":"Payments"}));
    call("createFrame", &json!({"designId":id, "name":"Details", "width":320, "height":480}));
    let version = call("commitVersion", &json!({"designId":id, "message":"Design billing"}));
    let mut write = json!({"designId":id, "versionId": version["version"]["id"], "expectedBranch":"billing", "expectedTarget":initial["targetId"]});
    for name in ["writeGitVersion", "commitGitVersion", "openGitChanges", "pushGitBranch", "createGitPullRequest"] {
        assert!(ctx.call(name, &write).is_err());
    }
    assert!(!root.join("design").exists());
    write["confirmed"] = json!(true);
    write["expectedBranch"] = json!("other");
    assert!(ctx.call("writeGitVersion", &write).is_err());
    write["expectedBranch"] = json!("billing");
    call("writeGitVersion", &write);
    assert_eq!(call("gitStatus", &read)["state"], "written");
    let mut stale = write.clone();
    stale["versionId"] = json!("older");
    assert!(ctx.call("commitGitVersion", &stale).is_err());
    let commit = call("commitGitVersion", &write);
    assert_eq!(call("gitStatus", &read)["head"], commit["head"]);
    assert_eq!(call("gitStatus", &read)["state"], "committed");
    let mut push =
        json!({"designId": id, "confirmed":true, "expectedBranch":"billing", "expectedTarget":initial["targetId"], "expectedHead":"stale", "remote":"origin"});
    assert!(ctx.call("pushGitBranch", &push).is_err());
    push["expectedHead"] = commit["head"].clone();
    push["remote"] = json!("./published.git");
    assert!(ctx.call("pushGitBranch", &push).is_err());
    push["remote"] = json!("origin");
    db.set_editor_focus(&sheet_db::EditorFocus { design_id: id.clone(), draft_id: None, page_id: None, selection: vec![] }).expect("focus");
    let mut unsafe_push = push.clone();
    unsafe_push["force"] = json!(true);
    assert!(ctx.call("pushGitBranch", &unsafe_push).is_err());
    git(root, &["remote", "set-url", "origin", "./nonexistent.git"]);
    let stale = ctx.call("pushGitBranch", &push).expect_err("different destination");
    assert!(stale.0.contains("checkout or remote changed"));
    push["expectedTarget"] = call("gitStatus", &read)["targetId"].clone();
    let error = ctx.call("pushGitBranch", &push).expect_err("no such repository");
    assert!(error.0.contains("inaccessible"), "{}", error.0);
    assert!(!error.0.contains("nonexistent"));
    let (stamp, notice) = db.git_notice(&id, None, 0).expect("read").expect("active error");
    assert_eq!(notice, Some(error.0));
    assert!(db.git_notice(&id, Some("another"), 0).expect("different draft").is_none());
    assert!(db.git_notice(&id, None, stamp).expect("already shown").is_none());
    git(root, &["remote", "set-url", "origin", "./published.git"]);
    push["expectedTarget"] = initial["targetId"].clone();
    assert_eq!(git(&root.join("published.git"), &["branch", "--list"]), "");
    assert_eq!(call("gitStatus", &read)["head"], commit["head"]);
    let request = || db.pending_publication().expect("read approval").expect("approval needed");
    assert!(ctx.call("pushGitBranch", &push).expect_err("confirmation alone").0.contains("Approval required"));
    let first = request();
    assert_eq!(first.request.head, commit["head"]);
    assert!(first.request.destination.ends_with("/published.git") || first.request.destination.ends_with("\\published.git"));
    db.decide_publication(&first, false).expect("deny");
    assert!(ctx.call("pushGitBranch", &push).expect_err("denied").0.contains("declined"));
    assert!(ctx.call("pushGitBranch", &push).is_err());
    assert!(db.decide_publication(&first, true).is_err(), "a stale dialog must not approve a new request");
    db.decide_publication(&request(), true).expect("allow once");
    let stranger = crate::Agent { session: "other".into(), ..agent.clone() };
    let other_client = crate::tools::Ctx { agent: &stranger, ..ctx };
    assert!(other_client.call("pushGitBranch", &push).is_err(), "a second client cannot spend this approval");
    git(root, &["remote", "set-url", "origin", "./nonexistent.git"]);
    assert!(ctx.call("pushGitBranch", &push).is_err(), "the remote changed after approval");
    git(root, &["remote", "set-url", "origin", "./published.git"]);
    assert_eq!(git(&root.join("published.git"), &["branch", "--list"]), "");
    call("pushGitBranch", &push);
    assert_eq!(git(&root.join("published.git"), &["rev-parse", "refs/heads/billing"]), commit["head"]);
    assert_eq!(git(&root.join("published.git"), &["branch", "--format=%(refname)"]), "refs/heads/billing");
    git(root, &["commit", "--allow-empty", "-qm", "remote change"]);
    git(root, &["push", "-q", "origin", "billing"]);
    let other = git(root, &["rev-parse", "HEAD"]);
    git(root, &["switch", "-qc", "other"]);
    git(root, &["branch", "-f", "billing", "HEAD~1"]);
    git(root, &["switch", "-q", "billing"]);
    assert!(ctx.call("pushGitBranch", &push).is_err(), "approval was consumed");
    db.decide_publication(&request(), true).expect("approve another attempt");
    let error = ctx.call("pushGitBranch", &push).expect_err("non-fast-forward");
    assert!(error.0.contains("reconcile"), "{}", error.0);
    assert_eq!(git(&root.join("published.git"), &["rev-parse", "billing"]), other);
    push["title"] = json!("Design billing");
    push["base"] = json!("main");
    assert!(ctx.call("createGitPullRequest", &push).is_err(), "local path is not a GitHub remote");
    git(root, &["switch", "-q", "-c", "review"]);
    let opened = call("openGitChanges", &json!({"designId":id,"expectedBranch":"review","expectedTarget":initial["targetId"],"confirmed":true}));
    assert!(opened["draftId"].is_string());
    assert_eq!(call("gitStatus", &opened)["branch"], "review");
}

#[test]
fn a_design_opened_from_git_at_revision_zero_is_not_listed_as_blank() {
    let tmp = tempfile::tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q", "-b", "main"]);
    let author = sheet_db::Db::in_memory().expect("author");
    let agent = crate::Agent { session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
    let id = author.create("Imported").expect("design").id;
    let ctx = crate::tools::Ctx { db: &author, addr: None, screenshots: &Default::default(), agent: &agent, presence: &Default::default(), pages: &Default::default() };
    let frame = ctx.call("createFrame", &json!({"designId":id, "name":"Details", "width":320, "height":480})).unwrap_or_else(|e| panic!("{}", e.0));
    let version = author.save_version(&id, "First", &author.get(&id).expect("design").document).expect("version");
    let link = author.connect_repository(&id, None, tmp.path()).expect("connect");
    author.publish_version(&id, None, &version, &link).expect("write");

    let db = sheet_db::Db::in_memory().expect("reader");
    db.open_repository(tmp.path()).expect("open");
    let scratch = db.create("Scratch").expect("design").id;
    let ctx = crate::tools::Ctx { db: &db, ..ctx };
    let list = || {
        let rows = ctx.call("listDesigns", &json!({})).unwrap_or_else(|e| panic!("{}", e.0));
        let row = |id: &str| rows.as_array().expect("designs").iter().find(|d| d["id"] == id).expect("listed").clone();
        (row(&id), row(&scratch))
    };
    let (imported, blank) = list();
    assert!(db.get(&id).expect("imported").document.nodes.contains_key(frame["frameId"].as_str().expect("frame")));
    assert_eq!((&imported["revision"], &blank["revision"]), (&json!(0), &json!(0)));
    assert!(imported.get("blank").is_none(), "{imported}");
    assert_eq!(blank["blank"], true, "{blank}");
    ctx.call("writeHtml", &json!({"designId":scratch, "html":"<main/>"})).unwrap_or_else(|e| panic!("{}", e.0));
    assert!(list().1.get("blank").is_none());
}
