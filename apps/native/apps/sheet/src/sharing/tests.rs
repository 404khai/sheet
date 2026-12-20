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
fn dismiss_keeps_a_live_link_and_stop_revokes_it_without_changing_the_design() {
    let dir = tempfile::tempdir().expect("data");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let ed = app.editor_mut().expect("editor");
    let design = ed.design.id.clone();
    let target = Target { design: design.clone(), branch: None, branch_name: ed.target_name(), page: None };
    let viewer = Viewer::start(&path, "example.org".into(), 0).expect("viewer");
    let link = viewer.share(target).expect("link");
    let url = link.url();
    let connection = Arc::new(Connection { connector: None, viewer });
    let weak = Arc::downgrade(&connection);
    ed.sharing = Sharing {
        open: true, title: ed.target_name(),
        phase: Phase::Live(Box::new(Session {
            connection, link,
            guests: vec![Guest { name: "Sunny Fox".into(), color: 0 }],
            copy: None, checked: Instant::now(),
        })),
        ..Sharing::default()
    };
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.find("share/copy").is_some());
    rt.click("share/done");
    let share = &rt.state.editor().expect("editor").sharing;
    assert!(!share.open);
    let Phase::Live(session) = &share.phase else { panic!("dismiss stopped sharing") };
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
    assert!(!share.open && !share.live());
    assert!(weak.upgrade().is_none());
    assert_eq!(rt.state.db.as_ref().expect("db").revision(&design).expect("revision"), Some(0));
}
