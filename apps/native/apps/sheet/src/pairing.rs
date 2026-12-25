//! Pair a browser with this library at Sheet’s fixed web address.
mod view;
#[cfg(test)]
mod tests;

pub use view::{button, view};
use sheet_server::web::{Browser, HOST, Web, device_id};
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
    Preparing(Job<Web>),
    Live(Web),
    Failed(String),
}

#[derive(Default)]
pub struct Pairing {
    phase: Phase,
    shown: bool,
    angle: f32,
    /// When the address was copied, or that it couldn't be.
    copied: Option<Result<f64, ()>>,
    code_copy: Option<rune::SecretCopy>,
    problem: Option<String>,
    /// The browsers and whether each is open, as last drawn.
    seen: Vec<(String, bool)>,
    checked: f64,
    retry_at: Option<f64>,
}

impl Pairing {
    pub fn shown(&self) -> bool { self.shown }

    fn browsers(&self) -> Vec<Arc<Browser>> {
        if let Phase::Live(web) = &self.phase { web.browsers() } else { Vec::new() }
    }

    fn needed(app: &App) -> bool {
        app.db.as_ref().is_ok_and(|db| db.paired_browsers().is_ok_and(|b| !b.is_empty())
            || db.pending_web_removal().is_ok_and(|id| id.is_some())
            || db.public_designs().is_ok_and(|ids| !ids.is_empty()))
    }

    pub fn resume(app: &mut App) {
        if Self::needed(app) { Self::begin(app); }
    }

    fn open(app: &mut App) {
        app.pairing.shown = true;
        match &app.pairing.phase {
            Phase::Idle | Phase::Failed(_) => Self::begin(app),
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
    }

    fn renew(&mut self) {
        self.issue(false);
    }

    fn issue(&mut self, sync: bool) {
        self.clear_code_copy();
        if let Phase::Live(web) = &self.phase { self.problem = web.new_code_with_sync(sync).err(); }
    }

    fn remove(&mut self, id: &str) {
        if let Phase::Live(web) = &self.phase { self.problem = web.remove(id).err(); }
    }

    fn begin(app: &mut App) {
        let Some(path) = app.db.as_ref().ok().and_then(|db| db.database_path()).map(ToOwned::to_owned) else {
            app.pairing.phase = Phase::Failed("The design library is not open. Restart Sheet and try again.".into());
            return;
        };
        app.pairing.retry_at = None;
        app.pairing.phase = Phase::Preparing(run(move || Web::hosted(&path)));
    }

    fn advance(&mut self, clock: f64, prefs: &crate::settings::Prefs) -> Result<bool, String> {
        match &mut self.phase {
            Phase::Preparing(job) => {
                let Some(web) = result(job)? else { return Ok(false) };
                web.set_appearance(prefs.accent.id(), prefs.language.id());
                self.phase = Phase::Live(web);
                if self.shown { self.renew(); }
            }
            Phase::Live(web) => {
                web.set_appearance(prefs.accent.id(), prefs.language.id());
                let mut changed = false;
                if clock - self.checked >= 1. {
                    self.checked = clock;
                    // The minutes left on the code move too.
                    changed = self.shown;
                }
                if self.shown && self.problem.is_none() && web.code().is_none() {
                    self.renew();
                    return Ok(true);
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
    match pairing.advance(clock, &app.prefs) {
        Ok(changed) => {
            if matches!(pairing.phase, Phase::Live(_)) { tx.wake_after(Duration::from_millis(if pairing.shown { 500 } else { 2_000 })); }
            changed || animate || copied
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
        if let Err(e) = db.set_public(id, public) { return self.show_error(e.to_string()); }
        if public && matches!(self.pairing.phase, Phase::Idle | Phase::Failed(_)) {
            Pairing::begin(self);
        }
    }

    pub(crate) fn design_link(&self, id: &str) -> Option<String> {
        let device = device_id(self.db.as_ref().ok()?).ok()?;
        Some(format!("https://{HOST}/d/{device}/{id}"))
    }
}
