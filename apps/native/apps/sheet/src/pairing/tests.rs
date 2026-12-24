use super::*;

fn app(dir: &tempfile::TempDir) -> (App, std::path::PathBuf) {
    let path = dir.path().join("sheet.db");
    (App::init_at(path.clone(), true), path)
}

fn live(path: &std::path::Path) -> Phase {
    Phase::Live(Arc::new(Connection { connector: None, web: Web::start(path, "sheet.example.org".into(), 0).expect("web") }))
}

fn code(app: &App) -> Option<String> {
    let Phase::Live(connection) = &app.pairing.phase else { panic!("live") };
    connection.web.code().map(|(code, _)| code)
}

#[test]
fn pair_sits_beside_search_and_its_code_ends_with_the_panel() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, path) = app(&dir);
    app.pairing.phase = live(&path);
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    let (pair, search) = (rt.find("home/pair").expect("pair"), rt.find("search").expect("search"));
    assert!(pair.0 < search.0 && search.0 - pair.0 < 100. && (pair.1 - search.1).abs() < 4.);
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
fn the_web_version_comes_back_at_launch_only_when_a_browser_would_use_it() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, path) = app(&dir);
    let resumes = |app: &mut App| {
        app.pairing = Pairing::default();
        Pairing::resume(app);
        matches!(app.pairing.phase, Phase::Preparing(_))
    };
    let saved = serde_json::json!({ "host": "sheet.example.org", "account": "a".repeat(32), "tunnel": "01234567-1234-1234-1234-abcdef012345" });
    std::fs::write(path.with_extension("sharing.json"), saved.to_string()).expect("address");
    assert!(!resumes(&mut app), "nothing is paired");
    app.db.as_ref().expect("db").pair_browser("Chrome on macOS", &[7; 32]).expect("paired");
    assert!(resumes(&mut app) && !app.pairing.shown);
    Pairing::turn_off(&mut app);
    assert!(!resumes(&mut app), "it was turned off");
}

#[test]
fn a_dropped_connection_is_tried_again_without_the_panel() {
    let dir = tempfile::tempdir().expect("data");
    let (mut app, _) = app(&dir);
    app.db.as_ref().expect("db").pair_browser("Chrome on macOS", &[7; 32]).expect("paired");
    let (ready, job) = mpsc::sync_channel(1);
    app.pairing.phase = Phase::Preparing(job);
    ready.send(Err("offline".into())).expect("sent");
    let mut tx = rune::Tx::default();
    assert!(poll(&mut app, 5., &mut tx));
    assert!(matches!(&app.pairing.phase, Phase::Failed(reason) if reason == "offline"));
    assert_eq!(app.pairing.retry_at, Some(5. + RETRY));
    assert!(!app.pairing.shown);
}
