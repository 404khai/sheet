use super::*;

fn app(dir: &tempfile::TempDir) -> (App, std::path::PathBuf) {
    let path = dir.path().join("sheet.db");
    (App::init_at(path.clone(), true), path)
}

fn live(path: &std::path::Path) -> Phase {
    Phase::Live(Web::start(path, "localhost".into(), 0).expect("web"))
}

fn code(app: &App) -> Option<String> {
    let Phase::Live(web) = &app.pairing.phase else { panic!("live") };
    web.code().map(|(code, _)| code)
}

#[test]
fn pair_sits_beside_import_and_its_code_ends_with_the_panel() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, path) = app(&dir);
    app.pairing.phase = live(&path);
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    let (pair, import) = (rt.find("home/pair").expect("pair"), rt.find("home/import").expect("import"));
    assert!(pair.0 < import.0 && import.0 - pair.0 < 100. && (pair.1 - import.1).abs() < 4.);
    assert!(code(&rt.state).is_none());
    rt.click("home/pair");
    rt.settle_all();
    rt.frame(0.1);
    assert!(rt.find("pair/code").is_some() && rt.find("pair/none").is_some());
    let first = code(&rt.state).expect("a code");
    rt.click("pair/new-code");
    let second = code(&rt.state).expect("another");
    assert_ne!(first, second);
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() });
    rt.settle_all();
    rt.frame(0.2);
    assert!(rt.find("pair/code").is_none());
    assert!(code(&rt.state).is_none());
    assert!(matches!(rt.state.pairing.phase, Phase::Live(_)), "closing the panel keeps browsers connected");
}

#[test]
fn cloud_sync_changes_the_current_code_in_place_even_after_copying() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, path) = app(&dir);
    app.pairing.phase = live(&path);
    let board = rune::clipboard::memory();
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.use_clipboard(&board);
    rt.poll = Some(poll);
    rt.frame(0.);
    rt.click("home/pair");
    rt.settle_all();
    rt.frame(0.1);
    let sync = |s: &App| matches!(&s.pairing.phase, Phase::Live(web) if web.code_sync());
    let first = code(&rt.state).expect("code");
    assert!(!sync(&rt.state));
    rt.click("pair/code");
    rt.frame(0.016);
    assert!(rt.find("pair/copied").is_some());
    for enabled in [true, false, true] {
        rt.click("pair/sync");
        rt.frame(0.1);
        assert_eq!(sync(&rt.state), enabled);
        assert_eq!(code(&rt.state).as_ref(), Some(&first));
        assert!(board.text().as_deref() == Some(&first));
    }
    rt.frame(1.6);
    assert!(rt.state.pairing.copied_until.is_none());
    assert!(board.text().as_deref() == Some(&first));
    rt.click("pair/new-code");
    assert_ne!(first, code(&rt.state).expect("replacement"));
    assert!(!sync(&rt.state));
    assert!(board.text().is_none());
}

#[test]
fn clicking_the_code_copies_only_the_live_code_and_retires_it_safely() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, path) = app(&dir);
    app.pairing.phase = live(&path);
    app.pairing.shown = true;
    let board = rune::clipboard::memory();
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.use_clipboard(&board);
    rt.frame(0.);
    rt.click("pair/code");
    assert!(board.text().is_none());
    rt.click("pair/new-code");
    rt.frame(0.1);
    let first = code(&rt.state).expect("ready code");
    rt.click("pair/code");
    rt.frame(0.2);
    assert!(board.text().as_deref() == Some(&first));
    assert!(rt.state.pairing.code_copy.as_ref().is_some_and(rune::SecretCopy::holds));
    rt.click("pair/new-code");
    rt.frame(0.3);
    assert!(board.text().is_none());
    let next = code(&rt.state).expect("new code");
    rt.click("pair/code");
    rt.frame(0.4);
    assert!(board.text().as_deref() == Some(&next));
    rt.click("pair/copy");
    rt.frame(0.5);
    rt.click("pair/close");
    assert_eq!(board.text().as_deref(), Some(&format!("https://{HOST}")));
}

#[test]
fn a_paired_browser_is_listed_until_it_is_removed() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, path) = app(&dir);
    let id = app.db.as_ref().expect("db").pair_browser("Chrome on macOS", &[7; 32]).expect("paired").id;
    app.pairing.phase = live(&path);
    app.pairing.shown = true;
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.find(&format!("pair/browser/{id}")).is_some());
    rt.click(&format!("pair/remove/{id}"));
    rt.settle_all();
    rt.frame(0.1);
    assert!(rt.find(&format!("pair/browser/{id}")).is_none());
    assert!(rt.state.db.as_ref().expect("db").paired_browsers().expect("list").is_empty());
}

#[test]
fn only_the_local_relay_resumes_for_a_paired_browser_or_a_public_design() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, _) = app(&dir);
    let resumes = |app: &mut App| {
        app.pairing = Pairing::default();
        Pairing::resume(app);
        matches!(app.pairing.phase, Phase::Preparing(_))
    };
    assert!(!resumes(&mut app), "nothing is paired");
    let paired = app.db.as_ref().expect("db").pair_browser("Chrome on macOS", &[7; 32]).expect("paired");
    assert_eq!(resumes(&mut app), Web::relay_enabled());
    assert!(!app.pairing.shown);
    let db = app.db.as_ref().expect("db");
    db.unpair_browser(&paired.id).expect("remove");
    let id = db.create("Poster").expect("create").id;
    db.set_public(&id, true).expect("publish");
    assert_eq!(resumes(&mut app), Web::relay_enabled());
    assert!(!app.pairing.shown);
    app.db.as_ref().expect("db").set_public(&id, false).expect("private");
    assert!(!resumes(&mut app));
}

#[test]
fn only_the_local_relay_schedules_a_retry_after_a_dropped_connection() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, _) = app(&dir);
    app.db.as_ref().expect("db").pair_browser("Chrome on macOS", &[7; 32]).expect("paired");
    let (ready, job) = mpsc::sync_channel(1);
    app.pairing.phase = Phase::Preparing(job);
    ready.send(Err("offline".into())).expect("sent");
    let mut tx = rune::Tx::default();
    assert!(poll(&mut app, 5., &mut tx));
    assert!(matches!(&app.pairing.phase, Phase::Failed(reason) if reason == "offline"));
    assert_eq!(app.pairing.retry_at, Web::relay_enabled().then_some(5. + RETRY));
    assert!(!app.pairing.shown);
}

#[test]
fn offline_pair_panel_removes_old_browsers_without_connecting() {
    if Web::relay_enabled() { return; }
    let dir = tempfile::tempdir().expect("data");
    let (mut app, _) = app(&dir);
    let id = app.db.as_ref().expect("db").pair_browser("Browser", &[1; 32]).expect("pair").id;
    Pairing::open(&mut app);
    assert!(matches!(app.pairing.phase, Phase::Offline(_)));
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.find("pair/code").is_none() && rt.find("pair/retry").is_none());
    rt.click(&format!("pair/remove/{id}"));
    rt.frame(0.1);
    assert!(rt.state.db.as_ref().expect("db").paired_browsers().expect("list").is_empty());
    assert!(rt.state.pairing.retry_at.is_none());
}
