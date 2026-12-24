use super::*;

#[test]
fn opening_an_existing_share_shows_start_without_cloudflare_discovery() {
    let dir = tempfile::tempdir().expect("data");
    let path = dir.path().join("sheet.db");
    // Existing installations have no CLI preference or design mapping yet.
    let saved = serde_json::json!({
        "host":"review.example.org", "account":"a".repeat(32),
        "tunnel":"01234567-1234-1234-1234-abcdef012345"
    });
    std::fs::write(path.with_extension("sharing.json"), saved.to_string()).expect("address");
    let mut app = App::init_at(path, true);
    app.create();
    Sharing::begin(&mut app, true);
    let share = &app.editor().expect("editor").sharing;
    assert!(!matches!(share.phase, Phase::Discovering(_)));
    assert_eq!(share.subdomain.text, "review");
    assert_eq!(share.zone.as_deref(), Some("example.org"));
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.find("share/confirm").is_some());
    rt.click("share/cancel");
    rt.frame(0.2);
    crate::workflow_tests::show_layers(&mut rt);
    rt.click("share/open");
    rt.frame(0.4);
    assert!(rt.find("share/confirm").is_some());
    assert!(rt.find("share/loading").is_none());
}

#[test]
fn a_live_link_schedules_checks_even_when_parked_and_stops_after_revocation() {
    let dir = tempfile::tempdir().expect("data");
    let path = dir.path().join("live.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let viewer = Viewer::start(&path, "example.org".into(), 0).expect("viewer");
    app.with_editor(|ed, db| {
        let connection = Arc::new(Connection { connector: None, viewer });
        ed.sharing.phase = ed.sharing.issue(connection, db, &ed.design.id, &ed.page).expect("share");
    });
    let checks = |app: &mut App, clock| {
        let mut tx = rune::Tx { clock, ..Default::default() };
        crate::poll(app, clock, &mut tx);
        tx.wakes.contains(&Duration::from_millis(500))
    };
    assert!(checks(&mut app, 0.));
    app.close_editor();
    assert!(checks(&mut app, 1.));
    app.background[0].sharing = Sharing::default();
    assert!(!checks(&mut app, 2.));
}

#[test]
fn starting_collapses_in_place_and_leaves_the_canvas_interactive() {
    let dir = tempfile::tempdir().expect("data");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let viewer = Viewer::start(&path, "example.org".into(), 0).expect("viewer");
    let connection = Arc::new(Connection { connector: None, viewer });
    let (ready, job) = mpsc::sync_channel(1);
    app.editor_mut().expect("editor").sharing.phase = Phase::Connecting(connection, job);
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    assert!(rt.find("share/loading").is_some());
    assert!(rt.find("share/backdrop").is_none());
    rt.click("tool/rect");
    assert_eq!(rt.state.editor().expect("editor").tool, crate::editor::Tool::Rect);
    ready.send(Ok(())).expect("connected");
    let advance = |app: &mut App, tx: &mut rune::Tx| {
        app.with_editor(|ed, db| {
            Sharing::poll(ed, db, tx, crate::theme::Accent::Mono, true);
        });
    };
    rt.update(advance);
    rt.settle_all();
    rt.frame(0.1);
    assert!(rt.find("share/copy").is_some());
    let Phase::Live(session) = &mut rt.state.editor_mut().expect("editor").sharing.phase else { panic!("live") };
    assert!(matches!(session.panel, LivePanel::Started(_)));
    session.panel = LivePanel::Started(Instant::now() - Duration::from_secs(3));
    rt.update(advance);
    rt.settle_all();
    rt.frame(0.2);
    assert!(rt.find("share/details").is_none());
    assert!(rt.find("share/copy").is_none());
    assert!(rt.find("share/no-viewers").is_some());
    let anchor = rt.find("share/toggle").expect("expand");
    assert!(anchor.0 > 900. && anchor.1 > 480.);
    let Phase::Live(session) = &mut rt.state.editor_mut().expect("editor").sharing.phase else { panic!("live") };
    session.guests = ["Quiet Finch", "Nimble Fox", "Merry Panda", "Sunny Owl"].into_iter()
        .enumerate().map(|(color, name)| Guest { color, name: name.into() }).collect();
    rt.settle_all();
    rt.frame(0.25);
    assert!(rt.find("share/guest/Quiet Finch").is_some());
    assert!(rt.find("share/guest/Merry Panda").is_some());
    assert!(rt.find("share/guest/Sunny Owl").is_none());
    assert!(rt.find("share/more").is_some());
    assert!(rt.find("share/copy").is_none());
    assert_eq!(rt.find("share/toggle").expect("expand"), anchor);
    rt.click("share/toggle");
    rt.settle_all();
    rt.frame(0.3);
    assert!(rt.find("share/stop").is_some());
    assert!(rt.find("share/copy").is_some());
    assert!(rt.find("viewer/Sunny Owl").is_some());
    assert_eq!(rt.find("share/toggle").expect("collapse"), anchor);
    rt.key(rune::KeyEvent { key: rune::Key::Text("v".into()), mods: Default::default() });
    rt.frame(0.016);
    assert_eq!(rt.state.editor().expect("editor").tool, crate::editor::Tool::Select);
    rt.click("tool/hand");
    assert_eq!(rt.state.editor().expect("editor").tool, crate::editor::Tool::Hand);
    assert!(rt.state.editor().expect("editor").sharing.live());
}

#[test]
fn dismiss_keeps_a_live_link_and_stop_revokes_it_without_changing_the_design() {
    let dir = tempfile::tempdir().expect("data");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let ed = app.editor_mut().expect("editor");
    let design = ed.design.id.clone();
    let target = Target { design: design.clone(), page: None };
    let viewer = Viewer::start(&path, "example.org".into(), 0).expect("viewer");
    let link = viewer.share(target).expect("link");
    let url = link.url();
    let connection = Arc::new(Connection { connector: None, viewer });
    let weak = Arc::downgrade(&connection);
    ed.sharing = Sharing {
        phase: Phase::Live(Box::new(Session {
            connection, link,
            guests: vec![Guest { name: "Sunny Fox".into(), color: 0 }],
            panel: LivePanel::Expanded, copy: None, presence_checked: Instant::now(), checked: Instant::now(),
        })),
        ..Sharing::default()
    };
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.find("share/copy").is_some());
    rt.click("share/toggle");
    let share = &rt.state.editor().expect("editor").sharing;
    let Phase::Live(session) = &share.phase else { panic!("dismiss stopped sharing") };
    assert!(session.panel == LivePanel::Compact);
    assert_eq!(session.link.url(), url);
    rt.update(|s, _| s.create());
    let second = rt.state.editor().expect("second").design.id.clone();
    rt.frame(0.5);
    crate::workflow_tests::show_layers(&mut rt);
    rt.click("share/open");
    rt.frame(0.6);
    assert!(rt.find("share/confirm").is_some());
    rt.click("share/create");
    let Phase::Live(other) = &rt.state.editor().expect("second").sharing.phase else { panic!("missing second share") };
    assert!(other.link.url().starts_with(&format!("https://example.org/design/{second}#")));
    assert_eq!(weak.strong_count(), 2);
    rt.update(|s, _| s.close_tab(&second));
    assert_eq!(weak.strong_count(), 1);
    rt.update(|s, _| s.open(&design));
    rt.frame(0.8);
    crate::workflow_tests::show_layers(&mut rt);
    rt.click("share/open");
    rt.frame(1.);
    rt.click("share/stop");
    let share = &rt.state.editor().expect("editor").sharing;
    assert!(!share.live());
    assert!(weak.upgrade().is_none());
    assert_eq!(rt.state.db.as_ref().expect("db").revision(&design).expect("revision"), Some(0));
}

#[test]
fn links_are_view_only_until_editing_is_chosen() {
    let dir = tempfile::tempdir().expect("data");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let viewer = Viewer::start(&path, "example.org".into(), 0).expect("viewer");
    app.editor_mut().expect("editor").sharing.phase = Phase::Reuse(Arc::new(Connection { connector: None, viewer }));
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    let editable = |app: &App| match &app.editor().expect("editor").sharing.phase {
        Phase::Live(session) => session.link.editable(),
        _ => panic!("not live"),
    };
    let connection = match &rt.state.editor().expect("editor").sharing.phase { Phase::Reuse(c) => c.clone(), _ => panic!("reuse") };
    rt.click("share/create");
    rt.frame(0.1);
    assert!(!editable(&rt.state));
    rt.state.editor_mut().expect("editor").sharing = Sharing { phase: Phase::Reuse(connection), ..Sharing::default() };
    rt.settle_all();
    rt.frame(1.);
    rt.update(|app, _| app.editor_mut().expect("editor").sharing.edit = true);
    rt.settle_all();
    rt.frame(2.);
    rt.click("share/create");
    rt.frame(2.1);
    assert!(editable(&rt.state));
}
