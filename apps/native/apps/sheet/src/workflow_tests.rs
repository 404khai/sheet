//! Exercise the same laid-out controls and pointer targets as the native editor.
use crate::{App, editor::Tool};

#[test]
fn navigation_does_not_leave_a_poll_timer_for_each_input_frame() {
    const POLL_INTERVAL: f64 = 0.4;

    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.headless = false;
    let mut rt = rune::Runtime::new(app, |_, _| rune::el(), (800., 600.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    let due = rt.wake_deadline().expect("store timer");
    assert_eq!(due, rt.clock() + POLL_INTERVAL);
    for _ in 0..19 {
        rt.frame(0.02);
        assert_eq!(rt.wake_deadline(), Some(due), "input must not postpone the check");
    }

    // Rune can poll partway through a headless frame. End this frame exactly at the wake.
    rt.frame(due - rt.clock());
    let next = rt.clock() + POLL_INTERVAL;
    assert_eq!(rt.state.store_poll_at, next, "the due store poll must run");
    assert_eq!(rt.wake_deadline(), Some(next), "an input frame left a trailing timer");
}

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

#[cfg(any(target_os = "macos", target_os = "linux"))]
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

#[cfg(any(target_os = "macos", target_os = "linux"))]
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
fn live_canvas_detects_interactions_on_the_current_page_without_a_selection() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(!ed.has_playable_frames());
        ed.add_frame(db, 900., 500., "Static");
        assert!(ed.paste_html(db, "<style>.other:hover{opacity:.5}</style><input disabled><div inert><input></div>"));
        ed.select(None);
        assert!(!ed.has_playable_frames());
        ed.add_frame(db, 900., 500., "Interactive");
        assert!(ed.paste_html(db, "<div class='other' style='height:80px'>Hover</div>"));
        ed.select(None);
        assert!(ed.has_playable_frames());
        assert!(ed.play_frame().is_none(), "page eligibility must not invent a selection");
        ed.add_page(db);
        assert!(!ed.has_playable_frames(), "the previous page's frames are not visible");
        ed.add_frame(db, 900., 500., "Settings");
        assert!(ed.paste_html(db, "<input type='checkbox'>"));
        ed.select(None);
        assert!(ed.has_playable_frames());
        ed.undo(db);
        assert!(!ed.has_playable_frames(), "removing the only control invalidates eligibility");
        ed.switch_page(None);
        assert!(ed.has_playable_frames());
    });
}

#[test]
fn live_canvas_uses_the_named_page_and_isolates_only_the_maximized_frame() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut frames = Vec::new();
    let mut button = String::new();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        for name in ["Morning", "Evening"] {
            ed.add_frame(db, 400., 280., name);
            let frame = ed.selected.clone().expect("frame");
            assert!(ed.paste_html(db, "<style>.sample:hover{opacity:.55}</style>
                <button class='sample' aria-pressed='false' data-state='off'
                    style='position:absolute;top:80px;left:40px;width:144px;height:40px'>Alerts</button>"));
            button = ed.index.children(&frame)[0].clone();
            frames.push(frame);
        }
        ed.select(None);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1540., 960.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    rt.click("canvas/mode/live");
    rt.click(&format!("frame-label/{}", frames[1]));
    let ed = rt.state.editor().expect("editor");
    let camera = ed.editing_camera();
    let [x, y, w, h] = ed.displayed_rect(&button).expect("button");
    rt.pointer_move(ed.viewport[0] + ed.pan[0] + (x + w / 2.) * ed.zoom,
        ed.viewport[1] + ed.pan[1] + (y + h / 2.) * ed.zoom);
    rt.frame(0.016);
    let play = rt.state.editor().unwrap().prototype.as_ref().unwrap();
    let (_, styled, _) = play.render.as_ref().unwrap();
    assert_eq!(styled.nodes[styled.by_id[&button]].style.opacity, 0.55);
    for key in [rune::Key::Tab, rune::Key::Enter] {
        rt.key(rune::KeyEvent { key, mods: Default::default() });
        rt.frame(0.016);
    }
    let play = rt.state.editor().unwrap().prototype.as_ref().unwrap();
    let (doc, ..) = play.render.as_ref().unwrap();
    assert_eq!(doc.element(&button).unwrap().attributes["aria-pressed"], "true");
    let mounted = |rt: &rune::Runtime<App>, i: usize| rt.find(&format!("root/{}", frames[i])).is_some();
    assert!(mounted(&rt, 0) && mounted(&rt, 1));
    rt.click("canvas/maximize");
    rt.frame(0.4);
    assert!(!mounted(&rt, 0) && mounted(&rt, 1));
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() });
    rt.frame(0.4);
    assert!(mounted(&rt, 0) && mounted(&rt, 1));
    assert_eq!(rt.state.editor().unwrap().editing_camera(), camera);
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
    assert!(rt.find("canvas/maximize").is_none());
    for id in [&ids[1], &ids[2], &"removed".to_owned()] {
        rt.update(|s, _| s.editor_mut().expect("editor").select(Some(id.clone())));
        rt.frame(0.016);
        assert!(rt.find("canvas/maximize").is_none());
        rt.update(|s, tx| s.toggle_play(tx));
        assert!(rt.state.editor().expect("editor").prototype.is_none());
    }
    rt.update(|s, _| s.editor_mut().expect("editor").select(Some(ids[0].clone())));
    rt.frame(0.016);
    assert!(rt.find("canvas/maximize").is_some());
    rt.update(|s, _| s.editor_mut().expect("editor").select_pointer(ids[1].clone(), true));
    rt.frame(0.016);
    assert!(rt.find("canvas/maximize").is_none());
    rt.update(|s, _| s.editor_mut().expect("editor").select_pointer(ids[1].clone(), true));
    rt.frame(0.016);
    rt.click("canvas/maximize");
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
    rt.click("prototype/stop");
    let ed = rt.state.editor().expect("editor");
    assert!(ed.prototype.is_none());
    assert_eq!(ed.selected.as_ref(), Some(&ids[0]));
    rt.frame(0.3); // The frame controls return when the camera lands.
    rt.click("canvas/maximize");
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
fn phone_play_matches_browser_dimensions_for_fractional_and_oversized_frames() {
    use sheet_model::frames::IPHONE_18_PRO;
    use sheet_model::interactions::PreviewDevice;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_preset_frame(db, IPHONE_18_PRO, true);
        let id = ed.selected.clone().expect("phone");
        for width in ["393.5px", "2400px"] {
            ed.set_style(db, "width", Some(width.into()));
            let browser = PreviewDevice::Phone.viewport(ed.doc.element(&id));
            ed.start_prototype(id.clone(), 0.);
            let [_, _, w, h] = ed.displayed_rect(&id).expect("playing frame");
            assert_eq!((w, h), browser, "{width}");
            ed.stop_prototype();
            assert_eq!(ed.doc.element(&id).unwrap().styles["width"], width);
        }
    });
}

#[test]
fn phone_inspector_edits_are_undoable_and_play_keeps_pixel_dimensions() {
    use sheet_model::frames::{PIXEL_11, status};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| ed.add_preset_frame(db, PIXEL_11, true));
    let mut rt = rune::Runtime::new(app, crate::view, (1280., 960.), rune::Env::default());
    rt.frame(0.);
    rt.settle_all();
    let id = rt.state.editor().expect("editor").selected.clone().unwrap();
    assert!(rt.find("selection/status-bar").is_some());
    rt.click("status/tone/light");
    rt.frame(0.016);
    rt.click("status/wifi");
    rt.frame(0.032);
    rt.update(|app, _| app.with_editor(|ed, db| {
        let attr = |ed: &crate::editor::Editor, key: &str| ed.doc.element(&id).unwrap().attributes.get(key).cloned();
        assert_eq!(attr(ed, status::TONE).as_deref(), Some("light"));
        assert_eq!(attr(ed, status::WIFI).as_deref(), Some("off"));
        let revision = ed.revision();
        for (key, value) in [(status::TIME, "30:01"), (status::TIME, "12:04"), (status::BATTERY, "68%")] {
            ed.quick.iter_mut().find(|f| f.name == key).unwrap().edit = rune::TextEdit::new(value);
            ed.commit_quick(db, key);
        }
        assert_eq!(ed.revision(), revision + 2);
        assert_eq!(attr(ed, status::TIME).as_deref(), Some("12:04"));
        assert_eq!(attr(ed, status::BATTERY).as_deref(), Some("68"));
        ed.undo(db);
        assert_eq!(attr(ed, status::BATTERY), None);
        ed.redo(db);
        assert_eq!(attr(ed, status::BATTERY).as_deref(), Some("68"));
        ed.start_prototype(id.clone(), 0.);
        let [_, _, w, h] = ed.displayed_rect(&id).unwrap();
        assert_eq!((w, h), (412., 924.));
        ed.stop_prototype();
        ed.add_frame(db, 800., 600., "Regular");
        assert_ne!(ed.selected.as_deref(), Some(id.as_str()));
    }));
    rt.frame(0.048);
    rt.settle_all();
    assert!(rt.find("selection/status-bar").is_none());
}

#[test]
fn phone_status_controls_leave_the_pixel_tablet_safe_area_alone() {
    use sheet_model::frames::status;
    let mut rt = frame_picker_runtime((1280., 960.));
    rt.update(|app, _| app.with_editor(|ed, db| {
        let tablet = sheet_model::frames::find_preset("Google Pixel Tablet").expect("tablet");
        ed.add_preset_frame(db, tablet, true);
        let before = ed.revision();
        ed.edit_status_bar(db, status::TIME, "12:04");
        assert_eq!(ed.revision(), before);
    }));
    rt.frame(0.064);
    rt.settle_all();
    assert!(rt.find("device-safe-area-info").is_some());
    assert!(rt.find("selection/status-bar").is_none());
    assert!(rt.find("device-status-bar").is_none());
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
        assert_eq!(rt.find("canvas/maximize").is_some(), playable, "{selector} {attrs}");
        if !playable { continue; }
        rt.click("canvas/maximize");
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
    rt.click("canvas/maximize");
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
    rt.click("canvas/maximize");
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
            assert!(prompt.contains(&format!("“{}”", sheet_server::MCP_SERVER_NAME)));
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
    rt.click("components/open");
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
    rt.click("left-tabs/layers");
    rt.frame(0.016);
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
fn design_links_jump_to_pages_and_nodes_and_warn_when_missing() {
    let app = App::init_at(":memory:".into(), true);
    let db = app.db.as_ref().expect("db");
    let design = db.create("Multi-page").expect("design");
    let (summary, _doc) = db.current_design(&design.id).expect("load");
    let page_two = sheet_model::frames::page_node(sheet_model::frames::PageSpec {
        name: "Second",
        order: 1.0,
        width: 1440.0,
        height: 900.0,
        background: None,
        open: true,
    });
    let page_two_id = page_two.id().to_owned();
    let frame = sheet_model::frames::frame_node(sheet_model::frames::FrameSpec {
        parent: Some(page_two_id.clone()),
        order: 0.0,
        name: "Hero",
        width: 1200.0,
        height: 800.0,
        left: 0.0,
        top: 0.0,
    });
    let frame_id = frame.id().to_owned();
    let hidden = sheet_model::Node::Element(sheet_model::ElementNode {
        id: "hidden_layer".into(),
        parent_id: Some(page_two_id.clone()),
        order: 1.0,
        namespace: sheet_model::Namespace::Html,
        tag: "div".into(),
        attributes: Default::default(),
        styles: std::iter::once(("display".into(), "none".to_owned())).collect(),
    });
    let tx_doc = sheet_model::Transaction::new("test", vec![
        sheet_model::Operation::NodeInsert { node: page_two },
        sheet_model::Operation::NodeInsert { node: frame },
        sheet_model::Operation::NodeInsert { node: hidden },
    ]);
    db.apply(&design.id, summary.revision, &tx_doc, "test").expect("apply");

    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    rt.update(|app, tx| {
        let prefix = sheet_server::DESIGN_URL_PREFIX;

        // Jump straight to a node on page 2 (even without ?page=).
        app.open_design_link(&format!("{prefix}{}?node={frame_id}", design.id), tx);
        let ed = app.editor().expect("open");
        assert_eq!(ed.page.as_deref(), Some(page_two_id.as_str()));
        assert_eq!(ed.selected.as_deref(), Some(frame_id.as_str()));
        assert!(ed.status.is_none(), "{:?}", ed.status);

        // Jump back to Page 1 on an already-open tab.
        app.open_design_link(&format!("{prefix}{}?page=1", design.id), tx);
        let ed = app.editor().expect("open");
        assert_eq!(ed.page, None);

        // ?page=<pageId> switches to that page; ?frame=<id> aliases ?node=<id>.
        app.open_design_link(&format!("{prefix}{}?page={page_two_id}", design.id), tx);
        assert_eq!(app.editor().expect("open").page.as_deref(), Some(page_two_id.as_str()));

        app.open_design_link(&format!("{prefix}{}?page=1&frame={frame_id}", design.id), tx);
        let ed = app.editor().expect("open");
        assert_eq!(ed.page.as_deref(), Some(page_two_id.as_str()));
        assert_eq!(ed.selected.as_deref(), Some(frame_id.as_str()));

        // Missing node/page keeps the design open and reports a status message.
        app.open_design_link(&format!("{prefix}{}?node=missing_layer", design.id), tx);
        assert!(app.editor().expect("open").status.as_deref().is_some_and(|s| s.contains("layer")));

        // A subsequent successful link clears the earlier warning on the open editor.
        app.open_design_link(&format!("{prefix}{}?node={frame_id}", design.id), tx);
        let ed = app.editor().expect("open");
        assert!(ed.status.is_none(), "expected cleared status, got {:?}", ed.status);
        assert_eq!(ed.selected.as_deref(), Some(frame_id.as_str()));

        // Undrawable (display: none) layer warns instead of selecting, preserving explicit page fallback.
        app.open_design_link(&format!("{prefix}{}?page=1&node=hidden_layer", design.id), tx);
        let ed = app.editor().expect("open");
        assert_eq!(ed.page, None);
        assert_ne!(ed.selected.as_deref(), Some("hidden_layer"));
        assert!(ed.status.as_deref().is_some_and(|s| s.contains("not drawn")), "{:?}", ed.status);

        // Missing page warns.
        app.open_design_link(&format!("{prefix}{}?page=missing_page", design.id), tx);
        assert!(app.editor().expect("open").status.as_deref().is_some_and(|s| s.contains("page")));

        // Deferred zoom on a page with a deliberately different saved camera:
        // fit_or_restore must apply the target camera, not restore the saved one.
        let ed = app.editor_mut().expect("open");
        ed.switch_page(Some(page_two_id.clone()));
        ed.set_camera([123.0, -45.0], 2.5);
        ed.fitted = true;
        ed.switch_page(None);
        ed.viewport = [0.0, 0.0, 0.0, 0.0];
        assert!(ed.focus_target(None, Some(&frame_id)).is_none());
        assert_eq!(ed.selected.as_deref(), Some(frame_id.as_str()));
        assert!(!ed.fitted);
        let viewport = [0.0, 0.0, 960.0, 620.0];
        ed.viewport = viewport;
        let rect = ed.displayed_rect(&frame_id).expect("frame rect");
        let limit = ed.zoom_limit_at([rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5]).min(4.);
        let (expected_pan, expected_zoom) =
            crate::editor::camera_fitting_rect(viewport, rect, limit, [96.0, 152.0]).expect("target camera");
        assert_ne!(expected_zoom, 2.5);
        ed.fit_or_restore();
        assert!(ed.fitted);
        assert!((ed.zoom - expected_zoom).abs() < 1e-4, "zoom {} != {}", ed.zoom, expected_zoom);
        assert!((ed.pan[0] - expected_pan[0]).abs() < 1e-3, "pan.x {} != {}", ed.pan[0], expected_pan[0]);
        assert!((ed.pan[1] - expected_pan[1]).abs() < 1e-3, "pan.y {} != {}", ed.pan[1], expected_pan[1]);
    });
}

#[test]
fn design_links_handle_text_zero_size_multiselection_and_deferred_unsaved_page() {
    let app = App::init_at(":memory:".into(), true);
    let db = app.db.as_ref().expect("db");
    let design = db.create("Deep Link Edge Cases").expect("design");
    let (summary, _doc) = db.current_design(&design.id).expect("load");

    // Page 1: two sibling frames (for multi-selection rollback) + a hidden layer on Page 1.
    let sib_a = sheet_model::frames::frame_node(sheet_model::frames::FrameSpec {
        parent: None, order: 0.0, name: "SibA", width: 200.0, height: 150.0, left: 0.0, top: 0.0,
    });
    let sib_a_id = sib_a.id().to_owned();
    let sib_b = sheet_model::frames::frame_node(sheet_model::frames::FrameSpec {
        parent: None, order: 1.0, name: "SibB", width: 200.0, height: 150.0, left: 260.0, top: 0.0,
    });
    let sib_b_id = sib_b.id().to_owned();
    let hidden_p1 = sheet_model::Node::Element(sheet_model::ElementNode {
        id: "hidden_p1".into(),
        parent_id: None,
        order: 2.0,
        namespace: sheet_model::Namespace::Html,
        tag: "div".into(),
        attributes: Default::default(),
        styles: std::iter::once(("display".into(), "none".to_owned())).collect(),
    });

    // Page 2 (never visited before): two far-apart frames (so page-fit != target-fit),
    // a visible text child, a hidden text child, a zero-height frame, and a display:none layer.
    let page_two = sheet_model::frames::page_node(sheet_model::frames::PageSpec {
        name: "Unsaved", order: 1.0, width: 1440.0, height: 900.0, background: None, open: true,
    });
    let page_two_id = page_two.id().to_owned();
    let target_frame = sheet_model::frames::frame_node(sheet_model::frames::FrameSpec {
        parent: Some(page_two_id.clone()), order: 0.0, name: "Target", width: 300.0, height: 200.0, left: 0.0, top: 0.0,
    });
    let target_frame_id = target_frame.id().to_owned();
    let far_frame = sheet_model::frames::frame_node(sheet_model::frames::FrameSpec {
        parent: Some(page_two_id.clone()), order: 1.0, name: "Far", width: 300.0, height: 200.0, left: 4000.0, top: 2000.0,
    });
    let visible_text = sheet_model::Node::Text(sheet_model::TextNode {
        id: "title_text".into(),
        parent_id: Some(target_frame_id.clone()),
        order: 0.0,
        text: "Hello".into(),
    });
    let hidden_text = sheet_model::Node::Text(sheet_model::TextNode {
        id: "hidden_text".into(),
        parent_id: Some(target_frame_id.clone()),
        order: 1.0,
        text: "Secret".into(),
    });
    let zero_height = sheet_model::frames::frame_node(sheet_model::frames::FrameSpec {
        parent: Some(page_two_id.clone()), order: 2.0, name: "ZeroH", width: 240.0, height: 0.0, left: 600.0, top: 100.0,
    });
    let zero_height_id = zero_height.id().to_owned();
    let hidden_p2 = sheet_model::Node::Element(sheet_model::ElementNode {
        id: "hidden_p2".into(),
        parent_id: Some(page_two_id.clone()),
        order: 3.0,
        namespace: sheet_model::Namespace::Html,
        tag: "div".into(),
        attributes: Default::default(),
        styles: std::iter::once(("display".into(), "none".to_owned())).collect(),
    });

    let tx_doc = sheet_model::Transaction::new("test", vec![
        sheet_model::Operation::NodeInsert { node: sib_a },
        sheet_model::Operation::NodeInsert { node: sib_b },
        sheet_model::Operation::NodeInsert { node: hidden_p1 },
        sheet_model::Operation::NodeInsert { node: page_two },
        sheet_model::Operation::NodeInsert { node: target_frame },
        sheet_model::Operation::NodeInsert { node: far_frame },
        sheet_model::Operation::NodeInsert { node: visible_text },
        sheet_model::Operation::NodeInsert { node: hidden_text },
        sheet_model::Operation::LayerSetState {
            id: "hidden_text".into(),
            state: sheet_model::LayerState { hidden: true, locked: false },
        },
        sheet_model::Operation::NodeInsert { node: zero_height },
        sheet_model::Operation::NodeInsert { node: hidden_p2 },
    ]);
    db.apply(&design.id, summary.revision, &tx_doc, "test").expect("apply");

    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    rt.update(|app, tx| {
        let prefix = sheet_server::DESIGN_URL_PREFIX;
        app.open(&design.id);

        // 1. Multi-selection rollback: rejecting an undrawn target (same page & cross page) keeps all selected siblings.
        let ed = app.editor_mut().expect("open");
        ed.select_page_layers();
        let expected_additional = vec![sib_b_id.clone(), "hidden_p1".to_owned()];
        assert_eq!(ed.selected.as_deref(), Some(sib_a_id.as_str()));
        assert_eq!(ed.additional_selection, expected_additional);
        assert!(!ed.common_styles.is_empty());

        let warn_same = ed.focus_target(None, Some("hidden_p1"));
        assert!(warn_same.as_deref().is_some_and(|s| s.contains("not drawn")));
        assert_eq!(ed.selected.as_deref(), Some(sib_a_id.as_str()));
        assert_eq!(ed.additional_selection, expected_additional);
        assert!(!ed.common_styles.is_empty());

        let warn_cross = ed.focus_target(None, Some("hidden_p2"));
        assert!(warn_cross.as_deref().is_some_and(|s| s.contains("not drawn")));
        assert_eq!(ed.page, None);
        assert_eq!(ed.selected.as_deref(), Some(sib_a_id.as_str()));
        assert_eq!(ed.additional_selection, expected_additional);
        assert!(!ed.common_styles.is_empty());

        // 2. Deferred zoom on an unsaved page distinguishes target fit from page fit.
        ed.viewport = [0.0, 0.0, 0.0, 0.0];
        assert!(ed.focus_target(None, Some(&target_frame_id)).is_none());
        assert_eq!(ed.page.as_deref(), Some(page_two_id.as_str()));
        assert_eq!(ed.selected.as_deref(), Some(target_frame_id.as_str()));
        assert!(!ed.fitted);
        let viewport = [0.0, 0.0, 960.0, 620.0];
        ed.viewport = viewport;
        let rect = ed.displayed_rect(&target_frame_id).expect("target rect");
        let limit = ed.zoom_limit_at([rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5]).min(4.);
        let (expected_pan, expected_zoom) =
            crate::editor::camera_fitting_rect(viewport, rect, limit, [96.0, 152.0]).expect("target camera");
        ed.fit_or_restore();
        assert!(ed.fitted);
        assert!((ed.zoom - expected_zoom).abs() < 1e-4, "zoom {} != {}", ed.zoom, expected_zoom);
        assert!((ed.pan[0] - expected_pan[0]).abs() < 1e-3, "pan.x {} != {}", ed.pan[0], expected_pan[0]);
        assert!((ed.pan[1] - expected_pan[1]).abs() < 1e-3, "pan.y {} != {}", ed.pan[1], expected_pan[1]);

        // 3. Visible text node focuses via its parent's rectangle; hidden text node warns "not drawn".
        ed.switch_page(None);
        assert!(ed.focus_target(None, Some("title_text")).is_none());
        assert_eq!(ed.page.as_deref(), Some(page_two_id.as_str()));
        assert_eq!(ed.selected.as_deref(), Some("title_text"));
        assert!((ed.zoom - expected_zoom).abs() < 1e-4);

        let warn_text = ed.focus_target(None, Some("hidden_text"));
        assert!(warn_text.as_deref().is_some_and(|s| s.contains("not drawn")));
        assert_eq!(ed.selected.as_deref(), Some("title_text"));

        // 4. Zero-height target zooms in both immediate and deferred paths.
        ed.set_camera([0.0, 0.0], 0.25);
        assert!(ed.focus_target(None, Some(&zero_height_id)).is_none());
        assert_eq!(ed.selected.as_deref(), Some(zero_height_id.as_str()));
        let zrect = ed.displayed_rect(&zero_height_id).expect("zero-height rect");
        let norm = [zrect[0], zrect[1], zrect[2].max(1.0), zrect[3].max(1.0)];
        let zlimit = ed.zoom_limit_at([norm[0] + norm[2] * 0.5, norm[1] + norm[3] * 0.5]).min(4.);
        let (zpan, zzoom) =
            crate::editor::camera_fitting_rect(viewport, norm, zlimit, [96.0, 152.0]).expect("zero-height camera");
        assert!((ed.zoom - zzoom).abs() < 1e-4, "immediate zero-height zoom {} != {}", ed.zoom, zzoom);
        assert!((ed.pan[0] - zpan[0]).abs() < 1e-3);
        assert!((ed.pan[1] - zpan[1]).abs() < 1e-3);

        ed.viewport = [0.0, 0.0, 0.0, 0.0];
        ed.set_camera([0.0, 0.0], 0.25);
        assert!(ed.focus_target(None, Some(&zero_height_id)).is_none());
        ed.viewport = viewport;
        ed.fit_or_restore();
        assert!(ed.fitted);
        assert!((ed.zoom - zzoom).abs() < 1e-4, "deferred zero-height zoom {} != {}", ed.zoom, zzoom);
        assert!((ed.pan[0] - zpan[0]).abs() < 1e-3);
        assert!((ed.pan[1] - zpan[1]).abs() < 1e-3);

        // 5. Focusing a same-page sibling while full-screen Play is active stops Play and selects the target.
        ed.switch_page(None);
        ed.start_prototype(sib_a_id.clone(), 0.0);
        assert!(ed.prototype.is_some());
        assert!(ed.focus_target(None, Some(&sib_b_id)).is_none());
        assert!(ed.prototype.is_none());
        assert_eq!(ed.selected.as_deref(), Some(sib_b_id.as_str()));

        // 6. Stale notice on a background tab is cleared by a subsequent successful link to that tab.
        let other = app.db.as_ref().expect("db").create("Other").expect("other");
        app.open_design_link(&format!("{prefix}{}?node=missing_layer", design.id), tx);
        assert!(app.editor().expect("open").status.is_some());
        app.open(&other.id);
        assert_eq!(app.editor().expect("other").design.id, other.id);
        app.open_design_link(&format!("{prefix}{}?node={target_frame_id}", design.id), tx);
        let ed = app.editor().expect("reopened");
        assert_eq!(ed.design.id, design.id);
        assert!(ed.status.is_none(), "expected stale background warning cleared, got {:?}", ed.status);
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

/// An editor with " Hello" typed after "Members only" and the text field still open.
fn typing_in_a_saved_design(path: &std::path::Path) -> (rune::Runtime<App>, String) {
    let mut app = App::init_at(path.into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.drop_text(db, [80., 80.], "Members only");
        let id = ed.selected.clone().expect("text layer");
        assert!(ed.begin_canvas_text(&id));
    });
    let id = app.editor().expect("editor").design.id.clone();
    let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("canvas-text", false));
    rt.frame(0.016);
    for key in [rune::Key::End, rune::Key::Text(" Hello".into())] {
        rt.key(rune::KeyEvent { key, mods: rune::Mods::default() });
        rt.frame(0.016);
    }
    assert_eq!(rt.state.editor().expect("editor").canvas_text.as_ref().expect("editing").edit.text, "Members only Hello");
    (rt, id)
}

fn saved_html(app: &App, id: &str) -> String {
    app.db.as_ref().expect("db").get(id).expect("design").document.portable_html()
}

#[test]
fn closing_a_tab_saves_the_text_still_being_typed() {
    let dir = tempfile::tempdir().expect("library");
    let (mut rt, id) = typing_in_a_saved_design(&dir.path().join("sheet.db"));
    rt.key(rune::KeyEvent { key: rune::Key::Command('w'), mods: rune::Mods { cmd: cfg!(target_os = "macos"), ctrl: !cfg!(target_os = "macos"), ..Default::default() } });
    rt.frame(0.016);
    assert!(rt.state.editor().is_none(), "the tab closed");
    assert!(saved_html(&rt.state, &id).contains("Members only Hello"));
}

#[test]
fn quitting_saves_text_being_typed_in_the_open_and_parked_tabs() {
    let dir = tempfile::tempdir().expect("library");
    for park in [false, true] {
        let (mut rt, id) = typing_in_a_saved_design(&dir.path().join(format!("{park}.db")));
        if park {
            rt.state.create();
            assert!(rt.state.background.iter().any(|ed| ed.design.id == id && ed.canvas_text.is_some()));
        }
        rt.update(crate::save_cameras_on_quit);
        assert!(saved_html(&rt.state, &id).contains("Members only Hello"), "parked: {park}");
        assert!(rt.state.db.as_ref().expect("db").editor_focus().expect("focus").is_none(), "saving must not publish the selection again");
    }
}

#[test]
fn quitting_keeps_text_an_input_method_is_still_composing() {
    let dir = tempfile::tempdir().expect("library");
    let (mut rt, id) = typing_in_a_saved_design(&dir.path().join("sheet.db"));
    rt.ime(rune::Ime::Preedit(" 日本".into(), None, vec![]));
    rt.frame(0.016);
    assert!(rt.state.editor().expect("editor").canvas_text.as_ref().expect("editing").edit.is_composing());
    rt.update(crate::save_cameras_on_quit);
    assert!(saved_html(&rt.state, &id).contains("Members only Hello 日本"));
}

#[test]
fn a_tab_stays_open_when_its_typed_text_cannot_be_saved_but_a_delete_still_closes_it() {
    let dir = tempfile::tempdir().expect("library");
    let (mut rt, id) = typing_in_a_saved_design(&dir.path().join("sheet.db"));
    // The layer's text changes underneath the open field, as an agent's edit would.
    rt.state.with_editor(|ed, db| {
        let text = ed.canvas_text.as_ref().expect("editing").text.clone();
        let patch = sheet_model::Operation::NodePatch { id: text, patch: sheet_model::ops::NodePatch::Text { text: "Agent".into() } };
        ed.transact(db, sheet_model::Transaction::new("Agent", vec![patch]));
    });
    rt.state.create();
    rt.state.close_tab(&id);
    let ed = rt.state.editor().expect("the refused tab is shown");
    assert_eq!(ed.design.id, id);
    assert_eq!(ed.canvas_text.as_ref().expect("still editing").edit.text, "Members only Hello");
    assert!(ed.status.as_deref().is_some_and(|s| s.contains("Text changed elsewhere")), "{:?}", ed.status);
    assert!(saved_html(&rt.state, &id).contains("Agent"));

    // Deleting the design from the library closes the tab all the same.
    rt.update(|app, _| {
        app.close_editor();
        app.with_home(|h, _| h.confirm_delete = Some(crate::home::ConfirmDelete { id: id.clone(), name: "Untitled".into() }));
    });
    rt.frame(0.016);
    rt.click("home/confirm-delete/ok");
    rt.frame(0.016);
    assert!(!rt.state.tab_order.contains(&id));
    assert!(rt.state.background.iter().all(|ed| ed.design.id != id));
    assert!(rt.state.db.as_ref().expect("db").get(&id).is_err(), "the design is gone");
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
        check(&mut rt, ["file/menu", "titlebar/new", "right-tabs/export"]);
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
fn deleting_an_image_asks_first_and_names_the_designs_that_use_it() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create_named("Poster");
    let poster = app.editor().expect("editor").design.id.clone();
    let mut asset = String::new();
    app.with_editor(|ed, db| {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(8, 4).write_to(&mut png, image::ImageFormat::Png).expect("png");
        asset = db.create_asset(None, "photo.png", "image/png", png.get_ref()).expect("asset");
        db.create_asset(None, "spare.png", "image/png", png.get_ref()).expect("unused asset");
        ed.refresh_assets(db);
        let item = ed.assets.iter().find(|a| a.id == asset).expect("listed").clone();
        ed.insert_asset(db, &item);
    });
    app.create_named("Blank");
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    show_layers(&mut rt);
    rt.click("left-tabs/assets");
    rt.frame(0.016);
    let stored = |rt: &rune::Runtime<App>, id: &str| rt.state.db.as_ref().expect("db").asset_bytes(id).expect("read").is_some();

    // Used by another design: named, and kept on Cancel or Escape.
    for cancel in [true, false] {
        rt.click(&format!("asset-delete/{asset}"));
        rt.frame(0.016);
        assert_eq!(rt.state.editor().expect("editor").asset_deletion.as_ref().expect("asked").designs, [(poster.clone(), "Poster".to_owned())]);
        assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("These designs use this image and will lose it. You can’t undo this.")));
        if cancel {
            rt.click("asset-delete/cancel");
        } else {
            rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
        }
        rt.frame(0.016);
        assert!(rt.state.editor().expect("editor").asset_deletion.is_none() && stored(&rt, &asset));
    }

    // An archived design can come back, so it still counts.
    rt.state.close_tab(&poster);
    rt.state.db.as_ref().expect("db").set_archived(&poster, true).expect("archive");
    assert_eq!(rt.state.db.as_ref().expect("db").asset_users(&asset).expect("users"), [(poster.clone(), "Poster".to_owned())]);

    // Nothing uses the other one: still asked, then deleted.
    let spare = rt.state.editor().expect("editor").assets.iter().find(|a| a.name == "spare.png").expect("spare").id.clone();
    rt.click(&format!("asset-delete/{spare}"));
    rt.frame(0.016);
    assert!(rt.state.editor().expect("editor").asset_deletion.as_ref().expect("asked").designs.is_empty() && stored(&rt, &spare));
    rt.click("asset-delete/ok");
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    assert!(ed.asset_deletion.is_none() && ed.status.is_none(), "{:?}", ed.status);
    assert!(ed.assets.iter().all(|a| a.id != spare) && !stored(&rt, &spare) && stored(&rt, &asset));

    // The canvas using a deleted image draws again instead of keeping the picture.
    rt.update(|app, _| app.open(&poster));
    rt.frame(0.016);
    show_layers(&mut rt);
    rt.click("left-tabs/assets");
    rt.frame(0.016);
    let present = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (there, src) = (present.clone(), format!("/api/asset/{asset}"));
    rt.update(|app, _| app.with_editor(|ed, db| {
        let png = db.asset_bytes(&asset).expect("read").expect("image").1;
        ed.images = sheet_render::Images::new(std::sync::Arc::new(move |_| there.load(std::sync::atomic::Ordering::Relaxed).then(|| png.clone())), false);
        ed.relayout();
    }));
    rt.frame(0.016);
    assert!(rt.state.editor().expect("editor").images.get(&src).is_some());
    present.store(false, std::sync::atomic::Ordering::Relaxed);
    assert!(rt.state.editor().expect("editor").images.get(&src).is_some(), "the decoded image is kept while it is used");
    let drawn = rt.state.editor().expect("editor").canvas_gen;
    rt.click(&format!("asset-delete/{asset}"));
    rt.frame(0.016);
    rt.click("asset-delete/ok");
    rt.frame(0.016);
    assert!(rt.state.editor().expect("editor").canvas_gen != drawn && !stored(&rt, &asset));
    assert!(rt.state.editor().expect("editor").images.get(&src).is_none(), "no decoded copy is left");
}

#[test]
fn deleting_an_image_asks_again_when_it_changed_since() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create_named("Poster");
    let poster = app.editor().expect("editor").design.id.clone();
    app.create_named("Poster");
    let twin = app.editor().expect("editor").design.id.clone();
    app.create_named("Blank");
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(8, 4).write_to(&mut png, image::ImageFormat::Png).expect("png");
    app.with_editor(|ed, db| {
        let asset = db.create_asset(Some(&ed.design.id), "photo.png", "image/png", png.get_ref()).expect("asset");
        ed.refresh_assets(db);
        let item = ed.assets[0].clone();
        let stored = || db.asset_bytes(&asset).expect("read").map(|(_, bytes)| bytes);

        // Another design starts using it while the dialog is open.
        ed.ask_delete_asset(db, &item);
        let picture = |design: &str| {
            let plan = db.live_document(design).expect("document").1
                .import_html(&format!("<img src='/api/asset/{asset}'>"), sheet_model::html::Target::Append { parent: None }).expect("import");
            db.apply(design, 0, &sheet_model::Transaction::new("Picture", plan.operations), "user").expect("picture");
        };
        picture(&poster);
        ed.delete_asset(db);
        assert_eq!(ed.asset_deletion.as_ref().expect("asked again").designs, [(poster.clone(), "Poster".to_owned())]);
        assert!(stored().is_some());

        // Its place is taken by another design with the same name.
        let doc = db.live_document(&poster).expect("document").1;
        let clear = doc.roots.iter().map(|id| sheet_model::Operation::NodeDelete { id: id.clone() }).collect();
        db.apply(&poster, 1, &sheet_model::Transaction::new("Clear", clear), "user").expect("clear");
        picture(&twin);
        ed.delete_asset(db);
        assert_eq!(ed.asset_deletion.as_ref().expect("asked again").designs, [(twin.clone(), "Poster".to_owned())]);
        assert!(stored().is_some());

        // Another image takes its place, as project sync can do.
        let info = sheet_db::remote::AssetInfo { id: asset.clone(), name: "photo.png".into(), media_type: "image/png".into(), size: 5 };
        db.delete_asset(&asset).expect("remove");
        db.apply_edit(&ed.design.id, &sheet_db::remote::Edit::AddAsset { asset: info }, &[b"other".to_vec()], "user").expect("replace");
        ed.delete_asset(db);
        assert!(ed.asset_deletion.is_none() && ed.status.is_some());
        assert_eq!(stored().as_deref(), Some(b"other".as_slice()));

        // Nothing changed this time.
        ed.ask_delete_asset(db, &item);
        ed.delete_asset(db);
        assert!(ed.asset_deletion.is_none() && stored().is_none());
    });
}

#[test]
fn deleting_an_image_keeps_text_not_applied_yet() {
    // A layer’s text, then the page’s colour and opacity: all three are saved only on Enter.
    for selected in [true, false] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(8, 4).write_to(&mut png, image::ImageFormat::Png).expect("png");
            let asset = db.create_asset(None, "photo.png", "image/png", png.get_ref()).expect("asset");
            ed.add_frame(db, 400., 300., "Card");
            assert!(ed.paste_html(db, &format!("<div><img src='/api/asset/{asset}'><p>Before</p></div>")));
            let text = ed.doc.nodes.values().find(|n| matches!(n, sheet_model::Node::Text(t) if t.text == "Before")).expect("text").id().to_owned();
            ed.select(selected.then_some(text));
            ed.refresh_assets(db);
            // Slow enough that the layout after the delete has to wait to hear the image is gone.
            ed.images = sheet_render::Images::new(std::sync::Arc::new(|_| { std::thread::sleep(std::time::Duration::from_millis(60)); None }), true);
            ed.images_seen = 0;
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
        rt.poll = Some(crate::poll);
        rt.update(|app, _| app.with_editor(|ed, db| {
            if let Some(edit) = &mut ed.text_edit { edit.text = "Typed".into(); }
            ed.stage_edit.text = "#123456".into();
            ed.stage_alpha_edit.text = "40".into();
            let item = ed.assets[0].clone();
            ed.ask_delete_asset(db, &item);
            ed.delete_asset(db);
        }));
        for _ in 0..200 {
            rt.frame(0.016);
            if rt.state.editor().expect("editor").images_seen > 0 { break; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let ed = rt.state.editor().expect("editor");
        assert!(ed.images_seen > 0 && ed.assets.is_empty());
        assert_eq!(ed.text_edit.as_ref().map(|edit| edit.text.as_str()), selected.then_some("Typed"));
        assert_eq!((ed.stage_edit.text.as_str(), ed.stage_alpha_edit.text.as_str()), ("#123456", "40"));
    }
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
fn dragging_one_or_several_layers_matches_the_gap_live_and_saves_once() {
    use rune::{Mods, PhysicalInput};
    for group in [false, true] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_rect(db, [80., 80., 60., 80.]);
            ed.add_rect(db, [156., 80., 60., 80.]);
            // Stagger the heights so there are no alignment guides to force a redraw.
            ed.add_rect(db, [340., 92., 40., 40.]);
            if group {
                ed.add_rect(db, [400., 92., 40., 40.]);
                // Rounding the held layer's authored left a second time on release
                // would pull the other layer one point off the preview.
                for (i, left) in [(2, "339.6px"), (3, "400.4px")] {
                    ed.patch_styles(db, &ed.doc.roots[i].clone(), [("left".into(), Some(left.into()))].into(), "Place");
                }
                ed.select_pointer(ed.doc.roots[2].clone(), true);
            }
            ed.fitted = true;
            ed.set_camera([60., 60.], 2.);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
        rt.hooks.on_mods = Some(crate::on_modifiers);
        rt.frame(0.);
        rt.frame(0.001);
        let ed = rt.state.editor().expect("editor");
        let before = ed.doc.clone();
        let revision = ed.revision();
        let ids = &before.roots[2..];
        let starts: Vec<_> = ids.iter().map(|id| {
            let [x, y, ..] = ed.displayed_rect(id).expect("layer");
            [ed.viewport[0] + ed.pan[0] + x * ed.zoom, ed.viewport[1] + ed.pan[1] + y * ed.zoom]
        }).collect();
        let [left, top] = *starts.last().expect("held layer");
        let (x, y) = (left + 20. * ed.zoom, top + 20. * ed.zoom);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        // The left of the selection is at 234, two page points past the 16-point gap.
        rt.pointer_move(x - 212., y);
        rt.frame(1.);
        for (i, mods) in [Mods::NONE, Mods::CMD, Mods::NONE, Mods::CTRL, Mods::NONE].into_iter().enumerate() {
            rt.physical_input(PhysicalInput::Modifiers(mods));
            rt.frame(1.1 + i as f64 * 0.1);
            let guided = !mods.cmd && !mods.ctrl;
            assert!(rt.find("snap-guide/0").is_none());
            for (gap, centre) in [148., 224.].into_iter().enumerate() {
                let measure = rt.find(&format!("snap-gap/{gap}"));
                assert_eq!(measure.is_some(), guided);
                let key = format!("snap-distance/{gap}");
                let pill = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(&key));
                assert_eq!(pill.as_ref().and_then(|e| e.text.as_deref()), guided.then_some("16"));
                if let Some((mid, _)) = measure {
                    let ed = rt.state.editor().expect("editor");
                    assert!((mid - (ed.viewport[0] + ed.pan[0] + centre * ed.zoom)).abs() <= 0.5);
                    assert!((mid - rt.find(&key).expect("distance").0).abs() <= 0.5);
                }
            }
            for (id, start) in ids.iter().zip(&starts) {
                let shown = rt.presented(id).expect("preview").0;
                assert_eq!(shown[0] - start[0], if guided { -216. } else { -212. });
            }
            let ed = rt.state.editor().expect("editor");
            assert_eq!(ed.doc, before);
            assert_eq!(ed.revision(), revision);
        }
        rt.pointer_up(x - 212., y);
        rt.frame(2.);
        assert!(rt.find("snap-gap/0").is_none() && rt.find("snap-distance/0").is_none());
        rt.state.with_editor(|ed, db| {
            assert_eq!(ed.revision(), revision + 1);
            for (id, x) in ids.iter().zip([232., 292.]) {
                assert_eq!(ed.displayed_rect(id), Some([x, 92., 40., 40.]));
            }
            ed.undo(db);
            same_design(&ed.doc, &before);
        });
    }
}

#[test]
fn dragging_a_selection_snaps_its_centre_without_pulling_the_shift_locked_axis() {
    use rune::{Mods, PhysicalInput};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [80., 80., 100., 60.]);
        ed.add_rect(db, [340., 84., 40., 40.]);
        ed.add_rect(db, [440., 84., 40., 40.]);
        ed.select_pointer(ed.doc.roots[1].clone(), true);
        ed.fitted = true;
        ed.set_camera([60., 60.], 1.);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.hooks.on_mods = Some(crate::on_modifiers);
    rt.frame(0.);
    rt.frame(0.001);
    let ed = rt.state.editor().expect("editor");
    let before = ed.doc.clone();
    let revision = ed.revision();
    let (x, y) = (ed.viewport[0] + ed.pan[0] + 360., ed.viewport[1] + ed.pan[1] + 104.);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.pointer_move(x - 276., y + 1.);
    rt.frame(1.);
    // The pair's centre catches at 130. Only releasing Shift lets the tops catch too.
    for (at, mods, dy) in [(1.1, Mods::SHIFT, 0.), (1.2, Mods::NONE, -4.), (1.3, Mods::SHIFT, 0.)] {
        rt.physical_input(PhysicalInput::Modifiers(mods));
        rt.frame(at);
        let ed = rt.state.editor().expect("editor");
        let crate::editor::Gesture::Moving { moved, .. } = &ed.gesture else { panic!("moving") };
        assert_eq!(*moved, [-280., dy]);
        assert_eq!(rt.find("snap-guide/1").is_some(), !mods.shift);
        assert_eq!(ed.doc, before);
        assert_eq!(ed.revision(), revision);
    }
    rt.pointer_up(x - 276., y + 1.);
    rt.frame(2.);
    rt.state.with_editor(|ed, db| {
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.displayed_rect(&before.roots[1]), Some([60., 84., 40., 40.]));
        assert_eq!(ed.displayed_rect(&before.roots[2]), Some([160., 84., 40., 40.]));
        ed.undo(db);
        same_design(&ed.doc, &before);
    });
}

#[test]
fn shift_dragging_an_instance_along_a_frame_edge_keeps_it_inside() {
    use rune::{Mods, PhysicalInput};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [80., 80., 480., 300.]);
        ed.add_rect(db, [110., 90., 60., 30.]);
        ed.define_component(db);
        ed.fitted = true;
        ed.set_camera([60., 60.], 1.);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.hooks.on_mods = Some(crate::on_modifiers);
    rt.frame(0.);
    rt.frame(0.001);
    let ed = rt.state.editor().expect("editor");
    let id = ed.selected_instance().expect("instance").0.root_id.clone();
    let frame = ed.doc.roots[0].clone();
    assert!(ed.instance_leaves_frame(&id, [290., 70.]));
    let (x, y) = (ed.viewport[0] + ed.pan[0] + 140., ed.viewport[1] + ed.pan[1] + 105.);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.pointer_move(x + 150., y - 35.);
    rt.frame(1.);
    let ed = rt.state.editor().expect("preview");
    let crate::editor::Gesture::Moving { moved, .. } = &ed.gesture else { panic!("moving") };
    assert_eq!(*moved, [150., 0.]);
    rt.pointer_up(x + 150., y - 35.);
    rt.frame(2.);
    let ed = rt.state.editor().expect("drop");
    assert_eq!(ed.doc.nodes[&id].parent_id(), Some(frame.as_str()));
    assert_eq!(ed.displayed_rect(&id), Some([260., 90., 60., 30.]));
}

#[test]
fn shift_dragging_an_instance_keeps_it_in_frame_after_panning_mid_drag() {
    use rune::{Mods, PhysicalInput};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [80., 80., 480., 300.]);
        ed.add_rect(db, [110., 90., 60., 30.]);
        ed.define_component(db);
        ed.fitted = true;
        ed.set_camera([60., 60.], 1.);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.hooks.on_mods = Some(crate::on_modifiers);
    rt.frame(0.);
    rt.frame(0.001);
    let ed = rt.state.editor().expect("editor");
    let id = ed.selected_instance().expect("instance").0.root_id.clone();
    let frame = ed.doc.roots[0].clone();
    let (x, y) = (ed.viewport[0] + ed.pan[0] + 140., ed.viewport[1] + ed.pan[1] + 105.);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.pointer_move(x + 150., y - 35.);
    rt.frame(1.);
    // Wheel panning mid-drag shifts the camera, not the press point on the locked axis.
    rt.update(|s, _| s.editor_mut().expect("pan").set_camera([60., 160.], 1.));
    rt.pointer_up(x + 150., y - 35.);
    rt.frame(2.);
    let ed = rt.state.editor().expect("drop");
    assert_eq!(ed.doc.nodes[&id].parent_id(), Some(frame.as_str()));
    assert_eq!(ed.displayed_rect(&id), Some([260., 90., 60., 30.]));
}

#[test]
fn shift_projects_the_slot_preview_and_drop_even_without_pointer_motion() {
    use rune::{Mods, PhysicalInput};
    // Either the raw pointer or the locked pointer is over the slot, never both.
    for (from, to) in [(210., 120.), (120., 210.)] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_rect(db, [320., 180., 120., 60.]);
            ed.define_component(db);
            ed.make_slot(db);
            ed.add_rect(db, [80., from - 20., 40., 40.]);
            ed.fitted = true;
            ed.set_camera([60., 60.], 1.5);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
        rt.hooks.on_mods = Some(crate::on_modifiers);
        rt.frame(0.);
        rt.frame(0.001);
        let ed = rt.state.editor().expect("editor");
        let slot = ed.doc.roots[0].clone();
        assert!(ed.slots.contains(&slot));
        let id = ed.selected.clone().expect("layer");
        let (x, y) = (ed.viewport[0] + ed.pan[0], ed.viewport[1] + ed.pan[1]);
        let start = (x + 100. * ed.zoom, y + from * ed.zoom);
        let end = (x + 380. * ed.zoom, y + to * ed.zoom);
        rt.pointer_move(start.0, start.1);
        rt.pointer_down(start.0, start.1);
        rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
        rt.pointer_move(end.0, end.1);
        rt.frame(1.);
        let locked = (from == 210.).then_some(slot.as_str());
        let free = (to == 210.).then_some(slot.as_str());
        assert_eq!(rt.state.editor().expect("moving").slot_drop.as_deref(), locked);
        for (at, mods, target) in [(1.1, Mods::NONE, free), (1.2, Mods::SHIFT, locked)] {
            rt.physical_input(PhysicalInput::Modifiers(mods));
            rt.frame(at);
            assert_eq!(rt.state.editor().expect("preview").slot_drop.as_deref(), target);
        }
        rt.pointer_up(end.0, end.1);
        rt.frame(2.);
        let ed = rt.state.editor().expect("drop");
        assert_eq!(ed.doc.nodes[&id].parent_id(), locked);
        assert!(ed.slot_drop.is_none());
    }
}

#[test]
fn resizing_an_edge_snaps_to_a_sibling_and_command_lets_it_go() {
    use rune::{Mods, PhysicalInput};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [60., 40., 100., 80.]);
        ed.add_rect(db, [300., 260., 120., 60.]);
        ed.fitted = true;
        ed.set_camera([60., 60.], 1.);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.hooks.on_mods = Some(crate::on_modifiers);
    rt.frame(0.);
    rt.frame(0.001);
    let rect = |rt: &rune::Runtime<App>| {
        let ed = rt.state.editor().expect("editor");
        ed.displayed_rect(ed.selected.as_deref().expect("selected")).expect("box")
    };
    let (x, y) = rt.find("resize:-10").expect("left resize handle");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    // Four points short of the first rectangle's right edge at x=160.
    rt.pointer_move(x - 136., y);
    rt.frame(1.);
    assert!(rt.find("snap-guide/0").is_some(), "the caught edge shows a guide");
    assert_eq!(rect(&rt), [160., 260., 260., 60.]);
    // Holding Cmd/Ctrl mid-drag lets go without another pointer move.
    let command = Mods { cmd: true, ..Mods::default() };
    rt.physical_input(PhysicalInput::Modifiers(command));
    rt.frame(1.1);
    assert!(rt.find("snap-guide/0").is_none());
    assert_eq!(rect(&rt), [164., 260., 256., 60.]);
    // Releasing it catches the same guide again.
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(1.2);
    assert!(rt.find("snap-guide/0").is_some());
    assert_eq!(rect(&rt), [160., 260., 260., 60.]);
    rt.pointer_up(x - 136., y);
    rt.frame(1.5);
    assert!(rt.find("snap-guide/0").is_none(), "guides leave with the drag");
    assert_eq!(rect(&rt), [160., 260., 260., 60.]);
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
        // to root, breaking the temporary cycle, so a later Undo still returns `card` to `home`.
        ed.undo(db);
        assert_eq!(ed.doc.nodes["box"].parent_id(), None, "first undo should move box back to root: {:?}", ed.status);
        ed.undo(db);
        assert_eq!(ed.doc.nodes["home"].parent_id(), None, "second undo should take back the external move: {:?}", ed.status);
        ed.undo(db);
        assert_eq!(ed.doc.nodes["card"].parent_id(), Some("home"), "third undo should return card to home: {:?}", ed.status);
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

fn svg_editor() -> App {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.transact(db, sheet_model::Transaction::new("Stage", vec![sheet_model::Operation::PageSetStage {
            page_id: None, color: Some("#1749ba".into()),
        }]));
        ed.add_rect(db, [100., 100., 80., 50.]);
        ed.add_rect(db, [260., 180., 40., 30.]);
        ed.add_rect(db, [500., 200., 70., 60.]);
        ed.select(Some(ed.doc.roots[0].clone()));
        ed.fitted = true;
        ed.set_camera([80., 80.], 1.);
        ed.status = None;
    });
    app
}

fn export_runtime(app: App) -> (rune::Runtime<App>, rune::clipboard::MemoryClipboard) {
    let board = rune::clipboard::memory();
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 1050.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.use_clipboard(&board);
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    (rt, board)
}

#[track_caller]
fn settle_export(rt: &mut rune::Runtime<App>, mut done: impl FnMut(&mut rune::Runtime<App>) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(rt) {
        assert!(std::time::Instant::now() < end, "export did not finish: {:?}", rt.state.editor().and_then(|e| e.status.as_deref()));
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(0.016);
    }
}

fn copied_svg(board: &rune::clipboard::MemoryClipboard) -> String {
    let content = board.content().expect("clipboard");
    let svg = content.text();
    assert_eq!(content.custom_type("image/svg+xml"), Some(svg.as_bytes()));
    assert!(svg.contains("version=\"1.1\""));
    rune::image::svg_rgba(svg.as_bytes(), 200).expect("readable SVG");
    svg.to_owned()
}

#[test]
fn react_export_previews_copies_and_saves_the_resized_instance() {
    use crate::editor::{ExportFormat, RightTab};
    let mut app = editor_with_card();
    app.with_editor(|ed, db| {
        ed.begin_resize([1, 1]);
        ed.preview_resize_with([74., 40.], false, true);
        ed.end_resize(db, false);
        ed.export_selection = true;
        ed.set_right(db, RightTab::Export);
    });
    let (mut rt, board) = export_runtime(app);
    rt.click("export/group/code");
    rt.frame(0.016);
    rt.click("export/format/tsx");
    rt.frame(0.016);
    rt.settle_all();
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.panel_format(), ExportFormat::Tsx);
    let width = ed.style("width").expect("resized width").to_owned();
    let height = ed.style("height").expect("resized height").to_owned();
    rt.click("export/code-preview");
    settle_export(&mut rt, |rt| rt.find("export/code-preview-box").is_some());
    let preview = &rt.state.editor().expect("editor").export_code_preview.as_ref().expect("TSX").text;
    for needle in ["function Card(", "<Card ", &width, &height] {
        assert!(preview.contains(needle), "{needle} missing in {preview}");
    }
    rt.click("export/copy");
    settle_export(&mut rt, |_| board.revision() > 0);
    let text = board.content().expect("clipboard").text().to_owned();
    assert!(!text.contains("100dvh"));
    rt.click("export/save");
    settle_export(&mut rt, |rt| rt.file_dialog().is_some());
    assert_eq!(rt.file_dialog().expect("dialog").1.file_name.as_deref(), Some("card.tsx"));
    let dir = tempfile::tempdir().expect("export folder");
    let path = dir.path().join("card.tsx");
    rt.resolve_file_dialog(Some(path.clone())).expect("save");
    rt.frame(0.016);
    assert_eq!(std::fs::read_to_string(path).expect("TSX"), text);
}

#[test]
fn copy_svg_waits_for_the_clipboard_and_reports_rejection() {
    let (mut rt, board) = export_runtime(svg_editor());
    rt.update(|app, tx| app.layer_action("copy-svg", tx));
    assert!(!rt.state.editor().is_some_and(|e| e.status.as_deref() == Some("Copied as SVG.")));
    settle_export(&mut rt, |rt| rt.state.editor().is_some_and(|e| e.status.as_deref() == Some("Copied as SVG.")));
    let svg = copied_svg(&board);
    assert!(svg.contains("viewBox=\"0 0 80 50\"") && !svg.contains("#1749ba"), "{svg}");
    board.fail_writes(Some("denied"));
    rt.update(|app, tx| app.layer_action("copy-svg", tx));
    settle_export(&mut rt, |rt| rt.state.editor().is_some_and(|e| e.status.as_deref() == Some("Could not copy as SVG.")));
    assert_eq!(board.revision(), 1);
}

#[test]
fn a_late_svg_acknowledgement_cannot_confirm_a_newer_request() {
    let mut rt = rune::Runtime::new(svg_editor(), crate::view, (1100., 760.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    let request = |rt: &mut rune::Runtime<App>| {
        rt.update(|app, tx| app.layer_action("copy-svg", tx));
        let mut id = None;
        settle_export(rt, |rt| {
            id = rt.take_copy_request().and_then(|write| write.id());
            id.is_some()
        });
        id.expect("a copy awaiting acknowledgement")
    };
    let first = request(&mut rt);
    assert!(rt.state.editor().expect("editor").status.is_none(), "preparation is not confirmation");
    assert!(rt.complete_copy(first, Ok(())));
    let second = request(&mut rt);
    assert!(rt.state.editor().expect("editor").status.is_none(), "the first acknowledgement is stale");
    assert!(rt.complete_copy(second, Ok(())));
    rt.frame(0.016);
    assert_eq!(rt.state.editor().expect("editor").status.as_deref(), Some("Copied as SVG."));
}

#[test]
fn canvas_secondary_press_keeps_both_layers_for_copy_as_svg() {
    let mut app = svg_editor();
    app.with_editor(|ed, db| {
        let first = ed.doc.roots[0].clone();
        let plan = ed.doc.import_html(
            "<div style='position:absolute;left:10px;top:10px;width:60px;height:30px;background:#224466'></div>",
            sheet_model::html::Target::Append { parent: Some(&first) },
        ).expect("child html");
        ed.transact(db, sheet_model::Transaction::new("Child", plan.operations));
        ed.export_selection = false;
        ed.select(Some(first));
        ed.select_pointer(ed.doc.roots[1].clone(), true);
    });
    let (mut rt, board) = export_runtime(app);
    // Right-click a child inside the FIRST-selected layer: multi-selection must survive.
    let ed = rt.state.editor().expect("editor");
    let x = ed.viewport[0] + ed.pan[0] + 140. * ed.zoom;
    let y = ed.viewport[1] + ed.pan[1] + 125. * ed.zoom;
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.032);
    assert!(rt.state.menu.is_some());
    assert_eq!(rt.state.editor().expect("editor").selection().count(), 2);
    rt.click("menu/item/1/copy-svg");
    settle_export(&mut rt, |_| board.revision() > 0);
    let svg = copied_svg(&board);
    assert!(svg.contains("viewBox=\"0 0 200 110\"") && !svg.contains("#1749ba"), "{svg}");
}

#[test]
fn motion_lists_the_owners_in_a_frame_and_navigates_to_their_editable_fields() {
    use crate::motion::Motion;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>
            :root { --speed: 180ms }
            .submit { transition: transform var(--speed) ease-out; animation: rise 420ms ease-in 50ms }
            .submit:hover { transform: translateY(-4px) }
            .muted { transition: color .1s; animation: rise 400ms }
            @keyframes rise { from { opacity: 0 } to { opacity: 1 } }
            @keyframes unused { from { opacity: 1 } to { opacity: 0 } }
            </style>
            <main data-name='Sign in' style='width:960px;height:640px'>
                <section><button class='submit' data-name='Continue'>Continue</button></section>
                <p class='muted' style='transition:none;animation:none'>No motion</p>
            </main>"));
        ed.add_rect(db, [980., 0., 40., 40.]);
        ed.set_style(db, "transition", Some("opacity 1s".into()));
        ed.select(Some(ed.doc.roots[0].clone()));
    });
    let (mut rt, _) = export_runtime(app);
    let ed = rt.state.editor().expect("editor");
    let revision = ed.revision();
    let root = ed.selected.clone().expect("frame");
    let button = ed.index.children(&ed.index.children(&root)[0])[0].clone();
    assert!(ed.motion_layer(Motion::Transition).is_none());
    assert!(ed.motion_layer(Motion::Animation).is_none());
    for kind in [Motion::Transition, Motion::Animation] {
        let tracks = ed.related_motion.tracks(kind);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].owner, button);
    }
    let row = "motion/transition/related/0";
    rt.update(|_, tx| tx.scroll_into_view_in("inspector", "selection/motion"));
    rt.settle_all();
    let shown = rt.elements();
    for (key, value) in [(row, "180ms"), ("motion/animation/related/0", "420ms")] {
        let label = shown.iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.label.as_deref()).expect("motion row");
        assert!(label.contains("Continue") && label.contains(value), "{label}");
    }
    rt.click(row);
    rt.frame(0.016);
    rt.settle_all();
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.selected.as_ref(), Some(&button));
    assert_eq!(ed.revision(), revision);
    assert!(ed.related_motion.transitions.is_empty() && ed.related_motion.animations.is_empty());
    for (field, value) in [("transition/duration", "180"), ("animation/duration", "420"), ("animation/delay", "50")] {
        assert_eq!(ed.quick.iter().find(|f| f.name == field).expect("field").edit.text, value);
    }
    assert!(rt.find("motion/transition/property").is_some() && rt.find("motion/animation/name").is_some());
    rt.update(|app, _| app.with_editor(|ed, db| {
        ed.clear_motion(db, Motion::Animation);
        ed.select(Some(root.clone()));
        assert!(ed.related_motion.animations.is_empty());
        ed.undo(db);
        assert_eq!(ed.related_motion.animations.len(), 1);
        ed.toggle_layer_state(db, &button, false);
        assert!(ed.related_motion.transitions.is_empty() && ed.related_motion.animations.is_empty());
    }));
}

#[test]
fn long_motion_lists_scroll_to_later_owners() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        let rows = (0..60).map(|i| format!("<button data-name='Row {i}'>Go</button>")).collect::<String>();
        assert!(ed.paste_html(db, &format!("<style>button {{transition:color 150ms}}</style><main>{rows}</main>")));
    });
    let (mut rt, _) = export_runtime(app);
    let ed = rt.state.editor().expect("editor");
    let last = ed.index.children(ed.selected.as_deref().expect("frame"))[59].clone();
    assert_eq!(ed.related_motion.transitions.len(), 60);
    let list = "motion/transition/related";
    let key = "motion/transition/related/59";
    rt.update(|_, tx| tx.scroll_into_view_in("inspector", list));
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.find("motion/transition/related/0").is_some());
    assert!(rt.find(key).is_none());
    rt.update(|_, tx| tx.scroll_to_bottom_instant(list));
    rt.frame(0.016);
    rt.settle_all();
    rt.click(key);
    assert_eq!(rt.state.editor().expect("editor").selected, Some(last));
}

#[test]
fn motion_keeps_state_only_rules_out_of_the_resting_style() {
    use crate::motion::{Effect, Motion};
    use sheet_css::cascade::LiveInput;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>
            main:hover button { transition-property: opacity; transition-duration: .15s; opacity: .8 }
            button:focus-visible { animation-name: pulse; animation-duration: 1.5s }
            button:active { transition: transform 110ms linear; transform: scale(.9) }
            @media (max-width: 10px) { button { animation: missing .3s } }
            @keyframes pulse { 50% { opacity: .4 } }
            </style><main><button>Go</button></main>"));
        let frame = ed.selected.clone().expect("frame");
        let button = ed.index.children(&frame)[0].clone();
        for id in [&frame, &button] {
            ed.select(Some(id.clone()));
            let track = |kind, state: LiveInput| ed.related_motion.tracks(kind).iter().find_map(|track| match &track.effect {
                Effect::Css(layer, Some(inputs)) if *inputs == state.into() && track.owner == button => Some(layer.parts.clone()),
                _ => None,
            }).expect("state motion");
            assert_eq!(track(Motion::Transition, LiveInput::Hover)[0], "opacity");
            assert_eq!(track(Motion::Transition, LiveInput::Active)[1], "110ms");
            assert_eq!(track(Motion::Animation, LiveInput::FocusVisible)[0], "pulse");
            assert!(ed.motion_layer(Motion::Transition).is_none() && ed.motion_layer(Motion::Animation).is_none());
            assert_eq!(ed.related_motion.animations.len(), 1);
            assert_eq!(ed.related_motion.transitions.len(), 2);
        }
    });
}

#[test]
fn motion_probes_hover_and_press_together_without_overwriting_local_controls() {
    use crate::motion::{Effect, Motion};
    use sheet_css::cascade::LiveInput;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>
            button:hover:active {animation:flash .2s}
            button:active:hover {transition:transform 150ms}
            @keyframes flash {50%{opacity:.5}}
            </style><main><button>Go</button></main>"));
        let frame = ed.selected.clone().expect("frame");
        let button = ed.index.children(&frame)[0].clone();
        let revision = ed.revision();
        for id in [&frame, &button] {
            ed.select(Some(id.clone()));
            for (kind, name) in [(Motion::Animation, "flash"), (Motion::Transition, "transform")] {
                assert!(ed.motion_layer(kind).is_none());
                let [track] = ed.related_motion.tracks(kind) else { panic!("expected one combined track for {kind:?}") };
                assert_eq!(track.owner, button);
                let Effect::Css(layer, Some(inputs)) = &track.effect else { panic!("interactive CSS") };
                assert_eq!(layer.parts[0], name);
                assert_eq!(inputs.iter().collect::<Vec<_>>(), [LiveInput::Hover, LiveInput::Active]);
            }
        }
        assert_eq!(ed.revision(), revision);
    });
}

#[test]
fn combined_motion_only_lists_tracks_added_by_the_combination() {
    use crate::motion::Effect;
    use sheet_css::cascade::LiveInput;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>
            button:hover {transition:color .2s}
            button:active {animation:hold .5s}
            button:hover:active {animation:hold .5s, flash .2s}
            </style><main><button>Go</button></main>"));
        let tracks = &ed.related_motion;
        assert_eq!(tracks.transitions.len(), 1, "the hover transition is already shown");
        assert_eq!(tracks.animations.len(), 2, "the press animation is already shown");
        let Effect::Css(layer, Some(inputs)) = &tracks.animations[1].effect else { panic!("combined CSS") };
        assert_eq!(layer.parts[0], "flash");
        assert_eq!(inputs.iter().collect::<Vec<_>>(), [LiveInput::Hover, LiveInput::Active]);
    });
}

#[test]
fn motion_sees_a_hover_variable_inherited_by_the_animated_layer() {
    use crate::motion::Effect;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>main:hover{--effect:flash .2s ease-out}@keyframes flash{50%{opacity:.5}}</style>
            <main><span style='animation:var(--effect, none)'>Status</span></main>"));
        let tracks = &ed.related_motion.animations;
        assert_eq!(tracks.len(), 1);
        assert!(matches!(&tracks[0].effect, Effect::Css(layer, Some(inputs)) if inputs.contains(sheet_css::cascade::LiveInput::Hover) && layer.parts[0] == "flash"));
    });
}

#[test]
fn motion_includes_prototype_actions_and_extra_css_tracks_but_skips_instant_navigation() {
    use sheet_model::interactions::{Action, Interaction, Transition, Trigger, ATTRIBUTE};
    use sheet_model::{Operation, Transaction, ops::NodePatch};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 500., 360., "Next");
        let frame = ed.selected.clone().expect("frame");
        ed.add_rect(db, [540., 0., 90., 40.]);
        let id = ed.selected.clone().expect("button");
        let actions = [
            Action::Navigate { frame: frame.clone(), transition: Transition::Slide },
            Action::Navigate { frame, transition: Transition::Instant },
            Action::PlayAnimation { target: id.clone(), name: "shine".into() },
        ];
        let interactions: Vec<_> = actions.into_iter().enumerate().map(|(i, action)| Interaction {
            id: format!("item-{i}"), trigger: Trigger::Click, action,
        }).collect();
        let attributes = [(ATTRIBUTE.into(), Some(serde_json::to_string(&interactions).expect("interactions")))].into();
        let styles = [("transition".into(), Some("opacity 120ms, transform 300ms".into()))].into();
        ed.transact(db, Transaction::new("Link", vec![Operation::NodePatch {
            id, patch: NodePatch::Element { tag: None, attributes, styles },
        }]));
        assert_eq!(ed.related_motion.transitions.len(), 2);
        assert_eq!(ed.related_motion.animations.len(), 1);
    });
}

#[test]
fn export_tab_needs_a_layer_even_after_a_page_switch_or_shortcut() {
    use crate::editor::RightTab;
    let mut app = svg_editor();
    app.with_editor(|ed, db| {
        ed.select(None);
        ed.set_right(db, RightTab::Design);
    });
    let (mut rt, _) = export_runtime(app);
    let check_page = |rt: &mut rune::Runtime<App>| {
        rt.frame(0.016);
        rt.settle_all();
        let ed = rt.state.editor().expect("editor");
        assert_eq!(ed.selected, None);
        assert_eq!(ed.right, RightTab::Design);
        for key in ["right-tabs/design", "right-tabs/comments", "right-tabs/history", "page-settings"] {
            assert!(rt.find(key).is_some(), "{key}");
        }
        for key in ["right-tabs/export", "panel/export", "export/save", "export/preview", "export/code-preview"] {
            assert!(rt.find(key).is_none(), "{key}");
        }
    };
    check_page(&mut rt);
    rt.update(|app, _| crate::editor_view::open_right(app, RightTab::Export));
    check_page(&mut rt);
    rt.update(|app, _| app.with_editor(|ed, db| {
        ed.select(Some(ed.doc.roots[0].clone()));
        ed.set_right(db, RightTab::Design);
    }));
    rt.frame(0.016);
    rt.settle_all();
    rt.click("right-tabs/export");
    rt.frame(0.016);
    assert!(rt.find("export/save").is_some());
    rt.click("export/group/code");
    rt.frame(0.016);
    rt.click("export/what/page");
    rt.frame(0.016);
    rt.click("export/code-preview");
    settle_export(&mut rt, |rt| rt.find("export/code-preview-box").is_some());
    rt.update(|app, _| app.with_editor(|ed, db| {
        ed.select(None);
        assert!(ed.export_code_preview.is_none());
        ed.set_right(db, RightTab::Design);
    }));
    check_page(&mut rt);
    rt.update(|app, _| app.with_editor(|ed, db| {
        ed.select(Some(ed.doc.roots[0].clone()));
        ed.set_right(db, RightTab::Export);
        ed.add_page(db);
        assert_ne!(ed.right, RightTab::Export);
        ed.set_right(db, RightTab::Design);
    }));
    check_page(&mut rt);
}

#[test]
fn export_follows_the_selected_scene_and_restores_web_choices_on_the_same_page() {
    use crate::editor::{ExportFormat, RightTab};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let data = include_str!("../../../crates/sheet-model/tests/fixtures/three.json");
    let html = format!("<main data-name='Sign in' style='width:1200px;height:800px'>Website</main>
        <section data-name='Orbit' style='width:640px;height:480px'><div data-sheet-three='{data}' style='width:100%;height:100%'></div></section>");
    app.with_editor(|ed, db| {
        let plan = ed.doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("designs");
        ed.transact(db, sheet_model::Transaction::new("Designs", plan.operations));
        ed.select(Some(ed.doc.roots[0].clone()));
        ed.set_right(db, RightTab::Export);
    });
    let (mut rt, _) = export_runtime(app);
    let roots = rt.state.editor().expect("editor").doc.roots.clone();
    let select = |rt: &mut rune::Runtime<App>, id: &str| {
        rt.update(|app, _| app.with_editor(|ed, db| {
            ed.select(Some(id.to_owned()));
            ed.set_right(db, RightTab::Export);
        }));
        rt.frame(0.016);
        rt.settle_all();
    };
    rt.click("export/group/code");
    rt.frame(0.016);
    for key in ["html", "ts", "json"] {
        assert!(rt.find(&format!("export/format/{key}")).is_some(), "{key}");
    }
    assert!(rt.find("export/format/three").is_none());
    rt.click("export/format/ts");
    rt.click("export/what/page");
    rt.frame(0.016);
    assert!(rt.find("export/format/three").is_none(), "a scene elsewhere on the page");
    select(&mut rt, &roots[1]);
    for key in ["export/format/three", "export/filename", "export/code-preview", "export/save"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    for key in ["export/group", "export/format", "export/what", "export/scale", "export/check", "export/copy", "export/preview"] {
        assert!(rt.find(key).is_none(), "{key}");
    }
    rt.click("export/code-preview");
    settle_export(&mut rt, |rt| rt.find("export/code-preview-box").is_some());
    let ed = rt.state.editor().expect("editor");
    assert!(ed.export_code_preview.as_ref().expect("source").text.contains("new THREE.BoxGeometry"));
    let expected = ed.doc.to_three(Some(&roots[1])).expect("scene");
    let scene = ed.index.children(&roots[1])[0].clone();
    rt.click("export/save");
    settle_export(&mut rt, |rt| rt.file_dialog().is_some());
    assert_eq!(rt.file_dialog().expect("dialog").1.file_name.as_deref(), Some("orbit.ts"));
    let dir = tempfile::tempdir().expect("export folder");
    let path = dir.path().join("orbit.ts");
    rt.resolve_file_dialog(Some(path.clone())).expect("save");
    rt.frame(0.016);
    assert_eq!(std::fs::read_to_string(path).expect("TypeScript"), expected);
    select(&mut rt, &scene);
    assert!(rt.find("export/format/three").is_some());
    assert!(rt.find("export/code-preview-box").is_none());
    select(&mut rt, &roots[0]);
    assert!(rt.find("export/format/three").is_none());
    assert!(rt.find("export/format/ts").is_some());
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.panel_format(), ExportFormat::EffectUi);
    assert!(!ed.export_selection);
}

#[test]
fn a_scene_inside_a_web_page_does_not_replace_the_page_export() {
    use crate::editor::ExportFormat;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let data = include_str!("../../../crates/sheet-model/tests/fixtures/three.json");
    app.with_editor(|ed, db| {
        let html = format!("<main data-name='Three.js'><header>Shop</header>
            <section><div data-sheet-three='{data}'></div></section></main>");
        assert!(ed.paste_html(db, &html));
        ed.export_format = ExportFormat::Html;
        let root = ed.selected.clone().expect("frame");
        let title = ed.index.children(&root)[0].clone();
        let art = ed.index.children(&root)[1].clone();
        assert_eq!(ed.panel_format(), ExportFormat::Html, "keep web content");
        ed.toggle_layer_state(db, &title, false);
        assert_eq!(ed.panel_format(), ExportFormat::Three, "a wrapped scene");
        ed.undo(db);
        assert_eq!(ed.panel_format(), ExportFormat::Html);
        ed.select(Some(art));
        assert_eq!(ed.panel_format(), ExportFormat::Three);
        ed.select_pointer(title, true);
        assert_eq!(ed.panel_format(), ExportFormat::Html, "mixed selection");
    });
}

#[test]
fn expo_panel_is_mobile_only_and_exports_source_and_project_without_rebuilding_the_canvas() {
    use crate::editor::{ExportFormat, RightTab};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.prefs.inspector_w = 272.;
    app.with_editor(|ed, db| {
        let html = "<main data-name='Inbox' style='position:absolute;width:390px;height:844px'><p>Messages</p></main>
            <main data-name='Desktop' style='position:absolute;left:500px;width:1440px;height:900px'>Desktop only</main>";
        let plan = ed.doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("screens");
        ed.transact(db, sheet_model::Transaction::new("Screens", plan.operations));
        ed.select(Some(ed.doc.roots[1].clone()));
        ed.set_right(db, RightTab::Export);
        ed.export_selection = true;
        ed.fitted = true;
        ed.set_camera([80., 80.], 0.6);
    });
    let (mut rt, board) = export_runtime(app);
    rt.click("export/group/code");
    rt.frame(0.016);
    assert!(rt.find("export/format/expo").is_none(), "desktop selected");
    rt.click("export/what/page");
    rt.frame(0.016);
    assert!(rt.find("export/format/expo").is_some(), "mixed page offers mobile-only export");
    rt.click("export/format/expo");
    rt.frame(0.016);
    assert_eq!(rt.state.editor().expect("editor").export_format, ExportFormat::Expo);
    assert!(rt.find("export/expo-note").is_some());
    assert!(rt.find("export/check").is_none() && rt.find("export/scale").is_none());
    rt.click("export/what/selection");
    rt.frame(0.016);
    assert!(rt.find("export/format/expo").is_none() && rt.find("export/save").is_none());
    assert!(rt.find("export/mobile-unavailable").is_some());
    rt.state.with_editor(|ed, db| {
        assert!(ed.export_request(db).is_err());
        let phone = ed.doc.roots[0].clone();
        ed.select(Some(ed.index.children(&phone)[0].clone()));
        assert!(ed.export_request(db).is_err(), "a nested layer is not a screen");
        ed.select(Some(phone));
        // Selecting a layer returns the contextual Mac inspector to Design.
        ed.set_right(db, RightTab::Export);
        assert_eq!(ed.export_request(db).expect("mobile request").0, "inbox.zip");
    });
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    let (doc, styled, layout, version) = (ed.doc.clone(), ed.styled.clone(), ed.layout.clone(), ed.version);
    rt.click("export/code-preview");
    settle_export(&mut rt, |rt| rt.find("export/code-preview-box").is_some());
    rt.click("export/copy");
    settle_export(&mut rt, |rt| rt.state.editor().and_then(|e| e.status.as_deref()) == Some("Copied React Native code."));
    let clipboard = board.content().expect("clipboard");
    let source = clipboard.text();
    assert!(source.contains("from \"react-native\"") && source.contains("Messages") && !source.contains("Desktop only"), "{source}");
    assert!(rt.state.editor().expect("editor").export_code_preview.as_ref().is_some_and(|p| p.text.starts_with("// Expo")));
    let dir = tempfile::tempdir().expect("export folder");
    let path = dir.path().join("Inbox.zip");
    rt.click("export/save");
    settle_export(&mut rt, |rt| rt.file_dialog().is_some());
    assert_eq!(rt.file_dialog().expect("dialog").1.file_name.as_deref(), Some("inbox.zip"));
    rt.resolve_file_dialog(Some(path.clone())).expect("save");
    rt.frame(0.016);
    assert!(std::fs::read(path).expect("ZIP").starts_with(b"PK\x03\x04"));
    let ed = rt.state.editor().expect("editor");
    assert!(std::sync::Arc::ptr_eq(&ed.doc, &doc));
    assert!(std::sync::Arc::ptr_eq(&ed.styled, &styled));
    assert!(std::sync::Arc::ptr_eq(&ed.layout, &layout));
    assert_eq!(ed.version, version);
}

#[test]
fn expo_availability_tracks_page_switches_edits_and_undo() {
    use crate::export::{Scope, Source};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.export_selection = false;
        let available = |ed: &crate::editor::Editor| ed.expo_available(&ed.export_scope(Source::Panel));
        ed.add_frame(db, 1440., 900., "Desktop");
        assert!(!available(ed));
        ed.add_page(db);
        let page = ed.page.clone();
        assert!(!available(ed));
        ed.add_preset_frame(db, sheet_model::frames::IPHONE_18_PRO, true);
        assert!(available(ed));
        ed.undo(db);
        assert!(!available(ed));
        ed.redo(db);
        assert!(available(ed));
        ed.switch_page(None);
        assert!(!available(ed));
        ed.switch_page(page);
        assert!(available(ed));
        assert!(!ed.expo_available(&Scope::Selection { first: "missing".into(), rest: vec!["other".into()] }));
    });
}

#[test]
fn expo_recognizes_a_renamed_landscape_tablet_without_enabling_the_device_frame() {
    use crate::export::{Scope, Source};
    use sheet_model::{NAME_ATTRIBUTE, Operation, Transaction, frames::{DeviceFrame, find_preset}, ops::NodePatch};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.export_selection = true;
        ed.add_frame(db, 1280., 800., "Dashboard");
        assert!(!ed.expo_available(&ed.export_scope(Source::Panel)));
        ed.add_preset_frame(db, find_preset("Google Pixel Tablet").expect("tablet"), false);
        let id = ed.selected.clone().expect("tablet selected");
        assert!(DeviceFrame::of(&ed.doc.nodes[&id]).is_none());
        let attributes = [(NAME_ATTRIBUTE.into(), Some("Dashboard".into()))].into();
        ed.transact(db, Transaction::new("Rename tablet", vec![Operation::NodePatch {
            id: id.clone(), patch: NodePatch::Element { tag: None, attributes, styles: Default::default() },
        }]));
        let scope = Scope::Selection { first: id.clone(), rest: vec![] };
        assert!(ed.expo_available(&scope));
        ed.patch_styles(db, &id, [("width".into(), Some("1440px".into()))].into(), "Resize");
        assert!(!ed.expo_available(&scope));
        ed.undo(db);
        assert!(ed.expo_available(&scope));
    });
}

#[test]
fn export_panel_keeps_the_actions_visible_and_can_close_previews_on_a_small_window() {
    use crate::editor::{ExportFormat, RightTab};
    let mut app = editor_with_text();
    app.prefs.inspector_w = 272.;
    app.with_editor(|ed, db| {
        ed.set_right(db, RightTab::Export);
        ed.export_format = ExportFormat::Html;
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1050., 650.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.find("export/filename").is_some() && rt.find("export/save").is_some());
    rt.click("export/code-preview");
    settle_export(&mut rt, |rt| rt.find("export/close-preview").is_some());
    assert!(rt.find("export/save").is_some());
    rt.click("export/close-preview");
    rt.frame(0.016);
    assert!(rt.state.editor().expect("editor").export_code_preview.is_none());
    rt.click("export/group/image");
    for id in ["jpg", "webp", "svg", "pdf", "png"] {
        rt.click(&format!("export/format/{id}"));
        assert_eq!(rt.state.editor().expect("editor").export_format.key(), id);
        assert!(rt.find("export/save").is_some() && rt.find("export/preview").is_some());
    }
}

#[test]
fn the_layer_export_shortcut_uses_the_selected_frame_after_a_page_export() {
    use crate::editor::RightTab;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_preset_frame(db, sheet_model::frames::IPHONE_18_PRO, true);
        ed.export_selection = false;
        ed.set_right(db, RightTab::Design);
        ed.edit_export_preset(db, None, "Preset", |presets, _| presets.push(sheet_model::export_presets::ExportPreset::after(None)));
    });
    let (mut rt, _) = export_runtime(app);
    rt.update(|_, tx| tx.scroll_into_view_in("inspector", "export-layer/open"));
    rt.settle_all();
    rt.click("export-layer/open");
    rt.frame(0.016);
    assert!(rt.state.editor().is_some_and(|ed| ed.export_selection && ed.right == RightTab::Export));
    rt.click("export/group/code");
    rt.frame(0.016);
    assert!(rt.find("export/format/expo").is_some());
}

#[test]
fn svg_panel_exports_and_copies_the_same_union_or_page_and_previews_the_svg() {
    let mut app = svg_editor();
    app.with_editor(|ed, db| {
        ed.select_pointer(ed.doc.roots[1].clone(), true);
        ed.set_right(db, crate::editor::RightTab::Export);
    });
    let (mut rt, board) = export_runtime(app);
    assert!(rt.find("export/group-note").is_some(), "PNG still needs a single root");
    rt.click("export/format/svg");
    rt.frame(0.032);
    assert!(rt.find("export/group-note").is_none());
    assert!(rt.find("export/multi").is_some());
    rt.click("export/preview");
    settle_export(&mut rt, |rt| rt.find("export/image-preview").is_some());
    let preview = rt.state.editor().expect("editor").export_preview.as_ref().expect("SVG preview");
    let (w, h) = preview.pixels.size();
    assert_eq!(w * 110, h * 200);
    assert_eq!(preview.pixels.rgba()[((h / 2 * w + w / 2) * 4 + 3) as usize], 0, "transparent gap between the two rectangles");
    let selection = panel_svg(&mut rt, &board);
    assert!(selection.contains("viewBox=\"0 0 200 110\"") && !selection.contains("#1749ba"), "{selection}");
    rt.click("export/what/page");
    rt.frame(0.016);
    assert!(rt.find("export/image-preview").is_none(), "selection preview is stale");
    assert_eq!(rt.state.editor().expect("editor").selection().count(), 2);
    let page = panel_svg(&mut rt, &board);
    assert!(page.contains("#1749ba") && page.matches("#d9d9d9").count() == 3, "{page}");
    rt.click("export/what/selection");
    rt.frame(0.016);
    assert_eq!(panel_svg(&mut rt, &board), selection);
    rt.click("export/group/code");
    rt.frame(0.016);
    assert!(rt.find("export/group-note").is_some(), "HTML needs one root");
    rt.click("export/format/json");
    rt.frame(0.016);
    assert!(rt.find("export/save").is_some() && rt.find("export/group-note").is_none());
    assert!(rt.find("export/multi").is_none(), "JSON always covers the entire document");
}

/// Exercise both panel buttons, including Rune's file dialog and clipboard acknowledgement.
#[track_caller]
fn panel_svg(rt: &mut rune::Runtime<App>, board: &rune::clipboard::MemoryClipboard) -> String {
    let before = board.revision();
    rt.click("export/copy");
    settle_export(rt, |rt| board.revision() > before && rt.state.editor().and_then(|e| e.status.as_deref()).is_some_and(|s| s.starts_with("Copied as SVG.")));
    let svg = copied_svg(board);
    let copy_status = rt.state.editor().expect("editor").status.clone().expect("copy status");
    let dir = tempfile::tempdir().expect("export folder");
    let path = dir.path().join("chosen.svg");
    rt.click("export/save");
    settle_export(rt, |rt| rt.file_dialog().is_some());
    assert!(rt.file_dialog().is_some_and(|(kind, opts)| kind == rune::FileDialogKind::Save && opts.file_name.as_deref().is_some_and(|n| n.ends_with(".svg"))));
    rt.resolve_file_dialog(Some(path.clone())).expect("save");
    rt.frame(0.016);
    assert_eq!(std::fs::read_to_string(path).expect("saved SVG"), svg);
    let status = rt.state.editor().expect("editor").status.as_deref().expect("save status");
    assert_eq!(status.strip_prefix("Exported chosen.svg."), Some(copy_status.strip_prefix("Copied as SVG.").expect("copy status")));
    svg
}

#[test]
fn outlining_in_the_panel_also_applies_to_the_copy_svg_shortcut() {
    use crate::Command;
    let mut app = editor_with_text();
    assert!(app.prefs.shortcuts.keys(Command::CopySvg).is_empty());
    app.prefs.shortcuts.assign(Command::CopySvg, vec!["f6".parse().expect("F6")]);
    app.with_editor(|ed, db| {
        ed.export_format = crate::editor::ExportFormat::Svg;
        ed.set_right(db, crate::editor::RightTab::Export);
    });
    let (mut rt, board) = export_runtime(app);
    assert!(panel_svg(&mut rt, &board).contains("<text"));
    rt.click("export/preview");
    settle_export(&mut rt, |rt| rt.find("export/image-preview").is_some());
    let preview = rt.state.editor().expect("editor").export_preview.as_ref().expect("editable text preview");
    assert!(preview.pixels.rgba().chunks_exact(4).any(|pixel| pixel[3] > 0), "the SVG preview must draw editable text");
    rt.click("export/outline-text");
    rt.frame(0.016);
    assert!(rt.find("export/image-preview").is_none(), "changing outlines invalidates the preview");
    let outlined = panel_svg(&mut rt, &board);
    assert!(!outlined.contains("<text") && outlined.contains("<path"), "{outlined}");
    let before = board.revision();
    rt.update(|app, tx| {
        assert!(crate::on_key(app, &rune::KeyEvent { key: rune::Key::Function(6), mods: rune::Mods::NONE }, tx));
    });
    settle_export(&mut rt, |_| board.revision() > before);
    assert_eq!(copied_svg(&board), outlined);
}

#[test]
fn svg_copies_files_and_layer_presets_report_the_exporters_notes() {
    use sheet_model::export_presets::{ExportPreset, PresetFormat, Scale};
    let mut app = svg_editor();
    app.with_editor(|ed, db| {
        let id = ed.selected.clone().expect("layer");
        ed.patch_styles(db, &id, [("backdrop-filter".into(), Some("blur(4px)".into()))].into(), "Glass");
        ed.set_export_presets(db, &[ExportPreset { scale: Scale::new(2).expect("scale"), format: PresetFormat::Svg, suffix: "-glass".into() }], "Export");
        ed.export_format = crate::editor::ExportFormat::Svg;
        ed.set_right(db, crate::editor::RightTab::Export);
    });
    let (mut rt, board) = export_runtime(app);
    let svg = panel_svg(&mut rt, &board);
    assert!(!svg.contains("#1749ba"));
    let status = |rt: &rune::Runtime<App>| rt.state.editor().expect("editor").status.clone().expect("status");
    let copy_status = status(&rt);
    assert!(copy_status.contains("Backdrop blur was left out"), "{copy_status}");
    assert_eq!(crate::widgets::Notice::of(&copy_status), crate::widgets::Notice::Success, "{copy_status}");
    rt.click("export/what/page");
    rt.click("right-tabs/design");
    rt.update(|_, tx| tx.scroll_into_view_in("inspector", "export-layer/save"));
    rt.settle_all();
    rt.click("export-layer/save");
    settle_export(&mut rt, |rt| rt.file_dialog().is_some());
    let dir = tempfile::tempdir().expect("preset folder");
    rt.resolve_file_dialog(Some(dir.path().into())).expect("export layer");
    rt.frame(0.016);
    assert_eq!(std::fs::read_to_string(dir.path().join("rectangle-glass.svg")).expect("preset SVG"), svg);
    let save_status = status(&rt);
    assert!(save_status.contains("Backdrop blur was left out"), "{save_status}");
    assert_eq!(crate::widgets::Notice::of(&save_status), crate::widgets::Notice::Success, "{save_status}");
    assert_eq!(
        crate::widgets::Notice::of("Downloaded a.svg. Backdrop blur was left out: SVG 1.1 can't blur what is behind a layer."),
        crate::widgets::Notice::Success
    );
    assert_eq!(
        crate::widgets::Notice::of("The browser copied the SVG as plain text only. Backdrop blur was left out: SVG 1.1 can't blur what is behind a layer."),
        crate::widgets::Notice::Success
    );
    assert_eq!(crate::widgets::Notice::of("Could not copy as SVG."), crate::widgets::Notice::Error);
}

#[test]
fn svg_scope_counts_a_subtree_once_even_with_duplicate_or_missing_ids() {
    let mut app = editor_with_text();
    app.with_editor(|ed, db| {
        let first = ed.doc.roots[0].clone();
        let child = ed.index.children(&first)[0].clone();
        ed.select(Some(child));
        ed.additional_selection.extend([first.clone(), "removed".into(), first.clone()]);
        ed.export_format = crate::editor::ExportFormat::Svg;
        assert_eq!(ed.export_scope(crate::export::Source::Panel).single(), Ok(Some(first.as_str())));
        let (bytes, name) = ed.export_file(db).expect("selection");
        assert_eq!(name, format!("{}.svg", ed.layer_file_base(&first)));
        ed.select(Some(first));
        assert_eq!(ed.export_file(db).expect("subtree").0, bytes);
    });
}

#[test]
fn copy_svg_resolves_page_nodes_and_rejects_layers_from_different_pages() {
    let mut app = svg_editor();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        let page = ed.page.clone();
        ed.transact(db, sheet_model::Transaction::new("Stage", vec![sheet_model::Operation::PageSetStage {
            page_id: page.clone(), color: Some("#ac3521".into()),
        }]));
        ed.add_rect(db, [20., 60., 100., 90.]);
        ed.set_page(None);
        ed.select(page);
    });
    let (mut rt, board) = export_runtime(app);
    rt.update(|app, tx| app.layer_action("copy-svg", tx));
    settle_export(&mut rt, |_| board.revision() > 0);
    let page = copied_svg(&board);
    assert!(page.contains("#ac3521") && !page.contains("#1749ba"), "{page}");
    rt.update(|app, tx| {
        app.editor_mut().expect("editor").select(None);
        app.layer_action("copy-svg", tx);
    });
    settle_export(&mut rt, |_| board.revision() == 2);
    let first = copied_svg(&board);
    assert!(first.contains("#1749ba") && !first.contains("#ac3521"), "{first}");
    rt.update(|app, tx| {
        let ed = app.editor_mut().expect("editor");
        let other = ed.doc.pages()[1].id.clone().expect("other page");
        ed.select(Some(ed.doc.roots[0].clone()));
        ed.additional_selection.push(ed.index.children(&other)[0].clone());
        app.layer_action("copy-svg", tx);
    });
    settle_export(&mut rt, |rt| rt.state.editor().and_then(|e| e.status.as_deref()).is_some_and(|s| s.contains("different pages")));
    assert_eq!(board.revision(), 2);
}

#[test]
fn a_slow_svg_never_writes_over_a_new_copy_or_a_switched_tab() {
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    let mut app = svg_editor();
    app.with_editor(|ed, db| {
        ed.select(None);
        assert!(ed.paste_html(db, "<img src='/api/asset/slow' style='width:32px;height:32px'>"));
    });
    let (mut rt, board) = export_runtime(app);
    let ed = rt.state.editor().expect("editor");
    let (design, image) = (ed.design.id.clone(), ed.selected.clone().expect("image"));
    let ui = std::thread::current().id();
    let timeout = Duration::from_secs(20);
    // Hold the real exporter in the image source. Returning from the press and processing
    // another action before releasing that source must not depend on rendering speed.
    for action in ["copy-svg", "copy", "switch"] {
        let (entered, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let (completed, finished) = mpsc::channel();
        let slow = sheet_render::Images::new(Arc::new(move |_| {
            let worker = std::thread::current().id();
            entered.send(worker).expect("signal start");
            if worker != ui { wait.lock().expect("lock").recv_timeout(timeout).expect("release"); }
            None
        }), false);
        rt.update(|app, tx| {
            let ed = app.editor_mut().expect("editor");
            ed.select(Some(image.clone()));
            let original = std::mem::replace(&mut ed.images, slow);
            app.save_wake = Some(Arc::new(move || { let _ = completed.send(()); }));
            app.layer_action("copy-svg", tx);
            app.save_wake = None;
            app.editor_mut().expect("editor").images = original;
        });
        assert_ne!(started.recv_timeout(timeout).expect("worker started"), ui);
        let before = board.revision();
        rt.update(|app, tx| {
            if action == "switch" {
                app.create();
                app.open(&design);
            } else {
                let ed = app.editor_mut().expect("editor");
                ed.select(Some(ed.doc.roots[1].clone()));
                app.layer_action(action, tx);
            }
        });
        release.send(()).expect("release exporter");
        finished.recv_timeout(timeout).expect("old worker finished");
        if action != "switch" { settle_export(&mut rt, |_| board.revision() > before); }
        rt.frame(0.1);
        rt.frame(0.1);
        assert_eq!(board.revision(), before + u64::from(action != "switch"), "{action}");
        if action == "copy-svg" {
            assert!(copied_svg(&board).contains("viewBox=\"0 0 40 30\""));
        } else {
            assert!(board.content().expect("clipboard").html().is_some());
        }
    }

    // A file save survives switching away and opens its dialog when the tab becomes active again.
    let (entered, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let (completed, finished) = mpsc::channel();
    let slow = sheet_render::Images::new(Arc::new(move |_| {
        let worker = std::thread::current().id();
        entered.send(worker).expect("signal save start");
        if worker != ui { wait.lock().expect("lock").recv_timeout(timeout).expect("release save"); }
        None
    }), false);
    rt.update(|app, tx| {
        let ed = app.editor_mut().expect("editor");
        ed.select(Some(image.clone()));
        ed.export_format = crate::editor::ExportFormat::Svg;
        ed.export_selection = true;
        let original = std::mem::replace(&mut ed.images, slow);
        app.save_wake = Some(Arc::new(move || { let _ = completed.send(()); }));
        app.save_export(tx);
        app.save_wake = None;
        app.editor_mut().expect("editor").images = original;
    });
    assert_ne!(started.recv_timeout(timeout).expect("save worker started"), ui);
    rt.update(|app, _| app.create());
    release.send(()).expect("release save exporter");
    finished.recv_timeout(timeout).expect("save worker finished");
    rt.frame(0.1);
    assert!(rt.file_dialog().is_none(), "parked tab must not open a dialog on another tab");
    rt.update(|app, _| app.open(&design));
    settle_export(&mut rt, |rt| rt.file_dialog().is_some());
    let dir = tempfile::tempdir().expect("save dialog dir");
    let target = dir.path().join("saved.svg");
    rt.resolve_file_dialog(Some(target.clone())).expect("resolve saved svg");
    rt.frame(0.1);
    let written = std::fs::read_to_string(&target).expect("written svg");
    assert!(written.starts_with("<svg "), "{written}");
}

#[test]
fn repeated_export_preview_note_survives_across_notice_timeout() {
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        let plan = ed.doc.import_html(
            "<div style='position:absolute;left:20px;top:20px;width:80px;height:50px;background:rgba(255,255,255,0.5);backdrop-filter:blur(4px)'><img src='/api/asset/hold' style='width:16px;height:16px'></div>",
            sheet_model::html::Target::Append { parent: None },
        ).expect("backdrop html");
        ed.transact(db, sheet_model::Transaction::new("Blur", plan.operations));
        ed.select(Some(ed.doc.roots[0].clone()));
        ed.export_format = crate::editor::ExportFormat::Svg;
        ed.export_selection = true;
    });
    let (mut rt, _board) = export_runtime(app);
    rt.update(|app, tx| app.preview_svg(tx));
    settle_export(&mut rt, |rt| rt.state.editor().and_then(|e| e.export_preview.as_ref()).is_some());
    rt.frame(1.0);
    let note = rt.state.editor().and_then(|e| e.status.clone()).expect("first preview note");
    assert!(note.contains("Backdrop blur"), "{note}");

    // Hold the second preview worker across the 6s notice limit so Preparing export runs in poll.
    let ui = std::thread::current().id();
    let timeout = Duration::from_secs(20);
    let (entered, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let slow = sheet_render::Images::new(Arc::new(move |_| {
        let worker = std::thread::current().id();
        let _ = entered.send(worker);
        if worker != ui { let _ = wait.lock().expect("lock").recv_timeout(timeout); }
        None
    }), false);
    rt.update(|app, tx| {
        let ed = app.editor_mut().expect("editor");
        ed.export_preview = None;
        let original = std::mem::replace(&mut ed.images, slow);
        app.preview_svg(tx);
        app.editor_mut().expect("editor").images = original;
    });
    assert_ne!(started.recv_timeout(timeout).expect("worker started"), ui);
    rt.frame(7.0);
    assert_eq!(rt.state.editor().and_then(|e| e.status.as_deref()), Some("Preparing export…"));
    release.send(()).expect("release worker");
    settle_export(&mut rt, |rt| rt.state.editor().and_then(|e| e.export_preview.as_ref()).is_some());
    rt.frame(0.1);
    assert_eq!(
        rt.state.editor().and_then(|e| e.status.as_deref()),
        Some(note.as_str()),
        "repeated note after Preparing export must get a fresh 6s timer, not be cleared immediately"
    );
}

#[test]
fn svg_save_keeps_the_rendered_files_notes_after_the_selection_and_language_change() {
    use crate::i18n::Language;

    let mut app = svg_editor();
    app.with_editor(|ed, db| {
        let id = ed.selected.clone().expect("layer");
        ed.patch_styles(db, &id, [("backdrop-filter".into(), Some("blur(4px)".into()))].into(), "Glass");
        ed.export_format = crate::editor::ExportFormat::Svg;
        ed.set_right(db, crate::editor::RightTab::Export);
    });
    let (mut rt, _) = export_runtime(app);
    let dir = tempfile::tempdir().expect("folder");
    let path = dir.path().join("glass (1).svg");
    // No preview or copy to borrow notes from. Select a different, opaque rectangle
    // after preparation. A second draw of the live selection would have no notes.
    rt.click("export/save");
    settle_export(&mut rt, |rt| rt.file_dialog().is_some());
    rt.update(|app, _| {
        let ed = app.editor_mut().expect("editor");
        ed.select(Some(ed.doc.roots[1].clone()));
    });
    rt.resolve_file_dialog(Some(path.clone())).expect("save");
    rt.frame(0.016);
    assert!(std::fs::read_to_string(path).expect("saved SVG").contains("viewBox=\"0 0 80 50\""));
    // Selecting a layer on macOS brings the Design inspector back.
    rt.click("right-tabs/export");
    rt.frame(0.016);
    assert!(rt.find("export/svg-notes").is_some());
    let ed = rt.state.editor().expect("editor");
    let status = ed.status.as_deref().expect("save message");
    assert!(status.starts_with("Exported glass (1).svg. Backdrop blur was left out"), "{status}");
    for language in [Language::Korean, Language::Japanese, Language::Chinese] {
        language.apply();
        let note = tr!("Backdrop blur was left out: SVG 1.1 can't blur what is behind a layer.");
        assert!(!note.starts_with("Backdrop blur"));
        assert_eq!(ed.status_text(status), format!("{} {note}", tr!("Exported {{0}}.", "glass (1).svg")));
        assert_ne!(crate::Command::CopySvg.title(), "Copy as SVG");
        assert_eq!(crate::Command::CopySvg.title(), tr!("Copy as SVG"));
    }
    Language::English.apply();
    rt.frame(7.);
    assert!(rt.state.editor().expect("editor").status.is_none());
    assert!(rt.find("export/svg-note/0").is_some(), "the panel outlasts the temporary status");
    rt.click("export/preview");
    settle_export(&mut rt, |rt| rt.find("export/image-preview").is_some());
    assert!(rt.find("export/svg-notes").is_none(), "a clean render replaces prior warnings");
}

#[test]
fn concurrent_saves_stay_queued_and_dialog_results_reach_background_tabs() {
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    let mut app = svg_editor();
    app.with_editor(|ed, db| {
        ed.select(None);
        assert!(ed.paste_html(db, "<img src='/api/asset/slow-1' style='width:32px;height:32px'>"));
    });
    let (mut rt, _) = export_runtime(app);
    let ed = rt.state.editor().expect("editor");
    let (design, image, rect) = (ed.design.id.clone(), ed.selected.clone().expect("image"), ed.doc.roots[0].clone());
    let ui = std::thread::current().id();
    let timeout = Duration::from_secs(20);
    let (entered, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let (completed1, finished1) = mpsc::channel();
    let (completed2, finished2) = mpsc::channel();
    let slow = sheet_render::Images::new(Arc::new(move |_| {
        let worker = std::thread::current().id();
        entered.send(worker).expect("signal save start");
        if worker != ui { wait.lock().expect("lock").recv_timeout(timeout).expect("release save"); }
        None
    }), false);

    // Start two SVG saves and let BOTH workers finish before the next poll opens either dialog.
    rt.update(|app, tx| {
        let ed = app.editor_mut().expect("editor");
        ed.select(Some(image.clone()));
        ed.export_format = crate::editor::ExportFormat::Svg;
        ed.export_selection = true;
        let original = std::mem::replace(&mut ed.images, slow);
        app.save_wake = Some(Arc::new(move || { let _ = completed1.send(()); }));
        app.save_export(tx);
        let ed = app.editor_mut().expect("editor");
        ed.images = original;
        ed.select(Some(rect.clone()));
        app.save_wake = Some(Arc::new(move || { let _ = completed2.send(()); }));
        app.save_export(tx);
        app.save_wake = None;
    });
    assert_ne!(started.recv_timeout(timeout).expect("first save worker started"), ui);
    finished2.recv_timeout(timeout).expect("second save worker finished");
    release.send(()).expect("release first save");
    finished1.recv_timeout(timeout).expect("first save worker finished");

    // First poll opens one dialog without rejecting the second; switch tabs before resolving it.
    settle_export(&mut rt, |rt| rt.file_dialog().is_some());
    let dir = tempfile::tempdir().expect("dir");
    rt.update(|app, _| app.create());
    let first_path = dir.path().join("first.svg");
    rt.resolve_file_dialog(Some(first_path.clone())).expect("resolve first save while on another tab");
    rt.frame(0.1);
    assert!(std::fs::read_to_string(&first_path).expect("first svg").starts_with("<svg "));
    assert!(rt.state.editor().expect("new tab").status.is_none(), "other tab stays clean");

    // Returning to the originating tab shows the first save's status and opens the queued second dialog.
    rt.update(|app, _| app.open(&design));
    let status = rt.state.editor().expect("originating tab").status.as_deref().expect("save status").to_owned();
    assert!(status.starts_with("Exported first.svg."), "{status}");
    settle_export(&mut rt, |rt| rt.file_dialog().is_some());
    let second_path = dir.path().join("second.svg");
    rt.resolve_file_dialog(Some(second_path.clone())).expect("resolve queued second save");
    rt.frame(0.1);
    assert!(std::fs::read_to_string(&second_path).expect("second svg").contains("viewBox=\"0 0 80 50\""));
}

#[test]
fn loading_svg_preview_requests_an_svg_refresh_instead_of_drawing_a_canvas_preview() {
    let mut app = svg_editor();
    app.with_editor(|ed, _| {
        ed.export_format = crate::editor::ExportFormat::Svg;
        ed.export_preview = Some(crate::panels::ExportPreview {
            doc: std::sync::Arc::downgrade(&ed.doc),
            scope: ed.export_scope(crate::export::Source::Panel),
            svg: Some((ed.export_scale, ed.export_outline_text)),
            pixels: rune::Pixels::from_rgba(1, 1, vec![0, 0, 0, 255]),
            images: crate::panels::ImagesShown::Loading,
        });
        assert!(crate::panels::refresh_awaiting_export_preview(ed));
        assert!(ed.export_preview.as_ref().expect("kept svg preview").svg.is_some());

        // Switching to a code format must not refresh a stale canvas preview or cancel a code preview.
        ed.export_format = crate::editor::ExportFormat::Html;
        ed.export_preview = Some(crate::panels::ExportPreview {
            doc: std::sync::Arc::downgrade(&ed.doc),
            scope: ed.export_scope(crate::export::Source::Panel),
            svg: None,
            pixels: rune::Pixels::from_rgba(1, 1, vec![0, 0, 0, 255]),
            images: crate::panels::ImagesShown::Loading,
        });
        assert!(!crate::panels::refresh_awaiting_export_preview(ed));
        assert!(ed.export_preview.is_none());
    });
}

#[test]
fn native_svg_preview_reports_missing_css_background_images_and_drops_stale_preview_errors() {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    let mut app = svg_editor();
    let (bg_layer, healthy_layer) = {
        let mut ids = None;
        app.with_editor(|ed, db| {
            let first = ed.doc.roots[0].clone();
            let second = ed.doc.roots[1].clone();
            ed.patch_styles(db, &first, [("background-image".into(), Some("url('/api/asset/missing_bg')".into()))].into(), "Missing bg");
            ed.select(None);
            assert!(ed.paste_html(db, "<img src='/api/asset/unrelated_broken' style='width:32px;height:32px'>"));
            ed.select(Some(second.clone()));
            ed.export_format = crate::editor::ExportFormat::Svg;
            ed.export_selection = true;
            ids = Some((first, second));
        });
        ids.expect("layers")
    };
    let (mut rt, _) = export_runtime(app);
    // An unrelated broken <img> elsewhere on the page must not taint a healthy selection's preview.
    rt.update(|app, tx| app.preview_svg(tx));
    settle_export(&mut rt, |rt| rt.state.editor().and_then(|e| e.export_preview.as_ref()).is_some());
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.export_preview.as_ref().expect("healthy preview").images, crate::panels::ImagesShown::All);
    assert_eq!(ed.status.as_deref(), None);
    let _ = healthy_layer;

    // Previewing a layer whose own CSS background-image fails reports Failed and the missing-image note.
    rt.update(|app, tx| {
        let ed = app.editor_mut().expect("editor");
        ed.select(Some(bg_layer));
        ed.export_preview = None;
        app.preview_svg(tx);
    });
    settle_export(&mut rt, |rt| rt.state.editor().and_then(|e| e.export_preview.as_ref()).is_some());
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.export_preview.as_ref().expect("preview").images, crate::panels::ImagesShown::Failed);
    let status = ed.status.as_deref().expect("missing-image status");
    assert!(status.contains("Some pictures could not be loaded"), "{status}");

    // Request a preview for a zero-sized layer, switch selection before polling, wait for the worker
    // to finish returning Err(NotDrawn), and verify the stale preview error is discarded.
    let timeout = Duration::from_secs(20);
    let (completed, finished) = mpsc::channel();
    rt.update(|app, tx| {
        let (hidden, other) = {
            let ed = app.editor_mut().expect("editor");
            ed.set_notice(None);
            (ed.doc.roots[0].clone(), ed.doc.roots[1].clone())
        };
        app.with_editor(|ed, db| {
            ed.patch_styles(db, &hidden, [("width".into(), Some("0px".into())), ("height".into(), Some("0px".into()))].into(), "Zero");
            ed.select(Some(hidden));
        });
        app.save_wake = Some(Arc::new(move || { let _ = completed.send(()); }));
        app.preview_svg(tx);
        app.save_wake = None;
        app.editor_mut().expect("editor").select(Some(other));
    });
    finished.recv_timeout(timeout).expect("stale preview worker finished");
    rt.frame(0.1);
    assert_eq!(rt.state.editor().and_then(|e| e.status.as_deref()), None);
}

fn frame_picker_runtime(size: (f32, f32)) -> rune::Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut rt = rune::Runtime::new(app, crate::view, size, rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.hooks.on_key_capture = Some(crate::on_key_capture);
    rt.frame(0.);
    rt.settle_all();
    rt
}

#[test]
fn frame_picker_quick_menu_sits_above_the_tool_and_inserts_one_undoable_device() {
    use sheet_model::frames::{DeviceFrame, IPHONE_18_PRO};
    let mut rt = frame_picker_runtime((640., 413.));
    rt.click("tool/rect");
    rt.click("tool/frame");
    rt.settle_all();
    rt.frame(0.2);
    let ([x, y, w, h], _) = rt.presented("menu/panel").expect("menu");
    let (tool, _) = rt.find("tool/frame").expect("frame tool");
    let ([_, top, ..], _) = rt.presented("toolbar").expect("toolbar");
    assert!((x + w / 2. - tool).abs() <= 1. && y >= 0. && y + h < top);
    let revision = rt.state.editor().expect("editor").revision();
    rt.click("frames/devices");
    assert!(rt.state.prefs.device_frames);
    rt.click("menu/item/1/iPhone 18 Pro");
    let ed = rt.state.editor().expect("editor");
    assert!(rt.state.menu.is_none() && ed.frame_picker.is_none());
    assert_eq!(ed.tool, Tool::Select);
    let id = ed.selected.as_ref().expect("selected frame");
    assert_eq!(ed.revision(), revision + 1);
    assert_eq!(ed.doc.layer_name(id), IPHONE_18_PRO.name);
    assert_eq!(DeviceFrame::of(&ed.doc.nodes[id]), IPHONE_18_PRO.device());
    rt.state.with_editor(|ed, db| ed.undo(db));
    assert!(rt.state.editor().expect("editor").doc.nodes.is_empty());
}

#[test]
fn frame_picker_filters_dimensions_in_order_and_inserts_from_the_keyboard() {
    use rune::{Key, KeyEvent};
    let mut rt = frame_picker_runtime((960., 620.));
    let press = |rt: &mut rune::Runtime<App>, key| {
        rt.key(KeyEvent { key, mods: Default::default() });
        rt.frame(0.016);
    };
    press(&mut rt, Key::Text("f".into()));
    rt.click("menu/item/7/more");
    rt.settle_all();
    rt.frame(0.2);
    assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("frames/search") && e.focused));
    press(&mut rt, Key::Text("pRo 11\"".into()));
    assert!(rt.find("frames/preset/iPad Pro 11″").is_some());
    assert!(rt.find("frames/preset/iPad Pro 13″").is_none());
    rt.click("frames/clear");
    press(&mut rt, Key::Text("1920 × 1080".into()));
    assert!(rt.find("frames/preset/Full HD").is_some());
    assert!(rt.find("frames/preset/Slide 16:9").is_some());
    assert!(rt.find("frames/preset/Instagram story").is_none());
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    let ed = rt.state.editor().expect("editor");
    assert!(ed.frame_picker.is_none());
    let id = ed.selected.as_ref().expect("selected slide");
    assert_eq!(ed.doc.layer_name(id), "Slide 16:9");
    let e = ed.doc.element(id).expect("frame");
    assert_eq!(e.styles["width"], "1920px");
    assert_eq!(e.styles["height"], "1080px");
}

#[test]
fn frame_picker_enter_requires_a_highlight_and_tracks_row_focus() {
    use rune::{Key, KeyEvent};
    let mut rt = frame_picker_runtime((960., 620.));
    let press = |rt: &mut rune::Runtime<App>, key| {
        rt.key(KeyEvent { key, mods: Default::default() });
        rt.frame(0.016);
    };
    rt.click("tool/frame");
    rt.click("menu/item/7/more");
    rt.settle_all();
    press(&mut rt, Key::Enter);
    assert!(rt.state.editor().expect("editor").doc.nodes.is_empty());
    assert!(rt.find("frames/dialog").is_some());

    rt.focus_by_role("option", "iPhone 18 Pro, 402 × 874");
    rt.frame(0.016);
    for (key, name) in [(Key::Down, "iPhone 18 Pro Max"), (Key::End, "YouTube thumbnail")] {
        press(&mut rt, key);
        rt.settle_all();
        let rows = rt.elements();
        let active: Vec<_> = rows.iter().filter(|e| e.role == "option" && e.item_selected).collect();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].key.as_deref(), Some(format!("frames/preset/{name}").as_str()));
        assert!(active[0].focused);
        let [_, y, _, h] = rows.iter().find(|e| e.key.as_deref() == Some("frames/list")).expect("results").rect;
        assert!(active[0].rect[1] >= y && active[0].rect[1] + active[0].rect[3] <= y + h + 1.);
    }
    press(&mut rt, Key::Enter);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.doc.layer_name(ed.selected.as_ref().expect("inserted frame")), "YouTube thumbnail");
}

#[test]
fn frame_picker_browses_categories_and_dismisses_without_changing_the_canvas() {
    use rune::{Key, KeyEvent};
    let mut rt = frame_picker_runtime((960., 620.));
    let revision = rt.state.editor().expect("editor").revision();
    let open = |rt: &mut rune::Runtime<App>| {
        rt.click("tool/frame");
        rt.click("menu/item/7/more");
        rt.settle_all();
        rt.frame(0.2);
    };
    open(&mut rt);
    for group in sheet_model::frames::FRAME_PRESET_GROUPS {
        rt.click(&format!("frames/group/{}", group.id));
        rt.frame(0.016);
        let first = group.presets[0];
        assert!(rt.find(&format!("frames/preset/{}", first.name)).is_some());
    }
    rt.key(KeyEvent { key: Key::Text("xyz".into()), mods: Default::default() });
    rt.frame(0.016);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("No matching frames")));
    rt.key(KeyEvent { key: Key::Enter, mods: Default::default() });
    rt.click("frames/clear");
    rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
    rt.frame(0.4);
    let ed = rt.state.editor().expect("editor");
    assert!(ed.frame_picker.is_none());
    assert_eq!(ed.revision(), revision);

    open(&mut rt);
    rt.click("frames/group/paper");
    rt.frame(0.5);
    assert!(rt.find("frames/preset/iPhone 18 Pro").is_none());
    rt.click("frames/preset/A4");
    let ed = rt.state.editor().expect("editor");
    assert!(ed.frame_picker.is_none());
    assert_eq!(ed.doc.layer_name(ed.selected.as_ref().expect("paper")), "A4");
}

#[test]
fn frame_picker_remembers_device_frames_and_only_applies_them_to_new_devices() {
    use sheet_model::frames::DeviceFrame;
    let mut rt = frame_picker_runtime((1100., 740.));
    let dir = tempfile::tempdir().expect("settings");
    let prefs = dir.path().join("settings.json");
    rt.state.prefs_file = Some(prefs.clone());
    let open = |rt: &mut rune::Runtime<App>| {
        rt.click("tool/frame");
        rt.click("menu/item/7/more");
        rt.settle_all();
        rt.frame(0.2);
    };
    open(&mut rt);
    rt.click("frames/devices");
    assert!(crate::settings::Prefs::load_at(&prefs).device_frames);
    rt.click("frames/group/smartwatch");
    rt.click("frames/preset/Apple Watch Ultra 3");
    rt.frame(0.4);
    let watch = rt.state.editor().expect("editor").selected.clone().expect("watch");
    assert!(rt.find("device-crown").is_some());
    rt.click("tool/frame");
    rt.click("menu/item/5/Instagram story");
    let ed = rt.state.editor().expect("editor");
    assert!(DeviceFrame::of(&ed.doc.nodes[ed.selected.as_ref().expect("story")]).is_none());
    rt.click("tool/frame");
    rt.click("frames/devices");
    rt.click("menu/item/1/iPhone 18 Pro");
    let ed = rt.state.editor().expect("editor");
    assert!(DeviceFrame::of(&ed.doc.nodes[ed.selected.as_ref().expect("plain phone")]).is_none());
    assert_eq!(DeviceFrame::of(&ed.doc.nodes[&watch]).expect("unchanged").id, "watch-ultra-3");
    assert!(!crate::settings::Prefs::load_at(&prefs).device_frames);
}

#[test]
fn frame_picker_fits_the_monitor_stand_and_leaves_room_for_the_laptop_base() {
    use sheet_model::frames::{FRAME_GAP, find_preset};
    let mut rt = frame_picker_runtime((1100., 740.));
    rt.state.with_editor(|ed, db| {
        let monitor = find_preset("iMac 24″").expect("monitor");
        ed.add_preset_frame(db, monitor, true);
        let screen = ed.displayed_rect(ed.selected.as_ref().expect("display")).expect("screen");
        let [x, y, w, h] = monitor.mockup().expect("stand").bounds(screen);
        ed.viewport = [0., 0., 900., 540.];
        let ([_, pan], zoom) = ed.fit_camera().expect("fit display");
        assert!(pan + y * zoom > 0. && pan + (y + h) * zoom <= 540. - 80., "stand must clear the toolbar");

        let laptop = find_preset("MacBook Pro 14″").expect("laptop");
        ed.add_preset_frame(db, laptop, true);
        let screen = ed.displayed_rect(ed.selected.as_ref().expect("laptop")).expect("screen");
        let [left, top, ..] = laptop.mockup().expect("base").bounds(screen);
        assert_eq!((left, top), (x + w + FRAME_GAP as f32, y));
    });
}

#[test]
fn frame_picker_rotates_the_stand_before_fitting_and_placing_a_neighbor() {
    use sheet_model::frames::{FRAME_GAP, find_preset};
    let mut rt = frame_picker_runtime((1100., 740.));
    rt.state.with_editor(|ed, db| {
        let monitor = find_preset("iMac 24″").expect("monitor");
        ed.add_preset_frame(db, monitor, true);
        let [left, top, width, height] = ed.displayed_rect(ed.selected.as_ref().expect("display")).expect("screen");
        ed.set_style(db, "transform", Some("rotate(-90deg)".into()));
        // The stand now extends to the right, but the pivot is the screen center.
        let [side, upper, lower] = monitor.mockup().expect("stand").outsets(width.into(), height.into()).map(|v| v as f32);
        let x = left + (width - height) / 2. - upper;
        let y = top + (height - width) / 2. - side;
        let w = height + upper + lower;
        ed.viewport = [0., 0., 540., 900.];
        let ([pan, _], zoom) = ed.fit_camera().expect("fit display");
        assert!((pan + (x + w / 2.) * zoom - 270.).abs() < 0.1);
        ed.add_preset_frame(db, monitor, true);
        let [left, top, ..] = ed.displayed_rect(ed.selected.as_ref().expect("neighbor")).expect("screen");
        assert!((left - side - x - w - FRAME_GAP as f32).abs() < 0.1 && (top - upper - y).abs() < 0.1);
    });
}

#[test]
fn frame_picker_preflights_the_last_node_before_saving_a_pen_path() {
    use sheet_model::{ApplyError, MAX_NODES, Node, TextNode};
    let mut rt = frame_picker_runtime((960., 620.));
    rt.state.with_editor(|ed, db| {
        // A path has two nodes (svg and path). Leave room for only those two.
        let doc = std::sync::Arc::make_mut(&mut ed.doc);
        for i in 0..MAX_NODES - 2 {
            let id = format!("text-{i}");
            doc.roots.push(id.clone());
            doc.nodes.insert(id.clone(), Node::Text(TextNode { id, parent_id: None, order: i as f64, text: String::new() }));
        }
        ed.set_tool(db, Tool::Pen);
        ed.pen_press(db, [10., 20.], 2.);
        ed.pen_press(db, [100., 90.], 2.);
        let draft = ed.pen.clone();
        let before = ed.revision();
        ed.add_preset_frame(db, sheet_model::frames::IPHONE_18_PRO, true);
        assert_eq!(ed.status, Some(ApplyError::TooManyNodes.to_string()));
        assert_eq!(ed.revision(), before);
        assert_eq!(ed.doc.nodes.len(), MAX_NODES - 2);
        assert_eq!(ed.tool, Tool::Pen);
        assert_eq!(ed.pen, draft);
    });
}

#[test]
fn frame_picker_checks_the_pending_stroke_and_case_before_finishing_pen() {
    use sheet_model::{Operation, Transaction, frames::{PageSpec, page_node, IPHONE_18_PRO}};
    let mut rt = frame_picker_runtime((1100., 740.));
    rt.state.with_editor(|ed, db| {
        let page = page_node(PageSpec { name: "One screen", order: 1., width: 460., height: 920., background: None, open: false });
        let page_id = page.id().to_owned();
        ed.transact(db, Transaction::new("Page", vec![Operation::NodeInsert { node: page }]));
        ed.set_page(Some(page_id));
        ed.set_tool(db, Tool::Pen);
        ed.pen_press(db, [10., 10.], 2.);
        ed.pen_press(db, [320., 380.], 2.);
        let points = ed.pen.clone();
        let before = ed.revision();
        ed.add_preset_frame(db, IPHONE_18_PRO, true);
        assert_eq!(ed.revision(), before);
        assert_eq!(ed.pen, points);
        assert_eq!(ed.tool, Tool::Pen);
        assert!(ed.status.is_some());
        ed.set_page(None);
        assert!(ed.pen.is_empty());
        ed.add_preset_frame(db, IPHONE_18_PRO, true);
        assert_eq!(ed.revision(), before + 1, "only the frame belongs on this page");
        assert!(!ed.doc.nodes.values().any(|n| n.as_element().is_some_and(|e| e.tag == "path")));
        ed.set_page(ed.doc.pages()[1].id.clone());
        assert_eq!(ed.pen, points);
        assert_eq!(ed.tool, Tool::Pen);
        let before = ed.revision();
        let watch = sheet_model::frames::find_preset("Apple Watch 40mm").expect("watch");
        ed.add_preset_frame(db, watch, true);
        assert_eq!(ed.revision(), before + 2);
        assert_eq!(ed.tool, Tool::Select);
        assert!(ed.pen.is_empty());
        let id = ed.selected.clone().expect("watch");
        let [x, y, w, h] = ed.displayed_rect(&id).expect("screen");
        let [x, y, w, h] = watch.mockup().expect("case").bounds([x, y, w, h]);
        assert!(x >= 0. && y >= 380. && x + w <= 460. && y + h <= 920.);
        ed.undo(db);
        assert!(!ed.doc.nodes.contains_key(&id));
        assert!(ed.doc.nodes.values().any(|n| n.as_element().is_some_and(|e| e.tag == "path")));
    });
}

#[test]
fn frame_picker_leaves_text_in_progress_when_the_preset_wont_fit() {
    use sheet_model::{Operation, Transaction, frames::{PageSpec, page_node, IPHONE_18_PRO}};
    let mut rt = frame_picker_runtime((960., 620.));
    rt.state.with_editor(|ed, db| {
        let page = page_node(PageSpec { name: "Small", order: 1., width: 300., height: 300., background: None, open: false });
        let id = page.id().to_owned();
        ed.transact(db, Transaction::new("Page", vec![Operation::NodeInsert { node: page }]));
        ed.set_page(Some(id));
        assert!(ed.add_text(db, [10., 10.]));
        ed.canvas_text.as_mut().expect("draft").edit = rune::TextEdit::new("Still editing");
        let before = ed.revision();
        ed.add_preset_frame(db, IPHONE_18_PRO, false);
        assert_eq!(ed.revision(), before);
        assert_eq!(ed.canvas_text.as_ref().expect("unsaved").edit.text, "Still editing");
    });
}

#[test]
fn frame_picker_keeps_only_the_promoted_pages_pen_draft() {
    let mut rt = frame_picker_runtime((960., 620.));
    rt.state.with_editor(|ed, db| {
        ed.set_tool(db, Tool::Pen);
        ed.pen_press(db, [10., 10.], 2.);
        ed.pen_press(db, [80., 80.], 2.);
        ed.add_page(db);
        ed.pen_press(db, [100., 100.], 2.);
        ed.pen_press(db, [120., 140.], 2.);
        let promoted = ed.pen.clone();
        ed.set_page(None);
        assert_ne!(ed.pen, promoted);
        ed.delete_page(db, &None);
        assert_eq!(ed.pen, promoted);
        ed.add_preset_frame(db, sheet_model::frames::IPHONE_18_PRO, true);
        assert!(ed.pen.is_empty());
        assert_eq!(ed.doc.visible_roots(&None).len(), 2);
    });
}

#[test]
fn frame_picker_keeps_the_draft_when_the_pen_or_text_save_fails() {
    let missing = sheet_db::Db::open(std::path::Path::new(":memory:")).expect("unrelated database");
    let mut rt = frame_picker_runtime((960., 620.));
    rt.state.with_editor(|ed, db| {
        ed.set_tool(db, Tool::Pen);
        ed.pen_press(db, [20., 20.], 2.);
        ed.pen_press(db, [120., 60.], 2.);
        let draft = ed.pen.clone();
        ed.add_preset_frame(&missing, sheet_model::frames::IPHONE_18_PRO, true);
        assert_eq!(ed.pen, draft);
        assert_eq!(ed.tool, Tool::Pen);
        assert!(ed.status.is_some() && ed.doc.nodes.is_empty());
        ed.set_tool(db, Tool::Text);
        assert!(ed.add_text(db, [40., 180.]));
        ed.canvas_text.as_mut().expect("draft").edit = rune::TextEdit::new("Still editing");
        let previous = ed.selected.clone();
        let before = ed.revision();
        ed.add_preset_frame(&missing, sheet_model::frames::IPHONE_18_PRO, true);
        assert_eq!(ed.revision(), before);
        assert_eq!(ed.selected, previous);
        assert_eq!(ed.canvas_text.as_ref().expect("unsaved").edit.text, "Still editing");
        assert!(ed.status.is_some());
        ed.add_preset_frame(db, sheet_model::frames::IPHONE_18_PRO, true);
        assert!(ed.canvas_text.is_none());
        assert_eq!(ed.revision(), before + 2);
        assert!(ed.doc.to_html().contains("Still editing"));
    });
}

#[test]
fn ruler_guides_drag_in_page_points_and_do_not_steal_wheels_or_resize_handles() {
    use crate::editor::Gesture;
    use sheet_db::guides::CanvasGuide;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [100., 100., 80., 60.]);
        ed.rulers = true;
        ed.set_camera([80., 60.], 2.);
        ed.fitted = true;
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.frame(0.);
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    let [x, y, ..] = ed.viewport;
    let revision = ed.revision();
    let top = rt.find("ruler/top").expect("horizontal ruler");
    let left = rt.find("ruler/left").expect("vertical ruler");
    let horizontal = CanvasGuide { vertical: false, at: 215. };
    let vertical = CanvasGuide { vertical: true, at: 180. };
    let saved = |rt: &rune::Runtime<App>| {
        let ed = rt.state.editor().expect("editor");
        assert_eq!(ed.revision(), revision);
        rt.state.db.as_ref().expect("db").canvas_guides(&ed.design.id).expect("guides").remove(&None).unwrap_or_default()
    };
    for (from, to, guide) in [(top, (x + 514., y + 490.4), horizontal), (left, (x + 440.4, y + 340.), vertical)] {
        let before = saved(&rt);
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        rt.pointer_move(to.0, to.1);
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        let Gesture::Guide { preview, pointer, .. } = ed.gesture else { panic!("expected guide: {:?}", ed.gesture) };
        assert_eq!(preview, guide);
        assert!((pointer[0] + x - to.0).abs() < 0.1 && (pointer[1] + y - to.1).abs() < 0.1);
        assert!(rt.find("canvas-guide/position").is_some());
        assert_eq!(saved(&rt), before);
        rt.pointer_up(to.0, to.1);
        rt.frame(0.016);
        assert_eq!(saved(&rt).last(), Some(&guide));
    }
    let (hx, hy) = rt.find("resize:10").expect("right edge");
    assert!((hx - (x + 440.)).abs() < 1.);
    rt.pointer_move(hx, hy);
    rt.pointer_down(hx, hy);
    rt.pointer_move(hx + 24., hy);
    rt.frame(0.016);
    assert!(matches!(rt.state.editor().expect("editor").gesture, Gesture::Resizing { .. }));
    rt.cancel_pointer();
    rt.frame(0.016);
    for cancel in [true, false] {
        rt.pointer_move(x + 440., y + 420.);
        rt.pointer_down(x + 440., y + 420.);
        rt.pointer_move(x + 520., y + 420.);
        rt.frame(0.016);
        assert!(rt.find("canvas-guide/position").is_some());
        assert_eq!(saved(&rt), [horizontal, vertical]);
        if cancel { rt.cancel_pointer(); } else { rt.pointer_up(x + 520., y + 420.); }
        rt.frame(0.016);
        assert!(rt.state.editor().expect("editor").gesture.is_idle());
        assert_eq!(saved(&rt)[1].at, if cancel { 180. } else { 220. });
    }
    for (from, to) in [((x + 520., y + 420.), left), ((x + 600., y + 490.), top)] {
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        rt.pointer_move(to.0, to.1);
        rt.pointer_up(to.0, to.1);
        rt.frame(0.016);
    }
    assert!(saved(&rt).is_empty());
    for (rx, ry) in [top, left] {
        let before = rt.state.editor().expect("editor").pan;
        // Each ruler gets a fresh gesture, not a continuation locked to the previous target.
        rt.frame(0.2);
        rt.wheel_event(rune::WheelEvent::new(0., 28.).at(rx, ry));
        rt.frame(0.016);
        assert_eq!(rt.state.editor().expect("editor").pan, [before[0], before[1] + 28.], "wheel at {rx}, {ry}");
    }
}

#[test]
fn ruler_guides_follow_page_promotion_undo_redo_and_restoration() {
    use sheet_db::guides::CanvasGuide;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        let second = ed.page.clone();
        let first = CanvasGuide { vertical: true, at: 20. };
        let other = CanvasGuide { vertical: false, at: 45. };
        let moved = CanvasGuide { at: 60., ..other };
        db.set_canvas_guides(&ed.design.id, None, &[first]).expect("first");
        db.set_canvas_guides(&ed.design.id, second.as_deref(), &[other]).expect("second");
        ed.load_canvas_guides(db);
        ed.delete_page(db, &None);
        assert_eq!(ed.page_guides(), [other]);
        assert_eq!(db.canvas_guides(&ed.design.id).expect("only promoted"), ed.canvas_guides);
        assert_eq!(ed.canvas_guides.len(), 1);
        db.set_canvas_guides(&ed.design.id, None, &[moved]).expect("move");
        ed.load_canvas_guides(db);
        ed.undo(db);
        assert_eq!(ed.page_guides(), [first]);
        assert_eq!(ed.canvas_guides[&second], [moved]);
        assert_eq!(db.canvas_guides(&ed.design.id).expect("restored"), ed.canvas_guides);
        ed.redo(db);
        assert_eq!(ed.page_guides(), [moved]);
        ed.undo(db);
        ed.delete_page(db, &second);
        assert_eq!(ed.page_guides(), [first]);
        assert!(!db.canvas_guides(&ed.design.id).expect("removed").contains_key(&second));
        ed.undo(db);
        ed.set_page(second);
        assert_eq!(ed.page_guides(), [moved]);
        assert_eq!(db.canvas_guides(&ed.design.id).expect("restored"), ed.canvas_guides);
    });
}

#[test]
fn failed_guide_load_blocks_overwrites_and_tab_reactivation_reloads_guides() {
    use sheet_db::guides::CanvasGuide;
    let dir = tempfile::tempdir().expect("sandbox");
    let path = dir.path().join("test.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let first_id = app.editor().expect("first").design.id.clone();
    let first = CanvasGuide { vertical: true, at: 50. };
    let second_guide = CanvasGuide { vertical: false, at: 90. };
    let mut second = None;
    app.with_editor(|ed, db| {
        ed.add_page(db);
        second = ed.page.clone();
        db.set_canvas_guides(&ed.design.id, None, &[first]).expect("first");
        db.set_canvas_guides(&ed.design.id, second.as_deref(), &[second_guide]).expect("second");
        ed.load_canvas_guides(db);
        ed.delete_page(db, &None);
        assert_eq!(ed.page_guides(), [second_guide]);
    });
    // Park the first tab, make design_guides unreadable, then reactivate and try to undo.
    app.create();
    let conn = rusqlite::Connection::open(&path).expect("conn");
    conn.execute("ALTER TABLE design_guides RENAME TO design_guides_hidden", []).expect("hide");
    app.open(&first_id);
    app.with_editor(|ed, db| {
        assert!(!ed.canvas_guides_loaded);
        let pages_before = ed.doc.pages().len();
        // Undo of a page deletion refuses while guides are unreadable without dropping the undo entry.
        ed.undo(db);
        assert_eq!(ed.doc.pages().len(), pages_before);
        // Ordinary document edits still work while guides are unreadable.
        ed.add_rect(db, [10., 10., 40., 40.]);
        assert!(ed.selected.is_some());
        ed.undo(db);
    });
    // Once design_guides is readable again, undoing the page delete reloads guides and restores both pages.
    conn.execute("ALTER TABLE design_guides_hidden RENAME TO design_guides", []).expect("restore");
    app.with_editor(|ed, db| {
        ed.undo(db);
        assert!(ed.canvas_guides_loaded);
        assert_eq!(ed.doc.pages().len(), 2);
        assert_eq!(ed.page_guides(), [first]);
        assert_eq!(ed.canvas_guides.get(&second).map(Vec::as_slice), Some(&[second_guide][..]));
        assert_eq!(db.canvas_guides(&ed.design.id).expect("restored"), ed.canvas_guides);
    });
    // Park again, update guides externally in the db, then reactivate and confirm the fresh guides load.
    app.create();
    let updated = CanvasGuide { vertical: false, at: 120. };
    app.db.as_ref().expect("db").set_canvas_guides(&first_id, None, &[updated]).expect("external update");
    app.open(&first_id);
    let ed = app.editor().expect("reactivated");
    assert!(ed.canvas_guides_loaded);
    assert_eq!(ed.page_guides(), [updated]);
}

#[test]
fn three_play_orbits_and_zooms_without_editing_the_document() {
    use sheet_render::{Media, MediaFrame};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 800., 540., "Three");
        let data = include_str!("../../../crates/sheet-model/tests/fixtures/three.json");
        assert!(ed.paste_html(db, &format!("<div data-sheet-three='{data}' style='width:320px;height:240px'></div>")));
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    let ed = rt.state.editor().expect("editor");
    let id = ed.selected.clone().expect("layer");
    let revision = ed.revision();
    assert!(ed.frame(&id).is_none());
    rt.click("canvas/maximize");
    rt.settle_all();
    let ed = rt.state.editor().expect("editor");
    let Some(MediaFrame::Pixels(pixels)) = ed.frame(&id) else { panic!("no live frame") };
    let [x, y, w, h] = ed.displayed_rect(&id).expect("layer bounds");
    let center = [x + w / 2., y + h / 2.];
    let x = ed.viewport[0] + ed.pan[0] + center[0] * ed.zoom;
    let y = ed.viewport[1] + ed.pan[1] + center[1] * ed.zoom;
    let changed = |before| {
        let start = std::time::Instant::now();
        while pixels.signature() == before && start.elapsed().as_secs() < 3 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_ne!(before, pixels.signature());
    };
    let before = pixels.signature();
    rt.frame(0.1);
    assert_eq!(pixels.signature(), before, "a static scene has no animation loop");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 75., y + 15.);
    rt.pointer_up(x + 75., y + 15.);
    rt.frame(0.016);
    changed(before);
    let orbit = pixels.signature();
    rt.update(|app, _| {
        app.editor_mut().expect("editor").prototype_wheel(center, [0., -240.], 0.2);
    });
    changed(orbit);
    rt.click("prototype/stop");
    let ed = rt.state.editor().expect("editor");
    assert!(ed.frame(&id).is_none());
    assert_eq!(ed.revision(), revision);
}

#[test]
fn three_spin_respects_visibility_and_reduced_motion() {
    use sheet_render::{Media, MediaFrame};
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        let data = include_str!("../../../crates/sheet-model/tests/fixtures/three.json")
            .replace("\"spin\":[0,0,0]", "\"spin\":[0,1,0]");
        assert!(ed.paste_html(db, &format!("<div data-sheet-three='{data}' style='width:640px;height:420px'></div>")));
        assert!(ed.related_motion.animations.iter().any(|t| matches!(t.effect, crate::motion::Effect::Spin)));
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.frame(0.);
    rt.click("canvas/maximize");
    let ed = rt.state.editor().expect("editor");
    let id = ed.selected.as_ref().expect("layer");
    let Some(MediaFrame::Pixels(pixels)) = ed.frame(id) else { panic!("no live frame") };
    let before = pixels.signature();
    rt.update(|app, tx| {
        let play = app.editor_mut().expect("editor").prototype.as_mut().expect("Play");
        play.scenes.step(tx.clock() + 0.25, tx, true);
        play.scenes.hidden = true;
        play.scenes.step(tx.clock() + 0.50, tx, false);
    });
    sheet_render::workers::background(|| {});
    assert_eq!(pixels.signature(), before);
    rt.update(|app, tx| {
        let play = app.editor_mut().expect("editor").prototype.as_mut().expect("Play");
        play.scenes.hidden = false;
        play.scenes.step(tx.clock() + 0.75, tx, false);
    });
    let start = std::time::Instant::now();
    while pixels.signature() == before && start.elapsed().as_secs() < 3 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_ne!(pixels.signature(), before);
}

#[test]
fn frame_shortcuts_follow_the_selected_descendant_and_inspection_respects_siblings() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<style>:root{--accent:#278ad0}main{width:120px;height:80px;color:var(--accent)}
            main + main {width:160px} main:last-child:hover {opacity:0.6}</style>\
            <main><span>First</span></main><main><span>Last</span></main>"));
        let roots = ed.page_frames().map(str::to_owned).collect::<Vec<_>>();
        let child = ed.index.children(&roots[0])[0].clone();
        ed.select(Some(child));
        assert_eq!(ed.inspection.effective["color"], "#278ad0");
        ed.cycle_frame(false);
        assert_eq!(ed.selected.as_ref(), Some(&roots[1]));
        assert_eq!(ed.inspection.declared["width"], "160px");
        assert!(ed.rules.iter().any(|rule| rule.selector.contains(":hover")));
        ed.add_page(db);
        ed.add_frame(db, 100., 100., "Top");
        let top = ed.selected.clone();
        ed.add_frame(db, 80., 80., "Bottom");
        let bottom = ed.selected.clone();
        ed.cycle_frame(false);
        assert_eq!(ed.selected, top);
        ed.cycle_frame(true);
        assert_eq!(ed.selected, bottom);
    });
}

#[test]
fn selecting_distant_layers_reuses_row_keys_and_updates_the_visible_selection() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 140., 100., "First");
        ed.add_frame(db, 140., 100., "Next");
        ed.select(None);
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
    rt.frame(0.);
    show_layers(&mut rt);
    let ed = rt.state.editor().expect("editor");
    let keys = ed.rows_gen;
    let frames: Vec<_> = ed.page_frames().map(str::to_owned).collect();
    for frame in frames {
        rt.click(&format!("layer/{frame}"));
        rt.frame(1. / 60.);
        let ed = rt.state.editor().expect("editor");
        assert_eq!(ed.selected.as_ref(), Some(&frame));
        assert_eq!(ed.rows_gen, keys);
        assert!(rt.find("resize:11").is_some());
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn the_watched_library_only_needs_a_sync_worker_while_projects_are_open() {
    let dir = tempfile::tempdir().expect("library");
    let project = tempfile::tempdir().expect("project");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    let db = app.db.as_ref().expect("db");
    app.store_watch = Some(crate::store_watch::StoreWatch::start(db, || {}).expect("watch"));
    app.headless = false;
    let step = |app: &mut App, time| {
        crate::poll(app, time, &mut rune::Tx { clock: time, ..Default::default() });
    };
    step(&mut app, 0.);
    assert!(app.project_sync.is_none());
    let other = sheet_db::Db::open_worker(&path).expect("other connection");
    let current = other.open_project(project.path()).expect("open from another client");
    step(&mut app, 0.2);
    assert!(app.project_sync.is_some());
    other.close_project(&current.root).expect("close project");
    step(&mut app, 0.4);
    assert!(app.project_sync.is_none());
}
