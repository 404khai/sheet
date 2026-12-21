use super::*;

#[test]
fn repository_links_are_remote_only_and_never_carry_credentials() {
    for link in ["github.com/org/site", "https://github.com/org/site.git/", "git@github.com:org/site.git", "ssh://git@git.example.com/team/org/site"] {
        assert_eq!(Remote::parse(link).expect("valid").name, "site");
    }
    for link in [
        "",
        "/tmp/site",
        "-u",
        "file:///tmp/site",
        "ext::x",
        "https://user:token@github.com/org/site",
        "https://github.com/org/repo/tree/main",
        "https://github.com/org/..",
        "https://github.com/org/.git",
        "https://host/a/b#ref",
        "git@-oProxyCommand:x/y",
        "git@host:a/x?token",
        "https://host/a/b\nc",
    ] {
        assert!(Remote::parse(link).is_err(), "{link}");
    }
}

#[test]
fn pagination_denies_missing_permissions_and_repeated_cursors() {
    let response = json!({"data":{"viewer":{"login":"owner","repositories":{
        "nodes":[{"nameWithOwner":"owner/site","isArchived":false,"isDisabled":false,"isPrivate":true,"viewerPermission":null}],
        "pageInfo":{"hasNextPage":true,"endCursor":"next"}
    }}}});
    let page = parse_page(response.clone(), None).expect("valid");
    assert_eq!(page.next.as_deref(), Some("next"));
    assert!(Remote::github(&page.login, &page.repositories[0]).is_err());
    assert!(parse_page(response, Some("next")).is_err());
    assert!(parse_page(json!({"data":false}), None).is_err());
}

#[test]
fn sparse_connection_writes_only_designs_and_reuses_local_work() {
    let tmp = tempfile::tempdir().expect("library");
    let project = tmp.path().join("project");
    fs::create_dir(&project).expect("project");
    let git = |args: &[&str]| text(&project, args).expect("git");
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "uploadpack.allowFilter", "true"]);
    fs::write(project.join("app.js"), "app code").expect("code");
    fs::create_dir(project.join("design")).expect("design folder");
    fs::write(project.join("design/README.md"), "existing").expect("design");
    git(&["add", "app.js", "design"]);
    git(&["-c", "user.name=Sheet", "-c", "user.email=sheet@example.test", "-c", "commit.gpgsign=false", "commit", "-qm", "Start"]);
    let initial = git(&["rev-parse", "HEAD"]);
    let db = Db::open(&tmp.path().join("library.db")).expect("db");
    let id = db.create("Design").expect("create").id;
    let url = if cfg!(unix) { format!("file://{}", project.display()) } else { project.to_string_lossy().into_owned() };
    let remote = Remote { url, name: "project".into(), account: None };
    let link = db.connect_remote(&id, None, &remote).expect("connect");
    let root = &link.tree.root;
    assert!(!root.join("app.js").exists());
    assert_eq!(fs::read_to_string(root.join("design/README.md")).expect("design checkout"), "existing");
    assert!(db.connect_checkout(&id, None, &project, None).is_err(), "a stale connection request is rejected");
    assert_eq!(db.repository(&id, None).expect("connection"), Some(link.clone()));
    for (key, value) in [("user.name", "Sheet"), ("user.email", "sheet@example.test"), ("commit.gpgsign", "false"), ("core.hooksPath", ".git/no-hooks")] {
        text(root, &["config", key, value]).expect("config");
    }
    let version = db.save_version(&id, "Checkpoint", &db.get(&id).expect("get").document).expect("version");
    let written = db.publish_version(&id, None, &version, &link).expect("write");
    let head = db.commit_repository(&id, None, &written).expect("commit");
    assert_eq!(text(root, &["show", "HEAD:app.js"]).expect("source"), "app code");
    db.disconnect_repository(&id, None).expect("disconnect");
    let reconnected = db.connect_remote(&id, None, &remote).expect("reconnect");
    assert_eq!(reconnected.tree.head().expect("ours"), Some(head));
    assert_eq!(git(&["rev-parse", "HEAD"]), initial);
    assert!(!project.join("design").join(&id).exists());
    let broken = Remote { url: tmp.path().join("missing").to_string_lossy().into_owned(), name: "missing".into(), account: None };
    assert!(db.connect_remote(&id, None, &broken).is_err());
    assert_eq!(db.repository(&id, None).expect("link"), Some(reconnected));
}
