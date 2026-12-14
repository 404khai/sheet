use std::sync::mpsc;
use std::time::Duration;

use rune_update::config::UpdaterConfig;
use rune_update::machine::Target;
use rune_update::platform::{Platform, Report};

use super::*;

struct TestPlatform;

impl Platform for TestPlatform {
    fn version(&self) -> &str {
        "1.2.0"
    }
    fn check(&self) -> Result<Option<Target>, String> {
        Ok(Some(Target::Restart("1.3.0".into())))
    }
    fn stage(&self, _: Report<'_>) -> Result<(), String> {
        Ok(())
    }
    fn has_staged(&self) -> bool {
        true
    }
    fn supports_install_on_quit(&self) -> bool {
        true
    }
    fn install(&self) -> Result<(), String> {
        panic!("Restart was not approved")
    }
}

#[test]
fn update_survives_settings_and_requires_consent_to_restart() {
    sheet_render::fonts::register();
    let dir = tempfile::tempdir().expect("temporary profile");
    let mut app = App::init_at(dir.path().join("sheet.db"), true);
    assert!(app.prefs.automatic_updates);
    let (wake, events) = mpsc::channel();
    let mut config = UpdaterConfig::new("Sheet", "1.2.0");
    config.install_on_quit = true;
    config.initial_delay = Duration::ZERO;
    config.check_interval = Duration::ZERO;
    let service = UpdaterService::start(
        &config,
        Box::new(|| Some(Arc::new(TestPlatform))),
        None,
        None,
        None,
        Some(Arc::new(move || {
            let _ = wake.send(());
        })),
    );
    app.updates = Some(Updates { service, pending: None, dismissed: None, install_failed: false });
    let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
    while rt.state.updates.as_ref().expect("updates").available().is_none() {
        events.recv_timeout(Duration::from_secs(5)).expect("updater wake");
        rt.update(|app, tx| {
            crate::poll(app, 0.0, tx);
        });
    }
    rt.frame(0.0);
    assert!(rt.find("updates/review").is_some());
    rt.update(|app, _| app.show_updates());
    rt.frame(0.1);
    rt.frame(0.5);
    assert!(rt.find("settings/update/restart").is_some());
    assert!(rt.state.updates.as_ref().expect("updates").service.installs_on_quit());
    let (x, y) = rt.find("settings/update/automatic").expect("switch");
    rt.pointer_down(x, y);
    rt.frame(0.52);
    rt.pointer_up(x, y);
    rt.frame(0.54);
    assert!(!crate::settings::Prefs::load_at(&dir.path().join("settings.json")).automatic_updates);
    assert!(!rt.state.updates.as_ref().expect("updates").service.installs_on_quit());
    rt.update(|app, _| app.settings = None);
    rt.frame(1.0);
    assert!(rt.find("updates/review").is_none());
    rt.update(|app, tx| {
        app.show_updates();
        app.restart_to_update(tx);
        let updates = app.updates.as_mut().expect("updates");
        let attempt = updates.service.pending_quit_consent().expect("waiting for consent");
        updates.service.cancel_quit(attempt);
        updates.poll(tx, true);
        assert!(!updates.install_failed);
        assert_eq!(updates.available(), Some("1.3.0"));
        assert!(!updates.service.handoff_quit());
    });
}

fn staged_app(failed: Option<&str>) -> rune::Runtime<App> {
    use rune_update::store::{ApplyFailureKind, MemoryUpdateStore, StoreData};

    let mut app = App::init_at(":memory:".into(), true);
    let mut data = StoreData::default();
    if let Some(version) = failed {
        data.record_apply_failure(version, None, ApplyFailureKind::MechanismBlocked);
    }
    let mut config = UpdaterConfig::new("Sheet", "1.2.0");
    config.initial_delay = Duration::ZERO;
    config.check_interval = Duration::ZERO;
    let (wake, events) = mpsc::channel();
    let service = UpdaterService::start(
        &config,
        Box::new(|| Some(Arc::new(TestPlatform))),
        Some(Arc::new(MemoryUpdateStore::new(data))),
        None,
        None,
        Some(Arc::new(move || {
            let _ = wake.send(());
        })),
    );
    app.updates = Some(Updates { service, pending: None, dismissed: None, install_failed: failed.is_some() });
    let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
    while rt.state.updates.as_ref().expect("updates").available().is_none() {
        assert_eq!(rt.state.updates.as_ref().expect("updates").install_failed, failed.is_some());
        events.recv_timeout(Duration::from_secs(5)).expect("automatic check");
        rt.update(|app, tx| {
            app.updates.as_mut().expect("updates").poll(tx, true);
        });
    }
    rt
}

#[test]
fn automatic_staging_clears_only_an_older_install_failure() {
    for (failed, still_failed) in [("1.2.9", false), ("1.3.0", true)] {
        let rt = staged_app(Some(failed));
        let updates = rt.state.updates.as_ref().expect("updates");
        assert_eq!(updates.available(), Some("1.3.0"));
        assert_eq!(updates.install_failed, still_failed);
    }
}

#[test]
fn restart_saves_parked_edits_but_keeps_a_conflicting_draft_and_refuses_to_quit() {
    use sheet_model::{Node, Operation, Transaction, ops::NodePatch};

    let mut rt = staged_app(None);
    rt.update(|app, tx| {
        for name in ["Conflict", "Other tab", "Active"] {
            app.create_named(name);
            app.with_editor(|ed, db| {
                assert!(ed.add_text(db, [10.0, 10.0]));
                let draft = ed.canvas_text.as_mut().expect("draft");
                draft.edit = rune::TextEdit::new("Local text");
                if name == "Conflict" {
                    let patch =
                        Operation::NodePatch { id: draft.text.clone(), patch: NodePatch::Text { text: "Agent text".into() } };
                    db.apply(&ed.design.id, ed.revision(), &Transaction::new("External", vec![patch]), "agent")
                        .expect("agent edit");
                }
            });
        }
        app.show_updates();
        app.restart_to_update(tx);
        assert!(app.updates.as_ref().expect("updates").service.pending_quit_consent().is_none());
        assert!(app.settings.as_ref().expect("settings").messages[0].contains("Conflict"));
        let conflict = &app.background[0];
        let draft = conflict.canvas_text.as_ref().expect("preserved draft");
        assert_eq!(draft.edit.text, "Local text");
        assert!(matches!(conflict.doc.nodes.get(&draft.text), Some(Node::Text(t)) if t.text == "Agent text"));
        for ed in [&*app.background[1], app.editor().expect("active")] {
            assert!(ed.canvas_text.is_none());
            assert!(ed.doc.nodes.values().any(|n| matches!(n, Node::Text(t) if t.text == "Local text")));
        }
        app.background[0].canvas_text = None;
        app.restart_to_update(tx);
        assert!(app.updates.as_ref().expect("updates").service.pending_quit_consent().is_some());
    });
}

#[test]
fn restart_keeps_a_parked_svg_draft_when_both_tabs_conflict() {
    use sheet_model::{Node, Operation, Transaction, ops::NodePatch};

    let svg = r#"<svg><path d="M0 0L10 10"/></svg>"#;
    let mut rt = staged_app(None);
    rt.update(|app, tx| {
        for text in [svg, "Local text"] {
            app.create();
            app.with_editor(|ed, db| {
                assert!(ed.add_text(db, [10.0, 10.0]));
                let draft = ed.canvas_text.as_mut().expect("draft");
                draft.edit = rune::TextEdit::new(text);
                let patch = Operation::NodePatch { id: draft.text.clone(), patch: NodePatch::Text { text: "Agent text".into() } };
                db.apply(&ed.design.id, ed.revision(), &Transaction::new("External", vec![patch]), "agent").expect("agent edit");
            });
        }
        app.show_updates();
        app.restart_to_update(tx);
        for (ed, text) in [(&*app.background[0], svg), (app.editor().expect("active"), "Local text")] {
            let draft = ed.canvas_text.as_ref().expect("preserved draft");
            assert_eq!(draft.edit.text, text);
            assert!(matches!(ed.doc.nodes.get(&draft.text), Some(Node::Text(t)) if t.text == "Agent text"));
        }
        assert!(app.updates.as_ref().expect("updates").service.pending_quit_consent().is_none());
    });
}
