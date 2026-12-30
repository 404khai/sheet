//! Pair a browser with this library at Sheet’s fixed web address.
mod view;
#[cfg(test)]
mod tests;

pub use view::{button, view};
use sheet_server::web::{Browser, CODE_TTL, HOST, Web, device_id};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use crate::App;

type Job<T> = Receiver<Result<T, String>>;

/// How long to wait before connecting again by itself.
const RETRY: f64 = 20.;

fn run<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Job<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || { let _ = tx.send(work()); });
    rx
}

fn result<T>(job: &Job<T>) -> Result<Option<T>, String> {
    match job.try_recv() {
        Ok(value) => value.map(Some),
        Err(TryRecvError::Empty) => Ok(None),
        Err(TryRecvError::Disconnected) => Err("The web version stopped unexpectedly. Try again.".into()),
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Offline(Vec<Browser>),
    Preparing(Job<Web>),
    Live(Web),
    Failed(String),
}

#[derive(Default, PartialEq)]
enum CodeStatus {
    #[default]
    Waiting,
    CheckConnection,
    Ready(u64),
}

#[derive(Default)]
pub struct Pairing {
    phase: Phase,
    shown: bool,
    angle: f32,
    /// When the address was copied, or that it couldn't be.
    copied: Option<Result<f64, ()>>,
    code_copy: Option<rune::SecretCopy>,
    copy_state: rune::SecretState,
    copied_until: Option<f64>,
    problem: Option<String>,
    /// The browsers and whether each is open, as last drawn.
    seen: Vec<(String, bool)>,
    code_status: CodeStatus,
    retry_at: Option<f64>,
}

impl Pairing {
    pub fn shown(&self) -> bool { self.shown }

    fn browsers(&self) -> Vec<Arc<Browser>> {
        if let Phase::Live(web) = &self.phase { web.browsers() } else { Vec::new() }
    }

    fn needed(app: &App) -> bool {
        app.db.as_ref().is_ok_and(Web::needed)
    }

    pub fn resume(app: &mut App) {
        if Self::needed(app) { Self::begin(app); }
    }

    fn open(app: &mut App) {
        app.pairing.shown = true;
        match &app.pairing.phase {
            Phase::Idle | Phase::Offline(_) | Phase::Failed(_) => Self::begin(app),
            Phase::Live(_) => app.pairing.renew(),
            _ => {}
        }
    }

    /// Hides the panel. The web version stays as it is, and the code on screen stops working.
    pub fn close(&mut self) {
        self.shown = false;
        self.problem = None;
        self.copied = None;
        self.clear_code_copy();
        if let Phase::Live(web) = &self.phase { web.end_code(); }
    }

    fn clear_code_copy(&mut self) {
        if let Some(copy) = self.code_copy.take() { copy.clear_now(); }
        self.copy_state = rune::SecretState::Pending;
        self.copied_until = None;
    }

    fn renew(&mut self) {
        self.clear_code_copy();
        self.code_status = CodeStatus::Waiting;
        if let Phase::Live(web) = &self.phase { self.problem = web.new_code().err(); }
    }

    fn copy_code(&mut self, code: &str, tx: &mut rune::Tx) {
        let Phase::Live(web) = &self.phase else { return };
        let Some((active, left)) = web.ready_code() else { return };
        if active != code { return; }
        self.copied = None;
        self.copied_until = None;
        self.copy_state = rune::SecretState::Pending;
        self.code_copy = Some(tx.copy_secret(active, left));
        tx.wake_after(Duration::ZERO);
    }

    fn poll_copy(&mut self, clock: f64, tx: &mut rune::Tx) -> bool {
        let Some(copy) = &self.code_copy else { return false };
        let state = copy.state();
        let changed = self.copy_state != state;
        if changed {
            self.copied_until = (state == rune::SecretState::Holding).then_some(clock + 1.5);
            self.copy_state = state;
        }
        if self.copy_state == rune::SecretState::Pending { tx.wake_after(Duration::from_millis(16)); }
        if let Some(until) = self.copied_until {
            if clock >= until {
                self.copied_until = None;
                return true;
            }
            tx.wake_at(until);
        }
        changed
    }

    fn remove(app: &mut App, id: &str) {
        match &mut app.pairing.phase {
            Phase::Live(web) => app.pairing.problem = web.remove(id).err(),
            Phase::Offline(browsers) => {
                let Ok(db) = &app.db else { return };
                match db.unpair_browser(id) {
                    Ok(()) => browsers.retain(|b| b.id != id),
                    Err(e) => app.pairing.problem = Some(e.to_string()),
                }
            }
            _ => {}
        }
    }

    fn begin(app: &mut App) {
        app.pairing.retry_at = None;
        if !Web::relay_enabled() {
            // Existing pairings can still be removed without starting a listener.
            let browsers = app.db.as_ref().map_err(Clone::clone)
                .and_then(|db| db.paired_browsers().map_err(|e| e.to_string()));
            app.pairing.phase = match browsers {
                Ok(list) => Phase::Offline(list.into_iter().map(Browser::from).collect()),
                Err(error) => Phase::Failed(error),
            };
            return;
        }
        let Some(path) = app.db.as_ref().ok().and_then(|db| db.database_path()).map(ToOwned::to_owned) else {
            app.pairing.phase = Phase::Failed("The design library is not open. Restart Sheet and try again.".into());
            return;
        };
        app.pairing.phase = Phase::Preparing(run(move || Web::hosted(&path)));
    }

    fn advance(&mut self, prefs: &crate::settings::Prefs, wake: Option<&Arc<dyn Fn() + Send + Sync>>) -> Result<bool, String> {
        match &mut self.phase {
            Phase::Preparing(job) => {
                let Some(web) = result(job)? else { return Ok(false) };
                if let Some(wake) = wake { web.on_pairing_change(wake.clone()); }
                web.set_appearance(prefs.accent.id(), prefs.language.id());
                self.phase = Phase::Live(web);
                if self.shown { self.renew(); }
            }
            Phase::Live(web) => {
                web.set_appearance(prefs.accent.id(), prefs.language.id());
                let mut changed = false;
                if self.shown {
                    let status = if let Some((_, left)) = web.ready_code() {
                        CodeStatus::Ready(left.as_secs().div_ceil(60))
                    } else {
                        match web.code() {
                            None if self.problem.is_none() => {
                                self.renew();
                                return Ok(true);
                            }
                            Some((_, left)) if !web.online() && CODE_TTL.saturating_sub(left) >= Duration::from_secs(3) => CodeStatus::CheckConnection,
                            _ => CodeStatus::Waiting,
                        }
                    };
                    changed = self.code_status != status;
                    self.code_status = status;
                }
                let seen: Vec<_> = web.browsers().iter().map(|b| (b.id.clone(), b.connected())).collect();
                changed |= seen != self.seen;
                self.seen = seen;
                return Ok(changed);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

pub fn poll(app: &mut App, clock: f64, tx: &mut rune::Tx) -> bool {
    if app.pairing.retry_at.is_some_and(|at| clock >= at) { Pairing::begin(app); }
    let pairing = &mut app.pairing;
    if let Some(at) = pairing.retry_at { tx.wake_at(at); }
    let copied = matches!(pairing.copied, Some(Ok(at)) if clock - at >= 2.);
    if copied { pairing.copied = None; }
    let busy = matches!(pairing.phase, Phase::Preparing(_));
    let animate = busy && pairing.shown;
    if busy {
        tx.wake_after(if animate { Duration::ZERO } else { Duration::from_millis(100) });
        pairing.angle = if animate { (tx.clock() % 0.85 / 0.85) as f32 * std::f32::consts::TAU } else { 0. };
    }
    let code_copy_changed = pairing.poll_copy(clock, tx);
    match pairing.advance(&app.prefs, app.save_wake.as_ref()) {
        Ok(changed) => {
            if matches!(pairing.phase, Phase::Live(_)) {
                tx.wake_after(Duration::from_millis(if pairing.shown { 500 } else { 2_000 }));
            }
            changed || animate || copied || code_copy_changed
        }
        Err(message) => {
            pairing.phase = Phase::Failed(message);
            if Pairing::needed(app) {
                app.pairing.retry_at = Some(clock + RETRY);
                tx.wake_at(clock + RETRY);
            }
            true
        }
    }
}

/// The panel as it is once the address is connected, for snapshots.
pub fn scene(app: &mut App) {
    let Some(path) = app.db.as_ref().ok().and_then(|db| db.database_path()).map(ToOwned::to_owned) else { return };
    match Web::start(&path, "localhost".into(), 0).and_then(|web| web.new_code().map(|()| web)) {
        Ok(web) => app.pairing = Pairing { phase: Phase::Live(web), shown: true, ..Pairing::default() },
        Err(e) => app.show_error(e),
    }
}

impl App {
    pub(crate) fn set_visibility(&mut self, id: &str, public: bool) {
        let Ok(db) = &self.db else { return };
        if public && !Web::relay_enabled() { return self.show_error(tr!("Web sharing is disabled.").into()); }
        if let Err(e) = db.set_public(id, public) { return self.show_error(e.to_string()); }
        if public && matches!(self.pairing.phase, Phase::Idle | Phase::Failed(_)) {
            Pairing::begin(self);
        }
    }

    pub(crate) fn design_link(&self, id: &str) -> Option<String> {
        if !Web::relay_enabled() { return None; }
        let device = device_id(self.db.as_ref().ok()?).ok()?;
        Some(format!("https://{HOST}/d/{device}/{id}"))
    }
}
