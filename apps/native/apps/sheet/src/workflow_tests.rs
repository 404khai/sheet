//! Exercise the same laid-out controls and pointer targets as the native editor.
use crate::{App, editor::Tool};

/// Reach the file and layer controls through the same Mac corner as the user.
pub(crate) fn show_layers(rt: &mut rune::Runtime<App>) {
    if cfg!(target_os = "macos") && rt.find("left-island").is_none() {
        rt.pointer_move(30., 30.);
        rt.frame(0.016);
        rt.click("panel/left");
        rt.frame(0.016);
    }
    assert!(rt.find("left-island").is_some());
}

#[test]
fn a_new_branch_marks_uncommitted_designs_and_a_conflicted_merge_asks_for_a_side() {
    use sheet_db::repository::projects::Scope;
    let tmp = tempfile::tempdir().expect("project");
    let library = tempfile::tempdir().expect("library");
    let git = |args: &[&str]| {
        std::process::Command::new("git").current_dir(tmp.path())
            .args(["-c", "user.name=Sheet Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args).output().expect("git").status.success()
    };
    let commit = |message: &str| assert!(git(&["add", "-A"]) && git(&["commit", "-qm", message]));
    assert!(git(&["init", "-q", "-b", "main"]));
    let mut app = App::init_at(library.path().join("sheet.db"), true);
    app.create_named("Checkout");
    let id = app.editor().expect("editor").design.id.clone();
    app.with_editor(|ed, db| {
        let project = db.open_project(tmp.path()).expect("open");
        db.add_to_project(&id, &project.root).expect("add");
        ed.add_frame(db, 300., 200., "Hero");
        db.sync_projects(Scope::Edits).expect("sync");
        ed.refresh_files(db);
    });
    commit("Add checkout");
    let paint = |app: &mut App, colour: &str| app.with_editor(|ed, db| {
        let frame = ed.doc.roots[0].clone();
        ed.patch_styles(db, &frame, [("background-color".into(), Some(colour.into()))].into(), "Fill");
        db.sync_projects(Scope::Edits).expect("sync");
    });
    let fill = |app: &App| {
        let doc = &app.editor().expect("editor").doc;
        doc.element(&doc.roots[0]).and_then(|e| e.styles.get("background-color")).map(ToString::to_string)
    };
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    let settle = |rt: &mut rune::Runtime<App>, done: &dyn Fn(&App) -> bool| {
        let end = rune::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done(&rt.state) {
            assert!(rune::time::Instant::now() < end, "{:?}", rt.state.editor().and_then(|e| e.status.clone()));
            crate::repository::poll(&mut rt.state, &mut rune::Tx::default());
            crate::repository::poll_uncommitted(&mut rt.state, &mut rune::Tx::default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    rt.state.prefs.always_show_title_bar = true;
    crate::repository::follow_branch(rt.state.editor_mut().expect("editor"));
    rt.frame(0.);
    let mut clock = 0.;
    let mut frame = |rt: &mut rune::Runtime<App>| { clock += 0.4; rt.frame(clock); };
    rt.click(crate::breadcrumb::BRANCH);
    settle(&mut rt, &|a| a.git_job.is_none() && a.menu.is_some());
    frame(&mut rt);
    rt.click("menu/item/2/new");
    frame(&mut rt);
    rt.state.new_branch.as_mut().expect("dialog").name = rune::TextEdit::new("main");
    rt.click("new-branch/create");
    settle(&mut rt, &|a| a.git_job.is_none());
    assert!(rt.state.new_branch.is_some(), "a taken name can be corrected");
    rt.state.new_branch.as_mut().expect("dialog").name = rune::TextEdit::new("try red");
    frame(&mut rt);
    rt.click("new-branch/create");
    settle(&mut rt, &|a| a.git_job.is_none());
    assert_eq!(rt.state.editor().and_then(|e| e.git.branch.clone()).as_deref(), Some("try-red"));
    assert!(rt.state.new_branch.is_none());

    paint(&mut rt.state, "red");
    rt.state.go_home();
    settle(&mut rt, &|a| a.uncommitted.ids.contains(&id));
    commit("Red");
    rt.state.uncommitted.stale = true;
    settle(&mut rt, &|a| a.uncommitted.ids.is_empty());

    assert!(git(&["switch", "-q", "main"]));
    let sync = |app: &App| app.db.as_ref().expect("db").sync_projects(Scope::Everything).expect("sync");
    sync(&rt.state);
    rt.state.open(&id);
    paint(&mut rt.state, "blue");
    commit("Blue");
    assert!(!git(&["merge", "-q", "try-red"]), "Git leaves a conflict");
    sync(&rt.state);
    rt.state.with_editor(|ed, db| {
        ed.refresh_files(db);
        ed.set_right(db, crate::editor::RightTab::History);
    });
    frame(&mut rt);
    rt.click("files/resolve");
    settle(&mut rt, &|a| a.git_job.is_none());
    assert!(rt.state.editor().is_some_and(|e| e.visual_review.is_some()), "{:?}", rt.state.editor().and_then(|e| e.status.clone()));
    frame(&mut rt);
    rt.click("conflict/theirs");
    settle(&mut rt, &|a| a.git_job.is_none());
    assert_eq!(fill(&rt.state).as_deref(), Some("red"));
    let ed = rt.state.editor().expect("editor");
    assert!(ed.visual_review.is_none() && ed.files.as_ref().is_some_and(|f| f.error.is_none()));
    assert!(matches!(crate::widgets::Notice::of(ed.status.as_deref().unwrap_or_default()), crate::widgets::Notice::Success));
}

#[test]
fn history_follows_git_and_puts_a_commit_back_after_confirming() {
    use sheet_db::repository::{history::Changes, projects::Scope};
    let tmp = tempfile::tempdir().expect("project");
    let library = tempfile::tempdir().expect("library");
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git").current_dir(tmp.path())
            .args(["-c", "user.name=Sheet Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args).output().expect("git");
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    let mut app = App::init_at(library.path().join("sheet.db"), true);
    app.create_named("Checkout");
    let id = app.editor().expect("editor").design.id.clone();
    app.with_editor(|ed, db| {
        let project = db.open_project(tmp.path()).expect("open");
        db.add_to_project(&id, &project.root).expect("add");
        ed.add_frame(db, 300., 200., "Hero");
        db.sync_projects(Scope::Edits).expect("sync");
        ed.set_right(db, crate::editor::RightTab::History);
    });
    let settle = |app: &mut App, done: &dyn Fn(&App) -> bool| {
        let end = rune::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done(app) {
            let ed = app.editor().expect("editor");
            assert!(rune::time::Instant::now() < end, "{:?} {:?}", ed.git.read, ed.status);
            crate::repository::poll(app, &mut rune::Tx::default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    fn log(app: &App) -> Option<&sheet_db::repository::history::History> {
        match &app.editor()?.git.read { Some(Ok(Some(log))) => Some(log), _ => None }
    }
    settle(&mut app, &|a| log(a).is_some_and(|l| l.changes == Changes::Uncommitted && l.commits.is_empty()));
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "Add checkout"]);
    settle(&mut app, &|a| log(a).is_some_and(|l| l.changes == Changes::None && l.commits.len() == 1));
    let first = log(&app).expect("log").commits[0].clone();
    assert_eq!(first.subject, "Add checkout");

    app.with_editor(|ed, db| {
        ed.delete_selected(db);
        assert!(ed.doc.nodes.is_empty());
        db.sync_projects(Scope::Edits).expect("sync");
        ed.set_right(db, crate::editor::RightTab::History);
    });
    settle(&mut app, &|a| log(a).is_some_and(|l| l.changes == Changes::Uncommitted));
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.frame(0.);
    let key = format!("history/restore/{}", first.hash);
    rt.click(&key);
    rt.frame(0.016);
    assert!(rt.state.git_job.is_none(), "the first press only asks");
    rt.click(&key);
    settle(&mut rt.state, &|a| a.git_job.is_none() && a.editor().is_some_and(|e| !e.doc.nodes.is_empty()));
    let status = rt.state.editor().and_then(|e| e.status.clone()).unwrap_or_default();
    assert!(status.starts_with("Restored “Add checkout”") && status.contains("Checkout (unsaved edits)"), "{status}");
    rt.frame(0.032);
    rt.click(&format!("history/compare/{}", first.hash));
    settle(&mut rt.state, &|a| a.git_job.is_none());
    let ed = rt.state.editor().expect("editor");
    assert!(ed.visual_review.is_some(), "{:?}", ed.status);

    git(&["branch", "try"]);
    rt.state.with_editor(|ed, _| ed.visual_review = None);
    assert!(crate::repository::follow_branch(rt.state.editor_mut().expect("editor")));
    rt.state.prefs.always_show_title_bar = true;
    rt.frame(0.04);
    rt.click(crate::breadcrumb::BRANCH);
    settle(&mut rt.state, &|a| a.git_job.is_none() && a.menu.is_some());
    rt.frame(0.048);
    rt.click("menu/item/1/branch/1");
    settle(&mut rt.state, &|a| a.git_job.is_none() && a.editor().is_some_and(|e| e.git.branch.as_deref() == Some("try")));
    assert_eq!(rt.state.editor().and_then(|e| e.status.clone()).as_deref(), Some("Switched to try."));

    rt.state.go_home();
    rt.state.with_home(|h, db| h.refresh(db));
    rt.frame(0.064);
    rt.click(crate::breadcrumb::BRANCH);
    let end = rune::time::Instant::now() + std::time::Duration::from_secs(20);
    let wait = |app: &mut App| while app.git_job.is_some() {
        assert!(rune::time::Instant::now() < end, "Git finishes");
        crate::repository::poll(app, &mut rune::Tx::default());
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    wait(&mut rt.state);
    rt.frame(0.08);
    rt.click("menu/item/1/branch/1");
    wait(&mut rt.state);
    assert_eq!(crate::breadcrumb::checkout(&rt.state).1.as_deref(), Some("main"), "Home switches too");
}

#[test]
fn restoring_a_commit_asks_again_when_an_outside_edit_arrives_after_the_first_press() {
    use sheet_db::{Applied, repository::projects::Scope};
    use sheet_model::{Operation, Transaction, html::Target};
    let tmp = tempfile::tempdir().expect("project");
    let library = tempfile::tempdir().expect("library");
    let path = library.path().join("sheet.db");
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git").current_dir(tmp.path())
            .args(["-c", "user.name=Sheet Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args).output().expect("git");
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    let mut app = App::init_at(path.clone(), true);
    let (wake, ready) = std::sync::mpsc::channel();
    app.external_edits.on_ready(move || { let _ = wake.send(()); });
    app.create_named("Checkout");
    let id = app.editor().expect("editor").design.id.clone();
    app.with_editor(|ed, db| {
        let project = db.open_project(tmp.path()).expect("open");
        db.add_to_project(&id, &project.root).expect("add");
        ed.add_frame(db, 320., 160., "First");
        db.sync_projects(Scope::Edits).expect("sync");
    });
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "First"]);
    app.with_editor(|ed, db| {
        ed.add_frame(db, 320., 160., "Second");
        ed.set_right(db, crate::editor::RightTab::History);
    });
    let settle = |app: &mut App, done: &dyn Fn(&App) -> bool| {
        let end = rune::time::Instant::now() + std::time::Duration::from_secs(20);
        while app.git_job.is_some() || !done(app) {
            let ed = app.editor().expect("editor");
            assert!(rune::time::Instant::now() < end, "{:?} {:?}", ed.git.read, ed.status);
            crate::repository::poll(app, &mut rune::Tx::default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let first = |app: &App| match &app.editor()?.git.read { Some(Ok(Some(log))) => log.commits.first().cloned(), _ => None };
    settle(&mut app, &|a| first(a).is_some());
    let restore = format!("history/restore/{}", first(&app).expect("commit").hash);

    let agent = sheet_db::Db::open_worker(&path).expect("second connection");
    let saved = || agent.current_design(&id).expect("design");
    let append = || {
        let (summary, doc) = saved();
        let plan = doc.import_html("<main style='width:120px;height:100px'>Agent</main>", Target::Append { parent: None }).expect("import");
        let added = plan.roots[0].clone();
        let applied = agent.apply(&id, summary.revision, &Transaction::new("Append", plan.operations), "Claude");
        assert!(matches!(applied, Ok(Applied::Applied { .. })));
        added
    };
    let notice = |rt: &rune::Runtime<App>| rt.state.editor().and_then(|ed| ed.status.clone()).unwrap_or_default();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.update(|app, tx| { crate::poll(app, 0., tx); });
    rt.frame(0.);

    // The agent's edit is on screen before the second press.
    rt.click(&restore);
    let added = append();
    rt.update(|app, tx| { crate::poll(app, 0.1, tx); });
    ready.recv_timeout(std::time::Duration::from_secs(5)).expect("agent edit laid out");
    rt.update(|app, tx| { crate::poll(app, 0.2, tx); });
    assert!(rt.state.editor().is_some_and(|ed| ed.doc.nodes.contains_key(&added)), "the agent's layer is on screen");
    let withdrawn = notice(&rt);
    rt.frame(0.216);
    rt.click(&restore);
    settle(&mut rt.state, &|_| true);
    assert!(saved().1.nodes.contains_key(&added), "the second press replaced work that was never reviewed");
    assert!(withdrawn.contains("Review"), "{withdrawn}");

    // That press armed again. The next edit lands before the editor reads it.
    let unread = append();
    rt.click(&restore);
    settle(&mut rt.state, &|_| true);
    assert!(saved().1.nodes.contains_key(&unread), "the store refuses the older revision");
    assert!(notice(&rt).contains("Review"), "{}", notice(&rt));
    rt.state.with_editor(|ed, db| assert!(ed.reload(db)));

    // A rename keeps the confirmation, and restoring keeps the new name.
    rt.frame(0.232);
    rt.click(&restore);
    agent.rename(&id, "Billing").expect("another window renames the design");
    rt.state.with_editor(|ed, db| assert!(ed.refresh_name(db, &mut false)));
    rt.frame(0.248);
    rt.click(&restore);
    settle(&mut rt.state, &|_| true);
    let (summary, doc) = saved();
    assert_eq!((doc.roots.len(), summary.name.as_str()), (1, "Billing"), "{}", notice(&rt));
    assert!(notice(&rt).starts_with("Restored “First”"), "{}", notice(&rt));

    // An edit of one's own withdraws it too.
    rt.state.with_editor(|ed, db| ed.set_right(db, crate::editor::RightTab::History));
    rt.frame(0.264);
    rt.click(&restore);
    rt.state.with_editor(|ed, db| ed.transact(db, Transaction::new("Name", vec![Operation::PageSetName { name: Some("Mine".into()) }])));
    rt.frame(0.28);
    rt.click(&restore);
    settle(&mut rt.state, &|_| true);
    assert_eq!(saved().1.metadata.page_one_name.as_deref(), Some("Mine"));

    // So does switching branches externally, even inside the 1 s branch polling throttle.
    let hash = restore.trim_start_matches("history/restore/");
    {
        let ed = rt.state.editor_mut().expect("editor");
        assert!(ed.confirming_restore(hash));
        // Touch the branch throttle right now so the 1 s window is active.
        crate::repository::follow_branch(ed);
    }
    git(&["switch", "-q", "-c", "other"]);
    rt.frame(0.296);
    rt.click(&restore);
    settle(&mut rt.state, &|_| true);
    assert_eq!(saved().1.metadata.page_one_name.as_deref(), Some("Mine"), "branch switch inside throttle must not restore");
    assert!(notice(&rt).contains("Review"), "{}", notice(&rt));
    assert!(!rt.state.editor().expect("editor").confirming_restore(hash));

    // A conflicting in-place text draft stops Restore on both presses and keeps the recovery notice.
    let frame = saved().1.roots[0].clone();
    rt.state.with_editor(|ed, db| {
        ed.transact(db, Transaction::new("Headline", vec![Operation::NodeInsert {
            node: sheet_model::Node::Text(sheet_model::TextNode {
                id: "headline".into(),
                parent_id: Some(frame.clone()),
                order: 1.0,
                text: "Spring".into(),
            }),
        }]));
        assert!(ed.begin_canvas_text("headline"));
        ed.canvas_text.as_mut().expect("draft").edit = rune::TextEdit::new("Fall");
    });
    let (summary, _) = saved();
    let patch = Transaction::new("Agent text", vec![Operation::NodePatch {
        id: "headline".into(),
        patch: sheet_model::ops::NodePatch::Text { text: "Summer".into() },
    }]);
    assert!(matches!(agent.apply(&id, summary.revision, &patch, "Claude"), Ok(Applied::Applied { .. })));
    rt.state.with_editor(|ed, db| assert!(ed.reload(db)));
    rt.frame(0.312);
    rt.click(&restore);
    rt.frame(0.328);
    rt.click(&restore);
    settle(&mut rt.state, &|_| true);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.canvas_text.as_ref().map(|c| c.edit.text.as_str()), Some("Fall"), "unsaved local draft must survive");
    assert!(notice(&rt).contains("Text changed elsewhere"), "{}", notice(&rt));
    assert!(!ed.confirming_restore(hash));
    assert!(matches!(saved().1.nodes.get("headline"), Some(sheet_model::Node::Text(t)) if t.text == "Summer"), "conflicting draft must block restore");
}

#[test]
fn an_open_assets_tab_follows_mcp_uploads_without_a_canvas_edit() {
    let dir = tempfile::tempdir().expect("library");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let ed = app.editor().expect("editor");
    let design = ed.design.id.clone();
    let revision = ed.revision();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.frame(0.);
    show_layers(&mut rt);
    rt.click("left-tabs/assets");
    rt.frame(0.016);
    assert!(rt.find("assets").is_some());
    rt.update(|app, tx| { crate::poll(app, 0., tx); });

    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(2, 3).write_to(&mut png, image::ImageFormat::Png).expect("encode PNG");
    let request = serde_json::json!({
        "jsonrpc":"2.0", "id":1, "method":"tools/call",
        "params":{"name":"uploadAsset","arguments":{
            "designId":design, "name":"tile.png", "data":sheet_db::b64::encode(png.get_ref())
        }}
    });
    let mut response = Vec::new();
    sheet_server::serve_stdio(path.clone(), Default::default(), request.to_string().as_bytes(), &mut response).expect("MCP");
    let reply: serde_json::Value = serde_json::from_slice(&response).expect("reply");
    let receipt: serde_json::Value = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().expect("receipt")).expect("upload");
    let asset = receipt["id"].as_str().expect("id");
    rt.update(|app, tx| { assert!(crate::poll(app, 3., tx)); });
    rt.frame(0.016);
    assert!(rt.find(&format!("asset/{asset}")).is_some());
    assert_eq!(rt.state.editor().expect("editor").revision(), revision);

    let other = sheet_db::Db::open_worker(&path).expect("worker");
    let second = other.create("Other design").expect("other design");
    other.create_live_asset(&second.id, "other.png", "image/png", png.get_ref()).expect("other upload");
    rt.state.with_editor(|ed, db| {
        let mut changed = false;
        assert!(ed.refresh_open_assets(db, &mut changed));
        assert!(!changed, "an upload elsewhere must not redraw this design's list");
        assert_eq!(ed.assets.len(), 1);
        ed.global_assets = true;
        ed.refresh_assets(db);
        assert_eq!(ed.assets.len(), 2);
        ed.global_assets = false;
        ed.refresh_assets(db);
        assert_eq!(ed.assets.len(), 1);
    });
    rt.state.open(&second.id);
    other.delete_asset(asset).expect("remove while parked");
    rt.update(|app, tx| { crate::poll(app, 6., tx); });
    rt.state.open(&design);
    let ed = rt.state.editor().expect("reopened");
    assert!(ed.assets.is_empty());
    assert_eq!(ed.revision(), revision);
}

#[test]
fn quiet_home_and_editor_request_no_poll_or_redraw_after_a_notice_expires() {
    let mut app = App::init_at(":memory:".into(), true);
    let step = |app: &mut App, clock| {
        let mut tx = rune::Tx { clock, ..Default::default() };
        let changed = crate::poll(app, clock, &mut tx);
        (changed, tx.wakes)
    };
    step(&mut app, 0.);
    assert_eq!(step(&mut app, 0.2), (false, vec![]));
    app.create();
    let editor = app.editor_mut().expect("editor");
    editor.status = Some("Saved".to_owned());
    let (_, timers) = step(&mut app, 1.);
    assert_eq!(timers, vec![std::time::Duration::from_secs(6)]);
    assert_eq!(step(&mut app, 7.), (true, vec![]));
    assert!(app.editor().expect("editor").status.is_none());
    assert_eq!(step(&mut app, 35.), (false, vec![]));
}

#[test]
fn background_view_saves_flush_the_latest_camera_before_reopen() {
    let dir = tempfile::tempdir().expect("catalog");
    let mut app = App::init_at(dir.path().join("view.db"), true);
    let (sent, ready) = std::sync::mpsc::channel();
    app.save_wake = Some(std::sync::Arc::new(move || {
        let thread = std::thread::current();
        let _ = sent.send(thread.name().unwrap_or_default().to_string());
    }));
    app.create();
    let id = app.editor().expect("editor").design.id.clone();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 500., 400., "Panel");
        let frame = ed.selected.clone().expect("frame");
        ed.toggle_collapsed(db, &frame, false);
        ed.fitted = true;
        for x in 1..=24 {
            ed.set_camera([x as f32, 7.], 1.5);
            ed.save_cameras(db);
        }
    });
    assert!(ready.recv_timeout(std::time::Duration::from_secs(5)).expect("worker").starts_with("sheet-bg-"));
    app.close_tab(&id);
    let db = app.db.as_ref().expect("db");
    assert_eq!(db.page_cameras(&id).expect("camera"), vec![(None, [24., 7.], 1.5)]);
    assert_eq!(db.collapsed_layers(&id).expect("folds").len(), 1);
    app.open(&id);
    assert!(app.editor().expect("reopened").has_saved_camera());
}

#[test]
fn closing_retries_failed_folds_without_losing_a_newer_camera() {
    for recovered in [true, false] {
        let dir = tempfile::tempdir().expect("catalog");
        let path = dir.path().join("folds.db");
        let mut app = App::init_at(path.clone(), true);
        let (sent, ready) = std::sync::mpsc::channel();
        app.save_wake = Some(std::sync::Arc::new(move || { let _ = sent.send(()); }));
        app.create_named("Panel");
        let id = app.editor().expect("editor").design.id.clone();
        let writer = rusqlite::Connection::open(path).expect("writer");
        writer.execute_batch("CREATE TRIGGER fail_folds BEFORE INSERT ON design_layer_state
            BEGIN SELECT RAISE(FAIL, 'folds unavailable'); END;").expect("fail fold saves");
        app.with_editor(|ed, db| {
            ed.add_frame(db, 320., 200., "Frame");
            ed.fitted = true;
            ed.set_camera([25., 9.], 1.5);
            ed.toggle_collapsed(db, &ed.selected.clone().expect("frame"), false);
            ready.recv_timeout(std::time::Duration::from_secs(5)).expect("fold worker");
            assert!(ed.poll_saves(db));
            assert!(!ed.poll_saves(db));
            assert!(db.collapsed_layers(&id).expect("not saved").is_empty());
        });
        let frame = app.editor().expect("editor").selected.clone().expect("frame");
        if recovered {
            writer.execute_batch("DROP TRIGGER fail_folds").expect("restore fold saves");
        }
        app.close_tab(&id);
        let db = app.db.as_ref().expect("db");
        assert_eq!(db.page_cameras(&id).expect("camera"), [(None, [25., 9.], 1.5)]);
        let crate::Screen::Home(home) = &app.screen else { panic!("not on Home") };
        if recovered {
            assert_eq!(db.collapsed_layers(&id).expect("retried"), [frame]);
            assert!(home.error.is_none(), "{:?}", home.error);
        } else {
            assert!(home.error.as_ref().is_some_and(|s| s.contains("Panel") && s.contains("folds unavailable")));
        }
    }
}

#[test]
fn a_newer_fold_request_supersedes_a_failed_background_write() {
    let dir = tempfile::tempdir().expect("catalog");
    let path = dir.path().join("folds.db");
    let mut app = App::init_at(path.clone(), true);
    let (sent, ready) = std::sync::mpsc::channel();
    app.save_wake = Some(std::sync::Arc::new(move || { let _ = sent.send(()); }));
    app.create();
    let writer = rusqlite::Connection::open(path).expect("writer");
    app.with_editor(|ed, db| {
        ed.add_frame(db, 320., 200., "Frame");
        let frame = ed.selected.clone().expect("frame");
        writer.execute_batch("CREATE TRIGGER fail_folds BEFORE INSERT ON design_layer_state
            BEGIN SELECT RAISE(FAIL, 'folds unavailable'); END;").expect("fail fold saves");
        ed.toggle_collapsed(db, &frame, false);
        ready.recv_timeout(std::time::Duration::from_secs(5)).expect("fold worker");
        writer.execute_batch("DROP TRIGGER fail_folds").expect("restore fold saves");
        ed.toggle_collapsed(db, &frame, false);
        assert!(ed.finish_saves(db).is_none());
        assert!(db.collapsed_layers(&ed.design.id).expect("folds").is_empty());
    });
}

#[test]
fn a_failed_parked_tab_name_read_redraws_without_acknowledging_the_refresh() {
    let dir = tempfile::tempdir().expect("catalog");
    let file = dir.path().join("uninitialized.db");
    std::fs::File::create(&file).expect("empty file");
    let uninitialized = sheet_db::Db::open_worker(&file).expect("connection without schema");
    let mut app = App::init_at(":memory:".into(), true);
    app.create_named("First");
    app.close_editor();
    let parked = &mut app.background[0];
    let db = app.db.as_ref().expect("db");
    db.rename(&parked.design.id, "Renamed").expect("rename");
    let mut changed = false;
    assert!(!parked.refresh_name(&uninitialized, &mut changed));
    assert!(changed && parked.status.is_some());
    assert_eq!(parked.design.name, "First");
    changed = false;
    assert!(parked.refresh_name(db, &mut changed));
    assert!(changed);
    assert_eq!(parked.design.name, "Renamed");
}

#[cfg(target_os = "macos")]
#[test]
fn an_open_writer_does_not_hide_a_previous_commit_from_the_wal_watcher() {
    let dir = tempfile::tempdir().expect("catalog");
    let path = dir.path().join("busy.db");
    let mut app = App::init_at(path.clone(), true);
    let writer = rusqlite::Connection::open(&path).expect("writer");
    let (sent, updates) = std::sync::mpsc::channel();
    let db = app.db.as_ref().expect("db");
    app.store_watch = Some(crate::store_watch::StoreWatch::start(db, move || { let _ = sent.send(()); }).expect("watch"));
    let mut step = |at| crate::poll(&mut app, at, &mut rune::Tx { clock: at, ..Default::default() });
    assert!(!step(0.));
    writer.execute_batch("INSERT INTO design (id, user_id, name, shapes, pages, created_at, updated_at)
        SELECT 'external', id, 'First', '[]', '[]', 1, 1 FROM user;
        BEGIN IMMEDIATE; UPDATE design SET name = 'Second';").expect("hold a separate write");
    updates.recv_timeout(std::time::Duration::from_secs(2)).expect("notification before writer releases");
    assert!(step(0.2));
    writer.execute_batch("COMMIT").expect("finish second write");
    updates.recv_timeout(std::time::Duration::from_secs(2)).expect("post-commit notification");
    assert!(step(0.4));
    let crate::Screen::Home(home) = &app.screen else { panic!("not on Home") };
    assert_eq!(home.designs[0].name, "Second");
}

#[cfg(target_os = "macos")]
#[test]
fn a_wal_change_wakes_a_quiet_window_and_survives_the_refresh_throttle() {
    let dir = tempfile::tempdir().expect("catalog");
    let path = dir.path().join("watch.db");
    let mut app = App::init_at(path.clone(), true);
    let (sent, updates) = std::sync::mpsc::channel();
    let db = app.db.as_ref().expect("db");
    app.store_watch = Some(crate::store_watch::StoreWatch::start(db, move || { let _ = sent.send(()); }).expect("watch"));
    let mut step = |at| {
        let mut tx = rune::Tx { clock: at, ..Default::default() };
        let changed = crate::poll(&mut app, at, &mut tx);
        (changed, tx.wakes)
    };
    assert_eq!(step(0.), (false, vec![]));
    let other = sheet_db::Db::open_worker(&path).expect("writer");
    other.create("External file").expect("create");
    updates.recv_timeout(std::time::Duration::from_secs(5)).expect("WAL notification");
    let (changed, wakes) = step(0.025);
    assert!(!changed && !wakes.is_empty());
    assert!(step(0.11).0);
    assert_eq!(step(0.25), (false, vec![]));
    let crate::Screen::Home(home) = &app.screen else { panic!("not on Home") };
    assert_eq!(home.designs.len(), 1);
}

#[test]
fn play_follows_one_live_selection_and_exits_without_a_selection() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut ids = Vec::new();
    let mut frame = String::new();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 1200., 750., "First");
        assert!(ed.paste_html(db, "<input placeholder='Search'>"));
        ed.add_frame(db, 840., 540., "Second");
        frame = ed.selected.clone().expect("second frame");
        assert!(ed.paste_html(db, "<style>.tile:hover{opacity:.4}</style><div class='tile' style='height:80px'>Preview</div><p>Static</p><input disabled>"));
        ids = ed.index.children(&frame).to_vec();
        ed.select(None);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    assert!(rt.find("titlebar/play").is_none());
    for id in [&ids[1], &ids[2], &"removed".to_owned()] {
        rt.update(|s, _| s.editor_mut().expect("editor").select(Some(id.clone())));
        rt.frame(0.016);
        assert!(rt.find("titlebar/play").is_none());
        rt.update(|s, tx| s.toggle_play(tx));
        assert!(rt.state.editor().expect("editor").prototype.is_none());
    }
    rt.update(|s, _| s.editor_mut().expect("editor").select(Some(ids[0].clone())));
    rt.frame(0.016);
    assert!(rt.find("titlebar/play").is_some());
    rt.update(|s, _| s.editor_mut().expect("editor").select_pointer(ids[1].clone(), true));
    rt.frame(0.016);
    assert!(rt.find("titlebar/play").is_none());
    rt.update(|s, _| s.editor_mut().expect("editor").select_pointer(ids[1].clone(), true));
    rt.frame(0.016);
    rt.click("titlebar/play");
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.prototype.as_ref().expect("playing").current, frame);
    let [x, y, w, h] = ed.displayed_rect(&ids[0]).expect("tile");
    rt.pointer_move(ed.viewport[0] + ed.pan[0] + (x + w / 2.) * ed.zoom, ed.viewport[1] + ed.pan[1] + (y + h / 2.) * ed.zoom);
    rt.frame(0.016);
    let play = rt.state.editor().expect("editor").prototype.as_ref().expect("playing");
    let (_, styled, _) = play.render.as_ref().expect("live render");
    assert_eq!(styled.nodes[styled.by_id[&ids[0]]].style.opacity, 0.4);
    rt.update(|s, _| s.editor_mut().expect("editor").select(None));
    rt.frame(0.016);
    rt.click(if cfg!(target_os = "macos") { "prototype/stop" } else { "titlebar/play" });
    let ed = rt.state.editor().expect("editor");
    assert!(ed.prototype.is_none());
    assert_eq!(ed.selected.as_ref(), Some(&ids[0]));
    rt.click("titlebar/play");
    rt.click("prototype/stop");
    assert!(rt.state.editor().expect("editor").prototype.is_none());
}

#[test]
fn play_uses_rendered_behavior_not_layer_names_size_or_source_language() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        for (html, eligible) in [
            ("<div data-name='React button' style='width:1200px;height:600px'>Static</div>", false),
            ("<div style='width:100px;height:50px'><input disabled></div>", false),
            ("<div inert><input type='checkbox'></div>", false),
            ("<div style='display:none'><input></div>", false),
            ("<div style='width:320px;height:400px;transition:opacity .2s'>Still</div>", false),
            ("<div style='width:320px;height:400px;animation:missing 1s'>Missing</div>", false),
            ("<style>.other:hover{opacity:.5}</style><div>Unrelated</div>", false),
            ("<style>.fixed:hover{opacity:.5}</style><div class='fixed' style='opacity:1'>Overridden</div>", false),
            ("<style>.small:hover{opacity:.5}</style><div class='small' style='width:96px;height:34px'>More</div>", true),
            ("<style>.row:hover .tag{color:red}</style><div class='row'><p class='tag'>Details</p></div>", true),
            ("<style>@keyframes enter{from{opacity:.2}to{opacity:1}}</style><div style='animation:enter .3s'>Animated</div>", true),
            ("<input type='text' placeholder='Email'>", true),
            ("<a href='https://example.org' style='display:block'>Link</a>", true),
        ] {
            ed.select(None);
            assert!(ed.paste_html(db, html), "{html}: {:?}", ed.status);
            assert_eq!(ed.play_frame().is_some(), eligible, "{html}");
        }
        ed.select(None);
        ed.paste_component(db, "export function Search() { return <input placeholder='Find' /> }");
        let placed = ed.selected_instance().expect("imported JSX").0.root_id.clone();
        assert_eq!(ed.play_frame(), Some(placed.clone()));
        ed.start_prototype(placed.clone(), 0.);
        assert_eq!(ed.prototype.as_ref().expect("playing").current, placed);
        ed.stop_prototype();
        ed.select(None);
        ed.paste_component(db, "export function Static() { return <div>Not a control</div> }");
        assert!(ed.selected_instance().is_some());
        assert!(ed.play_frame().is_none());
    });
}

#[test]
fn play_combined_states_require_reachable_hover_press_and_focus() {
    for (selector, attrs, keyboard, playable) in [
        (":hover:active", "", false, true),
        (":hover:focus", "tabindex='0'", false, true),
        (":focus-visible:hover", "tabindex='0'", true, true),
        (":hover:focus", "", false, false),
    ] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            let html = format!("<style>.tile{selector}{{opacity:.4}}</style><div {attrs} class='tile' style='width:720px;height:480px'>Preview</div>");
            assert!(ed.paste_html(db, &html), "{html}");
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
        rt.frame(0.);
        assert_eq!(rt.find("titlebar/play").is_some(), playable, "{selector} {attrs}");
        if !playable { continue; }
        rt.click("titlebar/play");
        rt.settle_all();
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        let tile = ed.selected.clone().expect("tile");
        let [x, y, w, h] = ed.displayed_rect(&tile).expect("tile bounds");
        let x = ed.viewport[0] + ed.pan[0] + (x + w / 2.) * ed.zoom;
        let y = ed.viewport[1] + ed.pan[1] + (y + h / 2.) * ed.zoom;
        rt.pointer_move(x, y);
        rt.frame(0.016);
        if keyboard {
            rt.update(|app, tx| {
                let tab = rune::KeyEvent { key: rune::Key::Tab, mods: Default::default() };
                assert!(crate::on_key(app, &tab, tx));
            });
        } else {
            rt.pointer_down(x, y);
        }
        rt.frame(0.016);
        let play = rt.state.editor().expect("editor").prototype.as_ref().expect("playing");
        let (_, styled, _) = play.render.as_ref().expect("render");
        assert_eq!(styled.nodes[styled.by_id[&tile]].style.opacity, 0.4, "{selector}");
    }
}

#[test]
fn play_hover_checks_container_queries_after_a_filled_width_animation() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>
            @keyframes widen{from{width:100px}to{width:300px}}
            main{width:720px;height:480px}
            section{container-type:inline-size;width:100px;animation:widen 80ms linear forwards}
            .target{height:56px;background-color:#000}
            @container (min-width:200px){.target:hover{background-color:red}}
            </style><main><section><div class='target'>Hover</div></section></main>"));
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.click("titlebar/play");
    rt.settle_all();
    rt.frame(0.120);
    let ed = rt.state.editor().expect("editor");
    let frame = ed.selected.as_ref().expect("frame");
    let container = &ed.index.children(frame)[0];
    let target = ed.index.children(container)[0].clone();
    assert_eq!(ed.displayed_rect(container).expect("filled container")[2], 300.);
    let [x, y, w, h] = ed.displayed_rect(&target).expect("target");
    let x = ed.viewport[0] + ed.pan[0] + (x + w / 2.) * ed.zoom;
    let y = ed.viewport[1] + ed.pan[1] + (y + h / 2.) * ed.zoom;
    for (px, expected) in [(x, "#ff0000"), (x + w, "#000000")] {
        rt.pointer_move(px, y);
        rt.frame(0.016);
        let play = rt.state.editor().expect("editor").prototype.as_ref().expect("playing");
        let (_, styled, _) = play.render.as_ref().expect("render");
        assert_eq!(styled.nodes[styled.by_id[&target]].style.background_color.to_hex(), expected);
    }
}

#[test]
fn play_hover_respects_css_timing_and_lays_out_geometry_changes() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>main{width:720px;height:480px}.hit{width:120px;height:64px;transition:opacity 200ms linear 50ms}.hit:hover{opacity:.4}.grow{width:140px;height:64px}.grow:hover{width:210px}</style><main><div class='hit'>Fade</div><div class='grow'>Expand</div></main>"));
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.click("titlebar/play");
    rt.settle_all();
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    let frame = ed.selected.as_ref().expect("frame");
    let ids = ed.index.children(frame).to_vec();
    let point = |id: &str| {
        let [x, y, ..] = ed.displayed_rect(id).expect("control");
        (ed.viewport[0] + ed.pan[0] + (x + 5.) * ed.zoom, ed.viewport[1] + ed.pan[1] + (y + 5.) * ed.zoom)
    };
    let (fade, grow) = (point(&ids[0]), point(&ids[1]));
    let render = |rt: &rune::Runtime<App>| {
        let (_, styled, layout) = rt.state.editor().expect("editor").prototype.as_ref().expect("playing").render.as_ref().expect("render");
        (styled.nodes[styled.by_id[&ids[0]]].style.opacity, layout.clone())
    };
    let initial = render(&rt).1;
    rt.pointer_move(fade.0, fade.1);
    rt.frame(0.016);
    rt.frame(0.025);
    assert_eq!(render(&rt).0, 1.);
    rt.frame(0.125);
    let (midway, layout) = render(&rt);
    assert!((midway - 0.7).abs() < 0.01, "{midway}");
    assert!(std::sync::Arc::ptr_eq(&initial, &layout));
    rt.frame(0.110);
    assert_eq!(render(&rt).0, 0.4);
    rt.pointer_move(grow.0, grow.1);
    rt.frame(0.016);
    let (_, layout) = render(&rt);
    assert_eq!(layout.boxes[layout.by_node[&ids[1]]].rect[2], 210.);
    rt.frame(0.2);
    rt.frame(0.1);
    assert_eq!(render(&rt).0, 1.);
}

fn editor_with_text() -> App {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| ed.drop_text(db, [80.0, 80.0], "Members only"));
    app
}

fn editor_with_card() -> App {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, r#"<article data-name="Card" style="position:absolute;left:80px;top:60px;display:flex;flex-direction:column;width:260px;padding:16px;gap:12px"><h2 data-name="Title" style="margin:0px">Team</h2><div data-name="Actions" style="display:flex;min-height:36px"></div></article>"#));
        ed.define_component(db);
        let root = ed.selected.clone().expect("card");
        let children = ed.index.children(&root).to_vec();
        ed.select(Some(children[0].clone()));
        ed.expose_text(db);
        ed.select(Some(children[1].clone()));
        ed.make_slot(db);
        ed.select(Some(root));
        let c = ed.selected_instance().expect("card instance").0.component_id.clone();
        ed.add_variant(db, &c, "size: sm, lg");
        assert!(ed.status.is_none(), "{:?}", ed.status);
    });
    app
}

fn same_design(actual: &sheet_model::Document, expected: &sheet_model::Document) {
    let mut actual = actual.clone();
    actual.metadata.updated_at = expected.metadata.updated_at;
    assert_eq!(&actual, expected);
}

#[test]
fn opening_a_prop_keeps_its_override_and_reviewing_a_reset_never_saves() {
    use sheet_model::{Operation, Override, PropValue, Transaction};
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        let instance = ed.selected_instance().expect("card").0.clone();
        let iid = instance.id.clone();
        let text = ed.doc.text_bindings(&instance).next().expect("title").node_id.to_owned();
        ed.set_prop(db, &iid, "title", Some(PropValue::Text("Live now".into())));
        ed.transact(db, Transaction::new("Override", vec![Operation::InstanceSetOverride {
            instance_id: iid.clone(), id: text.clone(), value: Override::Text { text: "Mic check".into() },
        }]));
        let before = ed.doc.clone();
        let revision = ed.revision();
        ed.start_prop_value(&iid, "title");
        ed.commit_prop_edit(db);
        ed.preview_reset(&iid, None);
        assert!(ed.reset_preview.is_some());
        assert_eq!(ed.revision(), revision);
        assert_eq!(ed.doc, before);
        ed.reset_preview = None;
        ed.clear_text_override(db, iid.clone(), text);
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.doc.text_bindings(&ed.doc.instances[&iid]).next().expect("title").visible_text, "Live now");
        ed.undo(db);
        same_design(&ed.doc, &before);
        ed.preview_reset(&iid, None);
        ed.set_prop(db, &iid, "title", Some(PropValue::Text("A newer title".into())));
        let revision = ed.revision();
        ed.apply_reset(db);
        assert_eq!(ed.revision(), revision);
        assert_eq!(ed.doc.instances[&iid].props["title"].display(), "A newer title");
    });
}

#[test]
fn a_layout_rebuild_keeps_pending_prop_edits_and_resets_valid() {
    use sheet_model::PropValue;
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        let iid = ed.selected_instance().expect("card").0.id.clone();
        ed.set_prop(db, &iid, "title", Some(PropValue::Text("Live now".into())));
        let revision = ed.revision();
        ed.preview_reset(&iid, None);
        ed.version += 1;
        ed.apply_reset(db);
        assert_eq!(ed.revision(), revision + 1, "{:?}", ed.status);
        ed.start_prop_value(&iid, "title");
        ed.version += 1;
        if let Some(edit) = &mut ed.prop_edit { *edit.field_mut() = rune::TextEdit::new("Encore"); }
        ed.commit_prop_edit(db);
        assert_eq!(ed.revision(), revision + 2, "{:?}", ed.status);
        assert_eq!(ed.doc.instances[&iid].props["title"].display(), "Encore");
    });
}

#[test]
fn pasted_tsx_is_one_undoable_component_with_editable_typed_props() {
    use sheet_model::{PropValue, Transaction, component_sync::LinkUsage, jsx::Import};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        let before = ed.doc.clone();
        let code = r#"export const Metric = ({ label = "Revenue", count = 2, active = false }: {
            label?: string; count?: number; active?: boolean
        }) => <section><b>{label}</b><span>{count}</span>{active && <i>New</i>}</section>"#;
        ed.paste_component(db, code);
        let inst = ed.selected_instance().expect("placed metric").0.clone();
        let c = &ed.doc.components[&inst.component_id];
        assert_eq!(c.name, "Metric");
        assert!(c.source().is_none());
        assert!(ed.component_request(&inst.id, "connect").unwrap().contains("importComponent"));
        assert!(ed.doc.node_html(&inst.root_id).contains("Revenue"));
        let inactive = ed.doc.descendants(&ed.index, &inst.root_id).into_iter()
            .find(|id| ed.doc.element(id).is_some_and(|el| el.tag == "i")).unwrap();
        assert!(!ed.rows.iter().any(|(id, _)| id == &inactive));
        let after = ed.doc.clone();
        ed.undo(db);
        same_design(&ed.doc, &before);
        ed.redo(db);
        same_design(&ed.doc, &after);
        ed.paste_component(db, code);
        ed.paste_component(db, "function Bad() { useEffect(() => {}); return <span/> }");
        ed.paste_component(db, "function A(){return <i/>} function B(){return <b/>}");
        same_design(&ed.doc, &after);
        for (prop, value) in [("label", "Orders"), ("count", "17")] {
            ed.start_prop_value(&inst.id, prop);
            *ed.prop_edit.as_mut().unwrap().field_mut() = rune::TextEdit::new(value);
            ed.commit_prop_edit(db);
        }
        assert_eq!(ed.doc.instances[&inst.id].props["label"], PropValue::Text("Orders".into()));
        assert_eq!(ed.doc.instances[&inst.id].props["count"], PropValue::Number(17.into()));
        ed.start_prop_value(&inst.id, "count");
        *ed.prop_edit.as_mut().unwrap().field_mut() = rune::TextEdit::new("no");
        ed.commit_prop_edit(db);
        assert_eq!(ed.doc.instances[&inst.id].props["count"], PropValue::Number(17.into()));
        ed.set_prop(db, &inst.id, "active", Some(PropValue::Bool(true)));
        assert!(ed.rows.iter().any(|(id, _)| id == &inactive));
        let plan = ed.doc.import_component(&Import {
            code: code.into(), path: Some("src/Metric.tsx".into()), symbol: "Metric".into(), component_id: Some(inst.component_id.clone()),
            reviewed_baseline: Some(ed.doc.component_fingerprint(&ed.doc.components[&inst.component_id]).unwrap()), ..Default::default()
        }).unwrap();
        ed.transact(db, Transaction::new("Link Metric", plan.operations));
        assert!(ed.component_request(&inst.id, "instance").is_err());
        assert!(ed.component_request(&inst.id, "link").unwrap().contains("linkComponentUsage"));
        let ops = ed.doc.link_usage(&LinkUsage {
            instance_id: inst.id.clone(), path: "src/App.tsx".into(), owner: "App".into(),
            code: "function App(){return <Metric/>}".into(), ..Default::default()
        }).unwrap();
        ed.transact(db, Transaction::new("Link usage", ops));
        for scope in ["instance", "component", "variant"] {
            let prompt = ed.component_request(&inst.id, scope).unwrap();
            assert!(prompt.contains(&ed.design.id) && prompt.contains(&inst.id));
            assert!(prompt.contains(&format!("scope \"{scope}\"")) && prompt.contains("previewComponentSync") && prompt.contains("approval"));
        }
    });
}

#[test]
fn component_layers_drill_into_text_but_protect_structure_and_keep_edits_local() {
    use sheet_model::{Node, Operation, Override, PropValue, Transaction};
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        let (first, _) = ed.selected_instance().expect("first");
        let (root, iid, component) = (first.root_id.clone(), first.id.clone(), first.component_id.clone());
        let title = ed.index.children(&root)[0].clone();
        let label = ed.index.children(&title)[0].clone();
        assert_eq!(ed.pick(&title), root);
        assert!(ed.rows.contains(&(title.clone(), 1)) && ed.rows.contains(&(label.clone(), 2)));
        ed.toggle_collapsed(db, &root, false);
        assert!(!ed.rows.iter().any(|(id, _)| id == &title));
        ed.expand_to(&label).expect("expand nested text layer");
        ed.select(None);
        ed.insert_instance(db, &component);
        let other = ed.selected.clone().expect("second");
        ed.select_pointer(title.clone(), false);
        assert_eq!(ed.selected.as_ref(), Some(&title));
        assert!(!ed.can_move(&title));
        let before = ed.revision();
        ed.duplicate(db);
        ed.delete_selected(db);
        ed.move_layer(db, &title, None);
        ed.define_component(db);
        assert_eq!(ed.revision(), before);
        ed.transact(db, Transaction::new("Legacy override", vec![Operation::InstanceSetOverride {
            instance_id: iid.clone(), id: label.clone(), value: Override::Text { text: "Legacy".into() },
        }]));
        let legacy = ed.doc.clone();
        assert!(ed.begin_canvas_text(&title));
        ed.canvas_text.as_mut().expect("editing").edit = rune::TextEdit::new("Business");
        ed.commit_canvas_text(db);
        let record = &ed.doc.instances[&iid];
        assert_eq!(record.props["title"], PropValue::Text("Business".into()));
        assert!(!record.overrides.contains_key(&label));
        let other_title = &ed.index.children(&other)[0];
        assert!(matches!(&ed.doc.nodes[&ed.index.children(other_title)[0]], Node::Text(t) if t.text == "Team"));
        ed.undo(db);
        same_design(&ed.doc, &legacy);
        ed.redo(db);
        ed.select(Some(label));
        ed.text_edit = Some(rune::TextEdit::new("Enterprise"));
        ed.commit_text(db);
        assert_eq!(ed.doc.instances[&iid].props["title"], PropValue::Text("Enterprise".into()));
    });
}

#[test]
fn component_double_click_keeps_the_editor_focused_and_commits_the_prop() {
    let app = editor_with_card();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    let card = ed.selected_instance().expect("card").0.clone();
    let title = ed.index.children(&card.root_id)[0].clone();
    let [x, y, _, h] = ed.displayed_rect(&title).expect("layout");
    let (x, y) = (ed.viewport[0] + ed.pan[0] + (x + 12.) * ed.zoom, ed.viewport[1] + ed.pan[1] + (y + h / 2.) * ed.zoom);
    let revision = ed.revision();
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }
    rt.pointer_move(x + 320., y);
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editing");
    assert_eq!(ed.selected.as_ref(), Some(&title));
    assert!(rt.find("canvas-text").is_some());
    for key in [rune::Key::End, rune::Key::Text(" plan".into()), rune::Key::Enter] {
        rt.key(rune::KeyEvent { key, mods: rune::Mods::default() });
        rt.frame(0.016);
    }
    let ed = rt.state.editor().expect("committed");
    assert!(ed.canvas_text.is_none());
    assert_eq!(ed.revision(), revision + 1);
    assert_eq!(ed.doc.instances[&card.id].props["title"], sheet_model::PropValue::Text("Team plan".into()));
}

#[test]
fn component_slot_paste_reset_and_instance_reset_are_independent_undo_steps() {
    use sheet_model::PropValue;
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        let (card, _) = ed.selected_instance().expect("card");
        let (root, iid) = (card.root_id.clone(), card.id.clone());
        let slot = ed.index.children(&root)[1].clone();
        let at = ed.movable(&root);
        ed.set_prop(db, &iid, "title", Some(PropValue::Text("Studio".into())));
        ed.set_style(db, "background", Some("#ff0000".into()));
        ed.select(None);
        ed.new_component(db);
        let button = ed.selected_instance().expect("button").0.clone();
        let clip = ed.copy_selection();
        ed.select(Some(slot.clone()));
        ed.paste(db, &clip);
        let copy = ed.selected_instance().expect("copied button").0.clone();
        assert_ne!(copy.id, button.id);
        assert_eq!(copy.component_id, button.component_id);
        assert_eq!(ed.index.children(&slot), [copy.root_id.clone()]);
        assert!(ed.can_move(&copy.root_id));
        assert!(!ed.doc.element(&copy.root_id).expect("button").styles.contains_key("position"));
        ed.select(Some(slot.clone()));
        assert!(ed.paste_html(db, "<span>Instructions</span>"));
        assert_eq!(ed.index.children(&slot).len(), 2);
        let filled = ed.doc.clone();
        ed.reset_instance(db, &iid, Some("children"));
        assert!(ed.index.children(&slot).is_empty(), "{:?}", ed.status);
        assert!(ed.doc.instances[&iid].props.contains_key("title"));
        assert!(!ed.doc.instances.contains_key(&copy.id));
        ed.undo(db);
        same_design(&ed.doc, &filled);
        ed.reset_instance(db, &iid, None);
        assert_eq!(ed.movable(&root), at);
        assert!(ed.doc.instances[&iid].props.is_empty());
        assert!(ed.index.children(&slot).is_empty());
        assert!(!ed.doc.element(&root).expect("card").styles.contains_key("background"));
        ed.undo(db);
        same_design(&ed.doc, &filled);
    });
}

#[test]
fn component_frame_duplicate_and_copy_preserve_slots_overrides_links_and_interactions() {
    use sheet_model::{Operation, Override, PropValue, Transaction, interactions::{Action, Interaction, Trigger}};
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        let card = ed.selected_instance().expect("card").0.clone();
        let slot = ed.index.children(&card.root_id)[1].clone();
        let title = ed.index.children(&card.root_id)[0].clone();
        ed.set_prop(db, &card.id, "title", Some(PropValue::Text("Members".into())));
        ed.set_prop(db, &card.id, "size", Some(PropValue::Text("lg".into())));
        ed.select(Some(title.clone()));
        ed.set_style(db, "color", Some("#5533aa".into()));
        ed.select(Some(slot.clone()));
        ed.new_component(db);
        let action = ed.selected_instance().expect("action").0.clone();
        ed.set_style(db, "border-radius", Some("16px".into()));
        ed.add_frame(db, 480., 360., "Screen");
        let frame = ed.selected.clone().expect("frame");
        ed.transact(db, Transaction::new("Compose", vec![
            Operation::NodeMove { id: card.root_id.clone(), parent_id: Some(frame.clone()), order: 1. },
            Operation::InteractionSet { id: frame.clone(), interactions: vec![Interaction {
                id: "large".into(), trigger: Trigger::Click, action: Action::SetVariant { instance: card.root_id.clone(), prop: "size".into(), value: "lg".into() },
            }] },
        ]));
        ed.select(Some(frame.clone()));
        let clip = ed.copy_selection();
        let before = ed.doc.clone();
        for paste in [false, true] {
            ed.select(Some(frame.clone()));
            if paste { ed.paste(db, &clip); } else { ed.duplicate(db); }
            let copy = ed.selected.clone().expect("copied frame");
            assert_ne!(copy, frame, "{:?}", ed.status);
            let child = &ed.index.children(&copy)[0];
            let cloned = ed.doc.instance_rooted_at(child).expect("linked card");
            assert_ne!(cloned.id, card.id);
            assert_eq!(cloned.component_id, card.component_id);
            assert_eq!(cloned.props, before.instances[&card.id].props);
            assert_eq!(ed.movable(child), ed.movable(&card.root_id));
            let header = &ed.index.children(child)[0];
            assert_eq!(cloned.overrides[header], before.instances[&card.id].overrides[&title]);
            let body = &ed.index.children(child)[1];
            let button = ed.doc.instance_rooted_at(&ed.index.children(body)[0]).expect("linked action");
            assert_ne!(button.id, action.id);
            assert_eq!(button.component_id, action.component_id);
            assert!(matches!(&button.overrides[&button.root_id], Override::CustomProperties { properties } if properties["border-radius"].as_deref() == Some("16px")));
            assert!(matches!(&ed.doc.interactions(&copy)[0].action, Action::SetVariant { instance, .. } if instance == child));
            let copied = ed.doc.clone();
            assert!(ed.doc.descendants(&ed.index, &copy).iter().all(|id| !before.nodes.contains_key(id)));
            ed.undo(db);
            same_design(&ed.doc, &before);
            ed.redo(db);
            same_design(&ed.doc, &copied);
            ed.undo(db);
            same_design(&ed.doc, &before);
        }
    });
}

#[test]
fn component_duplicate_group_and_ungroup_keep_instance_placement_and_attributes() {
    use sheet_model::{Operation, Override, PropValue, Transaction};
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        let card = ed.selected_instance().expect("card").0.clone();
        let root = card.root_id.clone();
        let (x, y) = ed.movable(&root).expect("original placement");
        let Override::CustomProperties { mut properties } = card.overrides[&root].clone() else { panic!("placed card") };
        properties.insert("background".into(), Some("#ddd".into()));
        ed.transact(db, Transaction::new("Customize", vec![
            Operation::InstanceClearOverride { instance_id: card.id.clone(), id: root.clone() },
            Operation::InstanceSetOverride {
                instance_id: card.id.clone(), id: root.clone(),
                value: Override::Attributes { attributes: [("aria-label".into(), Some("Plan".into()))].into(), properties },
            },
        ]));
        let before = ed.doc.clone();
        ed.duplicate(db);
        let copy = ed.selected_instance().expect("duplicate").0.clone();
        assert_ne!(copy.id, card.id, "{:?}", ed.status);
        let copied = copy.root_id.clone();
        ed.set_prop(db, &copy.id, "title", Some(PropValue::Text("New plan".into())));
        assert_eq!(ed.movable(&copied), Some((x + 16., y + 16.)));
        assert_eq!(ed.doc.element(&copied).expect("copy").attributes["aria-label"], "Plan");
        assert_eq!(ed.doc.element(&copied).expect("copy").styles["background"], "#ddd");
        let placed = ed.doc.clone();
        ed.frame_selection(db);
        let frame = ed.selected.clone().expect("wrapper");
        assert_ne!(frame, copied, "{:?}", ed.status);
        assert_eq!(ed.index.children(&frame), [copied.clone()]);
        assert_eq!(ed.movable(&copied), Some((0., 0.)));
        ed.ungroup(db);
        assert_eq!(ed.movable(&copied), Some((x + 16., y + 16.)), "{:?}", ed.status);
        assert_eq!(ed.doc.instance_rooted_at(&copied).expect("link").id, copy.id);
        assert_eq!(ed.doc.element(&copied).expect("unwrapped").attributes["aria-label"], "Plan");
        ed.undo(db);
        ed.undo(db);
        same_design(&ed.doc, &placed);
        ed.undo(db);
        ed.undo(db);
        same_design(&ed.doc, &before);
    });
}

#[test]
fn component_interactions_target_copied_siblings_after_a_rerender() {
    use sheet_model::{Operation, PropValue, Transaction, interactions::{Action, Interaction, Trigger}};
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        let card = ed.selected_instance().expect("card").0.clone();
        let template = card.bindings[&card.root_id].clone();
        ed.add_rect(db, [470., 110., 160., 70.]);
        let target = ed.selected.clone().expect("sibling");
        ed.transact(db, Transaction::new("Link", vec![Operation::InteractionSet {
            id: template, interactions: vec![Interaction {
                id: "highlight".into(), trigger: Trigger::Click, action: Action::ToggleClass { target: target.clone(), class: "highlight".into() },
            }],
        }]));
        ed.select_pointer(card.root_id.clone(), true);
        let before = ed.doc.clone();
        ed.duplicate(db);
        let roots = ed.ordered_selection();
        assert_eq!(roots.len(), 2);
        let copy = ed.doc.instance_rooted_at(&roots[0]).expect("copied card").clone();
        assert_ne!(copy.id, card.id, "{:?}", ed.status);
        assert_ne!(roots[1], target);
        ed.set_prop(db, &copy.id, "size", Some(PropValue::Text("lg".into())));
        assert!(matches!(&ed.doc.interactions(&copy.root_id)[0].action, Action::ToggleClass { target, .. } if target == &roots[1]));
        assert!(matches!(&ed.doc.interactions(&card.root_id)[0].action, Action::ToggleClass { target: old, .. } if old == &target));
        ed.undo(db);
        ed.undo(db);
        same_design(&ed.doc, &before);
    });
}

#[test]
fn component_wrapping_an_explicitly_emptied_root_slot_does_not_restore_its_default() {
    use sheet_model::{Operation, Transaction};
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        ed.define_component(db);
        ed.make_slot(db);
        let inner = ed.selected.clone().expect("root slot");
        let text = ed.index.children(&inner)[0].clone();
        ed.select(Some(text));
        ed.delete_selected(db);
        assert!(ed.index.children(&inner).is_empty());
        ed.add_frame(db, 420., 260., "Container");
        let frame = ed.selected.clone().expect("frame");
        ed.transact(db, Transaction::new("Move", vec![Operation::NodeMove { id: inner, parent_id: Some(frame), order: 1. }]));
        let before = ed.doc.clone();
        ed.define_component(db);
        let component = ed.selected_instance().expect("outer").0.component_id.clone();
        let after = ed.doc.clone();
        ed.undo(db);
        same_design(&ed.doc, &before);
        ed.redo(db);
        same_design(&ed.doc, &after);
        ed.select(None);
        ed.insert_instance(db, &component);
        let outer = ed.selected.as_ref().expect("second");
        let child = &ed.index.children(outer)[0];
        assert!(ed.doc.instance_rooted_at(child).is_some());
        assert!(ed.slots.contains(child));
        assert!(ed.index.children(child).is_empty(), "intentionally empty, not an unexpanded placeholder");
        let root = child.clone();
        let iid = ed.doc.instance_rooted_at(&root).expect("inner card").id.clone();
        ed.reset_instance(db, &iid, Some("children"));
        assert!(ed.index.children(&root).is_empty(), "reset must honor an empty default in the enclosing template");
    });
}

#[test]
fn component_creation_preserves_nested_instances_and_their_defaults_on_future_uses() {
    use sheet_model::{Operation, PropValue, Transaction};
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        let card = ed.selected_instance().expect("card").0.clone();
        let title = ed.index.children(&card.root_id)[0].clone();
        let slot = ed.index.children(&card.root_id)[1].clone();
        ed.set_prop(db, &card.id, "title", Some(PropValue::Text("Nested title".into())));
        ed.select(Some(title.clone()));
        ed.set_style(db, "color", Some("#5533aa".into()));
        ed.select(Some(slot));
        ed.new_component(db);
        let button = ed.selected_instance().expect("slot button").0.clone();
        ed.add_frame(db, 480., 360., "Screen");
        let frame = ed.selected.clone().expect("frame");
        ed.transact(db, Transaction::new("Move", vec![Operation::NodeMove { id: card.root_id.clone(), parent_id: Some(frame.clone()), order: 1. }]));
        let before = ed.doc.clone();
        ed.define_component(db);
        let outer = ed.doc.instance_rooted_at(&frame).unwrap_or_else(|| panic!("{:?}", ed.status)).clone();
        assert_eq!(ed.doc.instances[&card.id], before.instances[&card.id]);
        assert!(outer.bindings.contains_key(&card.root_id) && !outer.bindings.contains_key(&title));
        assert_eq!(ed.component_uses(&card.component_id).count(), 1);
        let after = ed.doc.clone();
        ed.undo(db);
        same_design(&ed.doc, &before);
        ed.redo(db);
        same_design(&ed.doc, &after);
        ed.select(None);
        ed.insert_instance(db, &outer.component_id);
        let second = ed.selected.clone().expect("second");
        let nested = ed.index.children(&second)[0].clone();
        assert_eq!(ed.index.children(&nested).len(), 2);
        let nested_title = &ed.index.children(&nested)[0];
        let nested_slot = &ed.index.children(&nested)[1];
        let new_card = ed.doc.instance_rooted_at(&nested).expect("nested card");
        let placeholder = ed.doc.instance_rooted_at(&outer.bindings[&card.root_id]).expect("nested template");
        assert!(placeholder.populated);
        assert_eq!(placeholder.props["title"], PropValue::Text("Nested title".into()));
        let placeholder_title = &ed.index.children(&placeholder.root_id)[0];
        assert_eq!(placeholder.overrides[placeholder_title], after.instances[&card.id].overrides[&title]);
        assert_eq!(ed.doc.effective_props(new_card).expect("inherited title")["title"], PropValue::Text("Nested title".into()));
        assert!(matches!(&ed.doc.nodes[&ed.index.children(nested_title)[0]], sheet_model::Node::Text(t) if t.text == "Nested title"));
        assert_eq!(ed.doc.element(nested_title).expect("title").styles["color"], "#5533aa");
        assert_eq!(ed.index.children(nested_slot).len(), 1);
        let new_button = ed.doc.instance_rooted_at(&ed.index.children(nested_slot)[0]).expect("nested button");
        assert_eq!(new_button.component_id, button.component_id);
        assert_ne!(new_button.id, button.id);
        assert!(!ed.doc.instance_rooted_at(&second).expect("outer").bindings.contains_key(nested_title));
        let new_id = new_button.id.clone();
        let slot_id = nested_slot.clone();
        let outer_id = ed.doc.instance_rooted_at(&second).expect("outer").id.clone();
        let before_reset = ed.doc.clone();
        ed.reset_instance(db, &outer_id, None);
        assert_eq!(ed.index.children(&slot_id).len(), 1, "{:?}", ed.status);
        let restored = ed.doc.instance_rooted_at(&ed.index.children(&slot_id)[0]).expect("restored button");
        assert_eq!(restored.component_id, button.component_id);
        assert_ne!(restored.id, new_id);
        ed.undo(db);
        same_design(&ed.doc, &before_reset);
        ed.select(Some(nested.clone()));
        assert_eq!(ed.selected_instance().expect("nested selected").0.component_id, card.component_id);
        let revision = ed.revision();
        ed.delete_selected(db);
        ed.detach_instance(db);
        ed.duplicate(db);
        assert_eq!(ed.revision(), revision);
        let clip = ed.copy_selection();
        ed.select(None);
        ed.paste(db, &clip);
        let copied = ed.selected_instance().expect("independent linked card").0;
        assert_ne!(copied.root_id, nested);
        assert_eq!(copied.props["title"], PropValue::Text("Nested title".into()));
        let copied_title = &ed.index.children(&copied.root_id)[0];
        assert_eq!(copied.overrides[copied_title], after.instances[&card.id].overrides[&title]);
        ed.undo(db);
        ed.select(Some(second.clone()));
        let before_detach = ed.doc.clone();
        ed.detach_instance(db);
        assert!(ed.doc.instance_rooted_at(&second).is_none(), "{:?}", ed.status);
        let child = ed.doc.instance_rooted_at(&nested).expect("nested link survived");
        assert_eq!(child.component_id, card.component_id);
        assert_eq!(child.props["title"], PropValue::Text("Nested title".into()));
        assert_eq!(child.overrides[&ed.index.children(&nested)[0]], after.instances[&card.id].overrides[&title]);
        assert!(ed.can_move(&nested));
        let detached = ed.doc.clone();
        ed.undo(db);
        same_design(&ed.doc, &before_detach);
        ed.redo(db);
        same_design(&ed.doc, &detached);
    });
}

#[test]
fn choosing_a_component_option_commits_one_transaction_on_release() {
    let app = editor_with_card();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    let revision = rt.state.editor().unwrap().revision();
    rt.click("prop/size/options/lg");
    rt.frame(0.016);
    assert_eq!(rt.state.editor().unwrap().revision(), revision + 1);
    let (x, y) = rt.find("prop/size/options/lg").unwrap();
    let (end, _) = rt.find("prop/size/options/sm").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(end, y);
    rt.frame(0.016);
    assert_eq!(rt.state.editor().unwrap().revision(), revision + 1);
    rt.pointer_up(end, y);
    rt.frame(0.016);
    assert_eq!(rt.state.editor().unwrap().revision(), revision + 2);
    let ed = rt.state.editor().unwrap();
    assert_eq!(ed.selected_instance().unwrap().0.props["size"], sheet_model::PropValue::Text("sm".into()));
}

#[test]
fn svg_clipboard_paste_into_this_slot_keeps_the_explicit_target() {
    let app = editor_with_card();
    let ed = app.editor().expect("editor");
    let slot = ed.index.children(&ed.selected_instance().expect("card").0.root_id)[1].clone();
    let board = rune::clipboard::memory();
    board.set_text("<svg style='width:100px;height:60px'><rect width='100' height='60'/></svg>");
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.use_clipboard(&board);
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    rt.click("prop/children/paste");
    rt.frame(0.016);
    rt.frame(0.016);
    let ed = rt.state.editor().expect("pasted");
    let svg = ed.doc.element(ed.selected.as_deref().expect("selection")).expect("artwork");
    assert_eq!(svg.tag, "svg");
    assert_eq!(svg.parent_id.as_ref(), Some(&slot));
    assert_eq!(ed.index.children(&slot), [svg.id.clone()]);
    assert!(!svg.styles.contains_key("position"));
}

#[test]
fn component_library_inserts_by_button_or_drag_and_the_slot_accepts_a_real_paste() {
    let app = editor_with_card();
    let ed = app.editor().expect("editor");
    let card = ed.selected_instance().expect("card").0.clone();
    let slot = ed.index.children(&card.root_id)[1].clone();
    let library = format!("component/{}", card.component_id);
    let board = rune::clipboard::memory();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.use_clipboard(&board);
    rt.frame(0.);
    show_layers(&mut rt);
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.find("prop/add/variant").is_none());
    rt.click("instance/shared");
    rt.frame(0.016);
    assert!(rt.find("prop/add/variant").is_some());
    rt.click(&format!("layer/{slot}"));
    rt.frame(0.016);
    let ed = rt.state.editor().expect("slot selected");
    assert_eq!(ed.selected.as_ref(), Some(&slot));
    assert!(!ed.editing_shared_props);
    assert!(rt.find(&format!("slot/{slot}")).is_some());
    rt.click(&format!("layer/{}", card.root_id));
    rt.frame(0.016);
    rt.click(&format!("{library}/insert"));
    rt.frame(0.016);
    let ed = rt.state.editor().expect("instance inserted");
    assert_eq!(ed.component_uses(&card.component_id).count(), 2);
    assert_ne!(ed.selected.as_ref(), Some(&card.root_id));
    rt.click(&library);
    rt.frame(0.016);
    let ed = rt.state.editor().expect("navigated");
    assert_eq!(ed.selected.as_ref(), Some(&card.root_id));
    let before = ed.revision();
    let [x, y, w, h] = ed.viewport;
    let point = [x + w * 0.2, y + h * 0.2];
    let (sx, sy) = rt.find(&library).expect("library row");
    rt.pointer_move(sx, sy);
    rt.pointer_down(sx, sy);
    rt.pointer_move(point[0], point[1]);
    rt.frame(0.016);
    assert_eq!(rt.state.editor().expect("preview").revision(), before);
    assert!(rt.find("component/preview").is_some());
    rt.pointer_up(point[0], point[1]);
    rt.frame(0.016);
    let ed = rt.state.editor().expect("placed");
    assert_eq!(ed.revision(), before + 1, "{:?}", ed.status);
    assert_eq!(ed.component_uses(&card.component_id).count(), 3);
    assert!(ed.component_drag.is_none());
    rt.update(|app, tx| app.copy_layers(tx));
    rt.frame(0.016);
    rt.click(&format!("layer/{}", card.root_id));
    rt.frame(0.016);
    rt.click("prop/children/paste");
    rt.frame(0.016);
    rt.frame(0.016);
    let ed = rt.state.editor().expect("pasted");
    assert_eq!(ed.index.children(&slot).len(), 1, "{:?}", ed.status);
    let child = &ed.index.children(&slot)[0];
    assert_eq!(ed.doc.instance_rooted_at(child).expect("linked paste").component_id, card.component_id);
    assert_eq!(ed.selected.as_ref(), Some(child));
}

#[test]
fn component_subtree_transactions_reject_invalid_or_incomplete_graphs_atomically() {
    use sheet_model::{Operation, Transaction};
    let mut app = editor_with_card();
    let ed = app.editor_mut().expect("editor");
    let clip = ed.copy_selection();
    let card = ed.selected_instance().expect("card").0;
    let copy = clip.fresh_copy().expect("copy");
    let invalid = |layers: sheet_model::clipboard::Layers| {
        assert!(ed.doc.apply(&Transaction::new("Invalid", vec![layers.into_operation()])).is_err());
    };
    invalid(clip.clone());
    let mut tampered = copy.clone();
    tampered.instances[0].bindings.remove(tampered.nodes[1].id());
    invalid(tampered);
    let mut foreign = copy.clone();
    foreign.instances[0].bindings.insert(card.root_id.clone(), card.bindings[&card.root_id].clone());
    invalid(foreign);
    let mut duplicate_id = copy.clone();
    duplicate_id.instances[0].id = card.id.clone();
    invalid(duplicate_id);
    let mut stale = copy.clone();
    stale.instances[0].component_id = "missing".into();
    invalid(stale);
    let mut wrong_parent = copy.clone();
    if let sheet_model::Node::Element(node) = &mut wrong_parent.nodes[0] {
        node.parent_id = Some(card.root_id.clone());
    }
    invalid(wrong_parent);
    let mut cycle = copy.clone();
    if let sheet_model::Node::Element(node) = &mut cycle.nodes[0] {
        node.parent_id = Some(node.id.clone());
    }
    invalid(cycle);
    let mut unbound = copy;
    let stray = sheet_model::TextNode {
        id: "rogue".into(), parent_id: Some(unbound.instances[0].root_id.clone()), order: 4., text: "Not in the template".into(),
    };
    unbound.nodes.push(sheet_model::Node::Text(stray));
    invalid(unbound);
    let mut recursive = clip.fresh_copy().expect("copy");
    if let sheet_model::Node::Element(node) = &mut recursive.nodes[0] {
        node.parent_id = Some(card.bindings[&card.root_id].clone());
    }
    let transaction = Transaction::new("Recursive template", vec![Operation::InstanceDelete { id: card.id.clone() }, recursive.into_operation()]);
    assert!(ed.doc.apply(&transaction).is_err());
    assert!(ed.doc.instances.contains_key(&card.id));
}

#[test]
fn agent_edits_arrive_between_frames_without_interrupting_navigation_or_a_preview() {
    use sheet_model::{Transaction, html::Target};
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("temporary catalog");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    let (wake, ready) = std::sync::mpsc::channel();
    app.external_edits.on_ready(move || { let _ = wake.send(()); });
    app.create();
    app.with_editor(|ed, db| ed.add_frame(db, 320., 160., "Local"));
    let ed = app.editor().expect("open");
    let design = ed.design.id.clone();
    let selected = ed.selected.clone();
    let initial = ed.revision();
    let agent = sheet_db::Db::open_worker(&path).expect("second connection");
    let append = || {
        let (summary, doc) = agent.current_design(&design).expect("read design");
        let plan = doc.import_html("<main style='width:120px;height:100px'>Added</main>", Target::Append { parent: None }).expect("import");
        let id = plan.roots[0].clone();
        let saved = agent.apply(&design, summary.revision, &Transaction::new("Append", plan.operations), "Claude").expect("append");
        assert!(matches!(saved, sheet_db::Applied::Applied { .. }));
        id
    };
    let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
    rt.frame(0.);
    let first = append();
    rt.update(|app, tx| {
        crate::poll(app, 0.1, tx);
        let ed = app.editor_mut().expect("editor");
        assert_eq!(ed.revision(), initial, "poll must return before laying out the agent's page");
        ed.set_camera([41., 65.], 1.25);
        ed.begin_resize([1, 1]);
        ed.preview_resize([10., 15.], false);
    });
    ready.recv_timeout(Duration::from_secs(5)).expect("first layout ready");
    let last = append();
    rt.update(|app, tx| {
        crate::poll(app, 0.2, tx);
        app.with_editor(|ed, db| {
            assert_eq!(ed.revision(), initial);
            assert!(ed.live_base.is_some());
            ed.end_resize(db, true);
        });
    });
    rt.update(|app, tx| { crate::poll(app, 0.3, tx); });
    ready.recv_timeout(Duration::from_secs(5)).expect("latest layout ready");
    rt.update(|app, tx| { crate::poll(app, 0.4, tx); });
    let ed = rt.state.editor().expect("open");
    assert_eq!(ed.revision(), initial + 2);
    assert_eq!((ed.pan, ed.zoom), ([41., 65.], 1.25));
    assert_eq!(ed.selected, selected);
    assert!(ed.layout.by_node.contains_key(&first) && ed.layout.by_node.contains_key(&last));

    let another = append();
    rt.update(|app, tx| { crate::poll(app, 0.5, tx); });
    ready.recv_timeout(Duration::from_secs(5)).expect("layout for previous tab");
    rt.update(|app, tx| {
        app.create();
        let other = app.editor().expect("new tab").design.id.clone();
        assert_ne!(other, design);
        crate::poll(app, 0.6, tx);
        let ed = app.editor().expect("new tab");
        assert_eq!(ed.design.id, other);
        assert!(ed.doc.nodes.is_empty());
        app.open(&design);
        assert!(app.editor().expect("original tab").layout.by_node.contains_key(&another));
    });
}

#[test]
fn design_links_route_by_id_and_archived_or_missing_links_preserve_the_current_tab() {
    let app = App::init_at(":memory:".into(), true);
    let db = app.db.as_ref().expect("db");
    let other = db.create("Untitled").expect("other");
    let design = db.create("Untitled").expect("design");
    let archived = db.create("Archive").expect("archived");
    db.set_archived(&archived.id, true).expect("archive");
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    rt.update(|app, tx| {
        let (prefix, other_prefix) = if cfg!(debug_assertions) {
            ("sheet-dev://design/", "sheet://design/")
        } else {
            ("sheet://design/", "sheet-dev://design/")
        };
        app.open_design_link(&format!("{other_prefix}{}", design.id), tx);
        assert!(app.editor().is_none());
        app.open_design_link(&format!("{prefix}{}", design.id), tx);
        assert_eq!(app.editor().expect("open").design.id, design.id);
        app.open_palette(tx);
        let palette = app.palette.as_mut().expect("palette");
        palette.query = rune::TextEdit::new(&other.id);
        assert!(matches!(palette.hits().as_slice(), [crate::palette::Hit::Design {id, ..}] if *id == other.id));
        app.palette = None;
        for (id, msg) in [(archived.id.as_str(), "archived"), ("design_missing", "missing"), ("../../etc", "invalid")] {
            app.open_design_link(&format!("{prefix}{id}"), tx);
            let ed = app.editor().expect("still open");
            assert_eq!(ed.design.id, design.id);
            assert!(ed.status.as_deref().is_some_and(|v| v.contains(msg)), "{:?}", ed.status);
        }
        app.open_design_link(&format!("{prefix}{}", other.id), tx);
        assert_eq!(app.editor().expect("switched").design.id, other.id);
        assert_eq!(app.tab_order.len(), 2);
    });
}

#[test]
fn escape_dismisses_permanent_delete_without_archiving_the_design() {
    let mut app = App::init_at(":memory:".into(), true);
    let design = app.db.as_ref().expect("db").create("Board").expect("design");
    app.with_home(|h, db| {
        h.refresh(db);
        h.confirm_delete = Some(crate::home::ConfirmDelete { id: design.id.clone(), name: design.name });
    });
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    assert!(rt.find("home/confirm-delete/cancel").is_some());
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
    rt.frame(0.016);
    assert!(matches!(&rt.state.screen, crate::Screen::Home(h) if h.confirm_delete.is_none()));
    assert!(rt.state.db.as_ref().expect("db").get(&design.id).expect("kept").summary.archived_at.is_none());
}

#[test]
fn canvas_shift_click_toggles_siblings_even_over_nested_content() {
    use rune::{Mods, PhysicalInput};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        for x in [40., 260.] {
            ed.add_rect(db, [x, 60., 200., 140.]);
            ed.add_rect(db, [x + 40., 90., 120., 80.]);
        }
        ed.fitted = true;
        ed.set_camera([120., 180.], 1.);
        ed.select(None);
    });
    let ed = app.editor().expect("editor");
    let ids = ed.doc.roots.clone();
    let children = ids.iter().map(|id| ed.index.children(id)[0].clone()).collect::<Vec<_>>();
    let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
    rt.frame(0.);
    rt.frame(0.016);
    let mut click = |x: f32, shift: bool, expected: &[String]| {
        let ed = rt.state.editor().expect("editor");
        let x = ed.viewport[0] + ed.pan[0] + x * ed.zoom;
        let y = ed.viewport[1] + ed.pan[1] + 130. * ed.zoom;
        rt.physical_input(PhysicalInput::Modifiers(Mods { shift, ..Default::default() }));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        assert_eq!(ed.selection().cloned().collect::<Vec<_>>(), expected, "at {x}, {y}, shift {shift}");
    };
    click(140., false, &ids[..1]);
    click(360., true, &ids);
    click(360., true, &ids[..1]);
    click(360., true, &ids);
    click(140., true, &ids[1..]);
    click(250., true, &[]);
    // Ordinary clicks still drill in. Shift-click in another container starts over.
    click(140., false, &ids[..1]);
    click(140., false, &children[..1]);
    click(360., true, &children[1..]);
}

#[test]
fn shift_click_nudges_and_groups_siblings_without_changing_their_order() {
    use rune::{Key, KeyEvent, Mods, PhysicalInput};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [70., 60., 92., 44.]);
        ed.drop_text(db, [95., 148.], "Subtitle");
    });
    let ids = app.editor().expect("editor").doc.roots.clone();
    assert_eq!(ids.len(), 2);
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.0);
    show_layers(&mut rt);
    let shift = Mods { shift: true, ..Mods::default() };
    let cmd = Mods { cmd: true, ..Mods::default() };
    rt.click(&format!("layer/{}", ids[1]));
    rt.physical_input(PhysicalInput::Modifiers(shift));
    rt.click(&format!("layer/{}", ids[0]));
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.016);
    assert!(rt.find("selection/group").is_some());
    rt.state.with_editor(|ed, db| {
        assert_eq!(ed.ordered_selection(), ids);
        ed.publish_focus(db);
        let focus = db.editor_focus().expect("focus").expect("open").0;
        assert_eq!(focus.selection, [ids[1].clone(), ids[0].clone()]);
    });
    let rects = |ed: &crate::editor::Editor| {
        ids.iter().map(|id| ed.layout.boxes[ed.layout.by_node[id]].rect).collect::<Vec<_>>()
    };
    let before = rects(rt.state.editor().expect("editor"));
    for (key, mods) in [(Key::Right, Mods::default()), (Key::Down, shift)] {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.016);
    }
    let moved = rects(rt.state.editor().expect("editor"));
    for ([x, y, w, h], actual) in before.into_iter().zip(&moved) {
        assert_eq!(*actual, [x + 1., y + 10., w, h]);
    }
    let revision = rt.state.editor().expect("editor").revision();
    rt.key(KeyEvent { key: Key::Command('g'), mods: cmd });
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.revision(), revision + 1, "{:?}", ed.status);
    let group = ed.selected.as_ref().expect("group");
    assert_eq!(ed.index.children(group), &ids);
    assert_eq!(rects(ed), moved);
    let [x, y, w, h] = ed.layout.boxes[ed.layout.by_node[group]].rect;
    assert_eq!([x, y], [71., 70.]);
    assert_eq!(w, (moved[1][0] + moved[1][2] - x).max(92.));
    assert_eq!(h, moved[1][1] + moved[1][3] - y);
    rt.key(KeyEvent { key: Key::Command('z'), mods: cmd });
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.doc.roots, ids);
    assert_eq!(rects(ed), moved);
}

#[test]
fn selection_tracks_a_parked_design_and_clears_on_close_and_quit() {
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        ed.add_rect(db, [70., 60., 92., 44.]);
        ed.publish_focus(db);
    });
    let focus = |app: &App| app.db.as_ref().expect("db").editor_focus().expect("focus").map(|f| f.0);
    let original = focus(&app).expect("selection");
    assert!(original.page_id.is_some());
    assert_eq!(original.selection.len(), 1);
    app.go_home();
    assert!(focus(&app).is_none());
    app.open(&original.design_id);
    assert_eq!(focus(&app).as_ref(), Some(&original));
    app.close_tab(&original.design_id);
    assert!(focus(&app).is_none());
    app.open(&original.design_id);
    assert!(focus(&app).is_some());
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.update(crate::save_cameras_on_quit);
    assert!(focus(&rt.state).is_none());
}

#[test]
fn assigning_one_pin_leaves_the_other_open() {
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        for body in ["Adjust the title", "Make this blue"] {
            db.create_comment(&ed.design.id, &ed.doc.roots[0], "Title", body).expect("comment");
        }
        ed.set_right(db, crate::editor::RightTab::Comments);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.frame(0.);
    let id = rt.state.editor().expect("editor").comments[0].id.clone();
    rt.click(&format!("comment/assign/{id}"));
    rt.frame(0.016);
    rt.click("menu/item/1/codex");
    rt.frame(0.032);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.comments.len(), 2);
    for c in &ed.comments {
        assert_eq!(c.status.agent(), (c.id == id).then_some("codex"));
        assert!(c.status.batch_id().is_none());
    }
}

#[test]
fn copy_duplicate_and_delete_keep_sibling_subtrees_together() {
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        ed.drop_text(db, [95., 148.], "Subtitle");
        let original = ed.doc.roots.clone();
        ed.select_pointer(original[0].clone(), true);
        let html = ed.selection_html().expect("copy");
        assert!(html.contains("Members only") && html.contains("Subtitle"));
        ed.export_selection = true;
        assert!(ed.export_file(db).is_err());
        let revision = ed.revision();
        ed.duplicate(db);
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.doc.roots.len(), 4);
        assert_eq!(ed.ordered_selection(), ed.doc.roots[2..]);
        assert_eq!(ed.selection_html().expect("copy").matches("Subtitle").count(), 1);
        let duplicated = ed.doc.roots.clone();
        ed.delete_selected(db);
        assert_eq!(ed.doc.roots, original);
        ed.undo(db);
        assert_eq!(ed.doc.roots, duplicated);
        ed.undo(db);
        assert_eq!(ed.doc.roots, original);
    });
}

#[test]
fn arrows_edit_text_without_nudging_the_layer() {
    let mut app = editor_with_text();
    app.with_editor(|ed, _| {
        let id = ed.selected.clone().expect("text layer");
        assert!(ed.begin_canvas_text(&id));
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.0);
    rt.update(|_, tx| tx.focus("canvas-text", false));
    rt.frame(0.016);
    let revision = rt.state.editor().expect("editor").revision();
    for key in [rune::Key::End, rune::Key::Left, rune::Key::Text("!".into())] {
        rt.key(rune::KeyEvent { key, mods: rune::Mods::default() });
        rt.frame(0.016);
    }
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.revision(), revision);
    assert_eq!(ed.canvas_text.as_ref().expect("editing").edit.text, "Members onl!y");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn window_buttons_leave_room_for_home_and_editor_actions() {
    for (leading, trailing) in [(110., 0.), (0., 138.)] {
        let mut rt = rune::Runtime::new(editor_with_text(), crate::view, (960., 620.), rune::Env::default());
        rt.set_chrome_insets(rune::ChromeInsets::new(leading, trailing, 48.));
        let check = |rt: &mut rune::Runtime<App>, actions: [&str; 3]| {
            rt.frame(0.016);
            rt.settle_all();
            let elements = rt.elements();
            for key in actions {
                let [x, y, w, _] = elements.iter().find(|e| e.key.as_deref() == Some(key)).expect(key).rect;
                assert!(y >= 48. || (x >= leading && x + w <= 960. - trailing), "{key} overlaps a window button");
            }
        };
        check(&mut rt, ["file/menu", "commit/open", "right-tabs/export"]);
        rt.click("titlebar/home");
        check(&mut rt, ["file/menu", "search", "settings"]);
    }
}

#[test]
fn canvas_toolbar_and_zoom_have_independent_targets_with_an_inspector() {
    // Logical sizes include 1440 × 900 and the minimum 960 × 620 at 150% scale.
    for size in [(960., 620.), (960., 600.), (640., 413.), (1280., 800.), (1800., 1125.)] {
        let mut rt = rune::Runtime::new(editor_with_text(), crate::view, size, rune::Env::default());
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.find("right-island").is_some(), "{size:?}");
        let zoom = rt.state.editor().expect("editor").zoom;
        for (key, expected) in [("tool/text", Tool::Text), ("tool/comment", Tool::Comment)] {
            let (x, y) = rt.find(key).expect("tool");
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.settle_all();
            rt.frame(0.016);
            let ed = rt.state.editor().expect("editor");
            assert_eq!(ed.tool, expected, "{key} at {size:?}, ({x}, {y})");
            assert_eq!(ed.zoom, zoom, "{key} at {size:?}");
        }
        rt.click("zoom/out");
        assert!(rt.state.editor().expect("editor").zoom < zoom, "{size:?}");
    }
}

#[test]
fn opening_a_variable_reveals_the_form_and_alignment_has_names() {
    let mut rt = rune::Runtime::new(editor_with_text(), crate::view, (1440.0, 900.0), rune::Env::default());
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(0.016);
    let before = rt.elements();
    for (value, name) in [("left", "Align text left"), ("center", "Center text"), ("right", "Align text right")] {
        let key = format!("type/align/{value}");
        let item = before.iter().find(|e| e.key.as_ref() == Some(&key)).expect("alignment option");
        assert_eq!(item.label.as_deref(), Some(name));
    }
    rt.update(|_, tx| tx.scroll_into_view_in("inspector", "var/add"));
    rt.settle_all();
    rt.click("var/add");
    rt.settle_all();
    rt.frame(0.016);
    let after = rt.elements();
    let element = |key: &str| after.iter().find(|e| e.key.as_deref() == Some(key)).expect("control");
    let [_, top, _, height] = element("inspector").rect;
    assert!(element("var/new/name").focused);
    for key in ["var/new/name", "var/new/value", "var/new/save"] {
        let [_, y, _, h] = element(key).rect;
        assert!(
            y >= top - 1.0 && y + h <= top + height + 1.0,
            "{key} at {y}..{}, inspector {top}..{}",
            y + h,
            top + height
        );
    }
}

#[test]
fn component_resets_preserve_placement_and_separate_props_from_appearance() {
    use sheet_model::PropValue;
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        ed.define_component(db);
        ed.expose_text(db);
        let component = ed.bound_selection().expect("component").component;
        let prop = &component.props.first().expect("text prop").name;
        ed.select(None);
        ed.insert_instance(db, &component.id);
        let instance = ed.bound_selection().expect("new instance").instance;
        let root = &instance.root_id;
        let origin = |e: &crate::editor::Editor| e.layout.boxes[e.layout.by_node[root]].rect[..2].to_vec();
        let at = origin(ed);
        assert_ne!(at, [0., 0.]);
        assert!(ed.override_reset().is_none(), "placement alone is not a style override");
        ed.set_prop(db, &instance.id, prop, Some(PropValue::Text("Invite only".into())));
        ed.set_style(db, "color", Some("#ff0000".into()));
        assert!(ed.override_reset().is_some());
        ed.clear_override(db);
        assert_eq!(origin(ed), at);
        assert_eq!(ed.doc.instances[&instance.id].props[prop], PropValue::Text("Invite only".into()));
        assert_ne!(ed.style("color"), Some("#ff0000"));
        ed.undo(db);
        assert_eq!(ed.style("color"), Some("#ff0000"));
        ed.redo(db);
        ed.set_prop(db, &instance.id, prop, None);
        assert_eq!(
            ed.prop_value(&ed.doc.instances[&instance.id], &component, prop),
            PropValue::Text("Members only".into())
        );
        assert_eq!(origin(ed), at);
    });
}

#[test]
fn native_exports_follow_the_page_and_rename_and_keep_images_without_the_database() {
    use crate::editor::ExportFormat;
    let dir = tempfile::tempdir().expect("sandbox");
    let poster = dir.path().join("poster.png");
    let original = image::RgbaImage::from_pixel(4, 3, image::Rgba([84, 25, 128, 255]));
    original.save(&poster).expect("png");
    let mut app = App::init_at(dir.path().join("test.db"), true);
    app.create();
    let file = dir.path().join("offprint.html");
    app.with_editor(|ed, db| {
        ed.import_images(db, &[rune::FileHandle::from_path(poster)], Some([120., 120.]));
        let id = ed.selected.clone().expect("poster");
        let url = ed.assets[0].src();
        ed.patch_styles(db, &id, [("background-image".into(), Some(format!("url('{url}')")))].into(), "Backdrop");
        ed.add_page(db);
        ed.drop_text(db, [80., 80.], "Second page");
        db.rename(&ed.design.id, "Offprint").expect("rename");
        ed.export_selection = false;
        ed.export_format = ExportFormat::Html;
        let (bytes, name) = ed.export_file(db).expect("export second");
        assert_eq!(name, "offprint.html");
        let second = String::from_utf8(bytes).expect("page");
        assert!(second.contains("Second page") && !second.contains("data:image"));
        ed.select(None);
        ed.set_page(None);
        let (bytes, _) = ed.export_file(db).expect("export first");
        std::fs::write(&file, bytes).expect("move export");
        ed.reload(db);
        assert_eq!(ed.design.name, "Offprint");
        assert_eq!(ed.doc.name, "Offprint");
        ed.export_format = ExportFormat::Json;
        let (bytes, name) = ed.export_file(db).expect("json");
        assert_eq!(name, "offprint.json");
        assert_eq!(serde_json::from_slice::<sheet_model::Document>(&bytes).expect("document").name, "Offprint");
    });
    drop(app);
    let html = std::fs::read_to_string(file).expect("standalone file");
    assert!(html.contains("<title>Offprint</title>") && !html.contains("Second page") && !html.contains("/api/asset/"));
    let embedded: Vec<_> = html.split("data:image/png;base64,").skip(1).collect();
    assert_eq!(embedded.len(), 2);
    for data in embedded {
        let encoded = data.split(['"', '\'', ')', '&']).next().expect("encoded png");
        let bytes = sheet_db::b64::decode(encoded).expect("base64");
        assert_eq!(image::load_from_memory(&bytes).expect("embedded png").to_rgba8(), original);
    }
}

#[test]
fn a_canvas_image_drop_creates_a_layer_at_the_pointer_and_a_reusable_asset() {
    let dir = tempfile::tempdir().expect("sandbox");
    let image = dir.path().join("poster.png");
    image::RgbaImage::new(80, 40).save(&image).expect("png");
    let mut app = App::init_at(dir.path().join("test.db"), true);
    app.create();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(0.016);
    let (x, y) = rt.find("canvas-island").expect("canvas");
    let ed = rt.state.editor().expect("editor");
    let pt = ed.to_page([x - ed.viewport[0], y - ed.viewport[1]]);
    rt.drop_files(vec![image], Some((x, y)));
    rt.frame(0.016);
    rt.state.with_editor(|ed, db| {
        assert_eq!(ed.assets.len(), 1, "{:?}", ed.status);
        let id = ed.selected.clone().expect("placed layer");
        let node = ed.doc.element(&id).expect("image");
        assert_eq!(node.tag, "img");
        assert_eq!(node.attributes["src"], ed.assets[0].src());
        let [left, top, w, h] = ed.layout.boxes[ed.layout.by_node[&id]].rect;
        assert!(
            (left + w / 2. - pt[0]).abs() <= 1. && (top + h / 2. - pt[1]).abs() <= 1.,
            "image {left},{top} {w}×{h}, pointer {pt:?}, view {:?}, style {:?}",
            ed.viewport,
            node.styles
        );
        assert_eq!((w, h), (80., 40.));
        ed.undo(db);
        assert!(ed.doc.roots.is_empty());
        assert!(db.asset_bytes(&ed.assets[0].id).expect("read asset").is_some());
    });
}

#[test]
fn export_format_webp_is_an_image_with_webp_extension() {
    use crate::editor::ExportFormat;
    assert_eq!(ExportFormat::Webp.ext(), "webp");
    assert!(ExportFormat::Webp.is_image());
    let formats: Vec<_> = ExportFormat::ALL.iter().map(|f| f.ext()).collect();
    assert_eq!(formats.iter().position(|&e| e == "jpg"), Some(1));
    assert_eq!(formats.iter().position(|&e| e == "webp"), Some(2));
    assert!(ExportFormat::ALL.contains(&ExportFormat::Webp));
}

#[test]
fn export_format_effect_ui_exports_ts_and_pasting_effect_ui_creates_component() {
    use crate::editor::ExportFormat;
    assert_eq!(ExportFormat::EffectUi.ext(), "ts");
    assert_eq!(ExportFormat::EffectUi.label(), "Effect UI");
    assert!(!ExportFormat::EffectUi.is_image());
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        ed.export_format = ExportFormat::EffectUi;
        ed.export_selection = false;
        let (bytes, name) = ed.export_file(db).expect("effect ui export");
        assert_eq!(name, "untitled.ts");
        let code = String::from_utf8(bytes).expect("utf8");
        assert!(code.contains("Html.component("), "{code}");
        assert!(code.contains("export default"), "{code}");
    });
}

#[test]
fn export_file_webp_writes_a_riff_webp_when_gpu_is_available() {
    use crate::editor::ExportFormat;
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        ed.export_format = ExportFormat::Webp;
        ed.export_selection = false;
        ed.export_scale = 1.0;
        match ed.export_file(db) {
            Ok((bytes, name)) => {
                assert_eq!(name, "untitled.webp");
                assert!(bytes.starts_with(b"RIFF"), "expected RIFF header");
                assert_eq!(&bytes[8..12], b"WEBP");
            }
            Err(err) if err.contains("GPU") || err.contains("adapter") || err.contains("Vulkan") || err.contains("wgpu") => {
                if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() {
                    eprintln!("skipping: no GPU ({err})");
                } else {
                    panic!("webp export: {err}");
                }
            }
            Err(err) => panic!("webp export: {err}"),
        }
    });
}

#[test]
fn dragging_a_layer_snaps_it_to_a_sibling_and_command_moves_it_freely() {
    use rune::{Mods, PhysicalInput};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [60., 40., 100., 80.]);
        ed.add_rect(db, [300., 260., 120., 60.]);
        ed.fitted = true;
        ed.set_camera([60., 60.], 1.);
        ed.select(None);
    });
    let ids = app.editor().expect("editor").doc.roots.clone();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.hooks.on_mods = Some(crate::on_modifiers);
    rt.frame(0.);
    rt.frame(0.001);
    let rect = |rt: &rune::Runtime<App>| {
        let ed = rt.state.editor().expect("editor");
        ed.layout.boxes[ed.layout.by_node[&ids[1]]].rect
    };
    // Presses the second rectangle and drags it, returning whether a guide is showing.
    let drag = |rt: &mut rune::Runtime<App>, by: [f32; 2], mods: Mods, at: f64| {
        let [x, y, w, h] = rect(rt);
        let ed = rt.state.editor().expect("editor");
        let from = [ed.viewport[0] + ed.pan[0] + x + w / 2., ed.viewport[1] + ed.pan[1] + y + h / 2.];
        rt.pointer_move(from[0], from[1]);
        rt.pointer_down(from[0], from[1]);
        rt.physical_input(PhysicalInput::Modifiers(mods));
        rt.pointer_move(from[0] + by[0], from[1] + by[1]);
        rt.frame(at);
        let guided = rt.find("snap-guide/0").is_some();
        if guided {
            // ⌘ pressed with the pointer still lets go of the guide, and releasing it catches again.
            let command = Mods { cmd: true, ..Mods::default() };
            for (held, showing) in [(command, false), (mods, true)] {
                rt.physical_input(PhysicalInput::Modifiers(held));
                rt.frame(at + 0.1);
                assert_eq!(rt.find("snap-guide/0").is_some(), showing, "{held:?}");
            }
        }
        rt.pointer_up(from[0] + by[0], from[1] + by[1]);
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
        rt.frame(at + 0.5);
        assert!(rt.find("snap-guide/0").is_none(), "guides leave with the drag");
        guided
    };
    // 4 points short of the first rectangle's left edge.
    assert!(drag(&mut rt, [-236., 0.], Mods::default(), 1.));
    assert_eq!(rect(&rt), [60., 260., 120., 60.]);
    // With ⌘ held it stays where it is put.
    assert!(!drag(&mut rt, [4., 0.], Mods { cmd: true, ..Mods::default() }, 3.));
    assert_eq!(rect(&rt), [64., 260., 120., 60.]);
    // A click that barely travels does not jump back onto the edge.
    assert!(!drag(&mut rt, [1., 0.], Mods::default(), 5.));
    assert_eq!(rect(&rt), [65., 260., 120., 60.]);
}

#[test]
fn a_layer_snapped_to_an_odd_centre_stays_where_the_preview_showed_it() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [100., 40., 100., 80.]);
        // An odd width puts its centre half a point off the sibling's.
        ed.add_rect(db, [300., 260., 51., 60.]);
        ed.fitted = true;
        ed.set_camera([60., 60.], 1.);
        ed.select(None);
    });
    let ids = app.editor().expect("editor").doc.roots.clone();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.frame(0.);
    rt.frame(0.001);
    let ed = rt.state.editor().expect("editor");
    let from = [ed.viewport[0] + ed.pan[0] + 325., ed.viewport[1] + ed.pan[1] + 290.];
    rt.pointer_move(from[0], from[1]);
    rt.pointer_down(from[0], from[1]);
    // Its centre stops 2 points short of the sibling's.
    rt.pointer_move(from[0] - 177., from[1]);
    rt.frame(1.);
    let ed = rt.state.editor().expect("editor");
    let crate::editor::Gesture::Moving { moved, .. } = &ed.gesture else { panic!("moving") };
    let shown = 300. + moved[0];
    rt.pointer_up(from[0] - 177., from[1]);
    rt.frame(1.5);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.layout.boxes[ed.layout.by_node[&ids[1]]].rect[0], shown);
}

#[test]
fn stale_undo_keeps_stacked_move_whose_temporary_cycle_breaks_on_retry() {
    use sheet_model::{ElementNode, Namespace, Node, Operation, Transaction};
    let dir = tempfile::tempdir().expect("sandbox");
    let mut app = App::init_at(dir.path().join("test.db"), true);
    app.create();
    app.with_editor(|ed, db| {
        let el = |id: &str, parent: Option<&str>| Operation::NodeInsert {
            node: Node::Element(ElementNode {
                id: id.into(), parent_id: parent.map(str::to_owned), order: 1.0,
                namespace: Namespace::Html, tag: "div".into(), attributes: Default::default(), styles: Default::default(),
            }),
        };
        let mv = |id: &str, parent: &str| Operation::NodeMove { id: id.into(), parent_id: Some(parent.into()), order: 1.0 };
        ed.transact(db, Transaction::new("Setup", vec![el("home", None), el("away", None), el("card", Some("home")), el("box", None)]));
        ed.transact(db, Transaction::new("Move card", vec![mv("card", "away")]));
        ed.transact(db, Transaction::new("Move box", vec![mv("box", "card")]));
        // Another client moves `home` inside `box` while the editor has not reloaded yet.
        let design = ed.design.id.clone();
        let rev = ed.design.revision;
        let ext = Transaction::new("External move", vec![mv("home", "box")]);
        assert!(matches!(db.apply(&design, rev, &ext, "agent"), Ok(sheet_db::Applied::Applied { .. })));

        // Press Undo directly (stale revision triggers reload inside commit): `box` moves back
        // to root, breaking the temporary cycle, so the second Undo still returns `card` to `home`.
        ed.undo(db);
        assert_eq!(ed.doc.nodes["box"].parent_id(), None, "first undo should move box back to root: {:?}", ed.status);
        ed.undo(db);
        assert_eq!(ed.doc.nodes["card"].parent_id(), Some("home"), "second undo should return card to home: {:?}", ed.status);
    });
}

#[test]
fn export_starts_with_the_selected_layer_and_its_name() {
    use crate::editor::ExportFormat;
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        ed.export_format = ExportFormat::Html;
        let id = ed.doc.roots[0].clone();
        ed.select(Some(id.clone()));
        let layer = ed.layer_file_base(&id);
        assert_eq!(ed.export_file(db).expect("selection").1, format!("{layer}.html"));
        ed.export_format = ExportFormat::Json;
        assert_eq!(ed.export_file(db).expect("document").1, "untitled.json");
        ed.export_format = ExportFormat::Html;
        ed.export_selection = false;
        assert_eq!(ed.export_file(db).expect("page").1, "untitled.html");
        ed.export_selection = true;
        ed.select(None);
        assert_eq!(ed.export_file(db).expect("no selection").1, "untitled.html");
    });
}
