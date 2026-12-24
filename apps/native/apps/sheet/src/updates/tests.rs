use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use rune_update::config::UpdaterConfig;
use rune_update::machine::Target;
use rune_update::platform::{Platform, Report};
use rune_update::store::{ApplyFailureKind, MemoryUpdateStore, StoreData};
use sheet_updates::AskFirst;

use super::*;

/// Finds `latest` and downloads it, unless `fails` says the next download should fail.
struct TestPlatform {
    latest: Mutex<(&'static str, &'static str)>,
    downloads: AtomicU32,
    fails: Mutex<Option<String>>,
}

impl Default for TestPlatform {
    fn default() -> Self {
        Self { latest: Mutex::new(("1.3.0", "a")), downloads: AtomicU32::new(0), fails: Mutex::new(None) }
    }
}

impl Platform for TestPlatform {
    fn version(&self) -> &str {
        "1.2.0"
    }
    fn check(&self) -> Result<Option<Target>, String> {
        Ok(Some(Target::Restart(self.latest.lock().expect("latest").0.into())))
    }
    fn pending_version_digest(&self) -> Option<(String, Option<String>)> {
        let (version, digest) = *self.latest.lock().expect("latest");
        Some((version.into(), Some(digest.into())))
    }
    fn stage(&self, _: Report<'_>) -> Result<(), String> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        self.fails.lock().expect("fails").take().map_or(Ok(()), Err)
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

struct Rig {
    rt: rune::Runtime<App>,
    wakes: mpsc::Receiver<()>,
    platform: Arc<TestPlatform>,
}

impl Rig {
    fn new(automatic: bool, failed: Option<&str>) -> Rig {
        let mut app = App::init_at(":memory:".into(), true);
        let mut data = StoreData::default();
        if let Some(version) = failed {
            data.record_apply_failure(version, None, ApplyFailureKind::MechanismBlocked);
        }
        let mut config = UpdaterConfig::new("Sheet", "1.2.0");
        config.auto_check = automatic;
        config.install_on_quit = true;
        config.initial_delay = Duration::ZERO;
        config.check_interval = Duration::ZERO;
        let (wake, wakes) = mpsc::channel();
        let platform = Arc::new(TestPlatform::default());
        let consent = Consent::default();
        let gated = AskFirst::new(platform.clone(), consent.clone());
        let service = UpdaterService::start(
            &config,
            Box::new(|| Some(Arc::new(gated))),
            Some(Arc::new(MemoryUpdateStore::new(data))),
            None,
            None,
            Some(Arc::new(move || {
                let _ = wake.send(());
            })),
        );
        app.updates = Some(Updates { install_failed: failed.is_some(), ..Updates::new(service, consent) });
        Rig { rt: rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default()), wakes, platform }
    }

    fn shown(&self) -> Option<Phase> {
        self.rt.state.update_toast.shown().cloned()
    }

    /// Polls as the app does until the card shows `phase`.
    fn until(&mut self, phase: &Phase) {
        while self.shown().as_ref() != Some(phase) {
            if self.wakes.recv_timeout(Duration::from_secs(5)).is_err() {
                panic!("expected {phase:?}, still showing {:?}", self.shown());
            }
            self.poll();
        }
    }

    fn poll(&mut self) {
        self.rt.update(|app, tx| {
            crate::poll(app, 0.0, tx);
        });
    }

    fn press(&mut self, key: &str, clock: f64) {
        self.rt.frame(clock);
        self.rt.frame(clock + 1.0);
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
        self.rt.pointer_down(x, y);
        self.rt.frame(clock + 1.02);
        self.rt.pointer_up(x, y);
        self.rt.frame(clock + 1.04);
    }

    fn downloads(&self) -> u32 {
        self.platform.downloads.load(Ordering::SeqCst)
    }
}

fn offer() -> Phase {
    Phase::Offer { version: "1.3.0".into(), page: None }
}

fn ready() -> Phase {
    Phase::Ready { version: "1.3.0".into() }
}

#[test]
fn launch_offers_a_release_and_downloads_only_after_update_now() {
    let mut rig = Rig::new(true, None);
    rig.until(&offer());
    assert_eq!(rig.downloads(), 0);
    rig.press("updates/accept", 0.0);
    rig.until(&ready());
    assert_eq!(rig.downloads(), 1);
    assert!(rig.rt.state.updates.as_ref().expect("updates").service.installs_on_quit());
    rig.press("updates/restart", 2.0);
    rig.rt.update(|app, tx| {
        let updates = app.updates.as_mut().expect("updates");
        let attempt = updates.service.pending_quit_consent().expect("waiting for consent");
        updates.service.cancel_quit(attempt);
        updates.poll(tx);
        assert!(!updates.install_failed);
        assert!(!updates.service.handoff_quit());
        app.refresh_update_toast();
    });
    assert_eq!(rig.shown(), Some(ready()), "a cancelled restart keeps the update");
}

#[test]
fn not_now_hides_the_release_until_the_person_checks() {
    let mut rig = Rig::new(true, None);
    rig.until(&offer());
    rig.press("updates/later", 0.0);
    assert_eq!(rig.shown(), None);
    rig.poll();
    assert_eq!(rig.shown(), None);
    assert_eq!(rig.downloads(), 0);
    // From Settings, whose dialog is modal: the card above it must still take a press.
    rig.rt.update(|app, _| {
        app.open_settings();
        app.settings.as_mut().expect("settings").section = crate::settings::Section::Updates;
    });
    rig.press("settings/update/check", 2.0);
    rig.until(&offer());
    rig.press("updates/accept", 4.0);
    assert!(rig.rt.state.settings.is_some(), "pressing the card keeps Settings open");
    rig.until(&ready());
}

#[test]
fn a_failed_download_can_be_retried_or_dropped() {
    let mut rig = Rig::new(true, None);
    rig.until(&offer());
    *rig.platform.fails.lock().expect("fails") = Some("offline".into());
    rig.press("updates/accept", 0.0);
    while !matches!(rig.shown(), Some(Phase::Failed { .. })) {
        rig.wakes.recv_timeout(Duration::from_secs(5)).expect("the failure shows");
        rig.poll();
    }
    rig.press("updates/retry", 2.0);
    rig.until(&ready());
    assert_eq!(rig.downloads(), 2);

    let mut rig = Rig::new(true, None);
    rig.until(&offer());
    *rig.platform.fails.lock().expect("fails") = Some("offline".into());
    rig.press("updates/accept", 0.0);
    while !matches!(rig.shown(), Some(Phase::Failed { .. })) {
        rig.wakes.recv_timeout(Duration::from_secs(5)).expect("the failure shows");
        rig.poll();
    }
    rig.press("updates/close", 2.0);
    assert_eq!(rig.shown(), None);
    assert_eq!(rig.rt.state.updates.as_ref().expect("updates").consent.accepted(), None, "closing it takes the yes back");
}

#[test]
fn update_now_during_another_check_still_downloads() {
    let mut rig = Rig::new(true, None);
    rig.until(&offer());
    // The next wake is the new check's answer, given before the "yes" below.
    while rig.wakes.try_recv().is_ok() {}
    rig.rt.update(|app, tx| {
        let updates = app.updates.as_mut().expect("updates");
        updates.check();
        while updates.pending.is_some() {
            rig.wakes.recv_timeout(Duration::from_secs(5)).expect("check answers");
            if updates.consent.accepted().is_none() && updates.consent.offer().is_some() {
                updates.consent.accept("1.3.0");
            }
            updates.poll(tx);
            if updates.staged() {
                break;
            }
        }
    });
    rig.poll();
    assert_eq!(rig.shown(), Some(ready()));
}

#[test]
fn a_yes_covers_only_the_release_it_was_given_for() {
    // Another version or a rebuild turns up after 1.3.0 was downloaded.
    for latest in [("1.4.0", "b"), ("1.3.0", "b")] {
        let mut rig = Rig::new(true, None);
        rig.until(&offer());
        rig.press("updates/accept", 0.0);
        rig.until(&ready());
        *rig.platform.latest.lock().expect("latest") = latest;
        rig.rt.update(|app, tx| {
            let updates = app.updates.as_mut().expect("updates");
            let ticket = updates.service.check();
            while updates.service.take_answer(ticket).is_none() {
                rig.wakes.recv_timeout(Duration::from_secs(5)).expect("check answers");
                updates.poll(tx);
            }
            assert_eq!(updates.consent.offer().map(|o| o.version).as_deref(), Some(latest.0));
        });
        rig.poll();
        assert_eq!(rig.downloads(), 1, "{latest:?} was never accepted");
        assert_eq!(rig.shown(), Some(ready()), "the downloaded update stays ready");
    }

    // It replaces 1.3.0 between the offer and the press.
    let mut rig = Rig::new(true, None);
    rig.until(&offer());
    *rig.platform.latest.lock().expect("latest") = ("1.4.0", "b");
    rig.press("updates/accept", 0.0);
    rig.until(&Phase::Offer { version: "1.4.0".into(), page: None });
    assert_eq!(rig.downloads(), 0);
    rig.press("updates/accept", 2.0);
    rig.until(&Phase::Ready { version: "1.4.0".into() });
    assert_eq!(rig.downloads(), 1);
}

#[test]
fn turning_automatic_checks_off_is_saved() {
    let dir = tempfile::tempdir().expect("temporary profile");
    let mut app = App::init_at(dir.path().join("sheet.db"), true);
    assert!(app.prefs.automatic_updates);
    app.open_settings();
    app.settings.as_mut().expect("settings").section = crate::settings::Section::Updates;
    let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
    rt.frame(0.0);
    rt.frame(0.5);
    let (x, y) = rt.find("settings/update/automatic").expect("switch");
    rt.pointer_down(x, y);
    rt.frame(0.52);
    rt.pointer_up(x, y);
    rt.frame(0.54);
    assert!(!crate::settings::Prefs::load_at(&dir.path().join("settings.json")).automatic_updates);
}

fn staged_app(failed: Option<&str>) -> rune::Runtime<App> {
    let mut rig = Rig::new(false, failed);
    let consent = rig.rt.state.updates.as_ref().expect("updates").consent.clone();
    rig.rt.update(|app, _| {
        let updates = app.updates.as_mut().expect("updates");
        updates.pending = Some(updates.service.check());
    });
    while !rig.rt.state.updates.as_ref().expect("updates").staged() {
        rig.wakes.recv_timeout(Duration::from_secs(5)).expect("updater wake");
        rig.poll();
        rig.rt.update(|app, _| {
            let updates = app.updates.as_mut().expect("updates");
            // The first check may have answered before there was an offer to accept.
            if consent.accepted().is_none() && consent.accept("1.3.0") && updates.pending.is_none() {
                updates.pending = Some(updates.service.check());
            }
        });
    }
    rig.rt
}

#[test]
fn staging_clears_only_an_older_install_failure() {
    for (failed, still_failed) in [("1.2.9", false), ("1.3.0", true)] {
        let rt = staged_app(Some(failed));
        assert_eq!(rt.state.updates.as_ref().expect("updates").install_failed, still_failed);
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
        app.restart_to_update(tx);
        assert!(app.updates.as_ref().expect("updates").service.pending_quit_consent().is_none());
        assert!(app.update_toast.blocked.as_ref().expect("reason").contains("Conflict"));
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
        app.restart_to_update(tx);
        for (ed, text) in [(&*app.background[0], svg), (app.editor().expect("active"), "Local text")] {
            let draft = ed.canvas_text.as_ref().expect("preserved draft");
            assert_eq!(draft.edit.text, text);
            assert!(matches!(ed.doc.nodes.get(&draft.text), Some(Node::Text(t)) if t.text == "Agent text"));
        }
        assert!(app.updates.as_ref().expect("updates").service.pending_quit_consent().is_none());
    });
}
