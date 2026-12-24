//! The web version: which address it has, whether it is on, and pairing browsers with it. It is
//! served from this computer through the owner's own Cloudflare tunnel, and comes back by itself
//! when Sheet opens again.
mod cloudflare;
mod view;
#[cfg(test)]
mod tests;

pub use view::{button, view};
use cloudflare::{Choices, Connector, Prepared, Saved, Site};
use sheet_server::web::{Browser, Web};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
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
    Discovering(Job<Choices>),
    Choose(Choices, Option<usize>),
    Preparing(Job<Prepared>),
    SettingUp(Job<Prepared>),
    Connecting(Arc<Connection>, Job<()>),
    Live(Arc<Connection>),
    Failed(String),
}

struct Connection {
    connector: Option<Mutex<Connector>>,
    web: Web,
}

impl Connection {
    fn check(&self) -> Result<(), String> {
        if self.connector.as_ref().is_some_and(|c| !c.lock().unwrap_or_else(|e| e.into_inner()).running()) {
            return Err("cloudflared stopped. Check your network and Cloudflare login, then retry.".into());
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Pairing {
    phase: Phase,
    shown: bool,
    angle: f32,
    subdomain: rune::TextEdit,
    zone: Option<String>,
    /// When the address was copied, or that it couldn't be.
    copied: Option<Result<f64, ()>>,
    problem: Option<String>,
    /// The browsers and whether each is open, as last drawn.
    seen: Vec<(String, bool)>,
    checked: f64,
    retry_at: Option<f64>,
}

impl Pairing {
    pub fn shown(&self) -> bool { self.shown }

    fn browsers(&self) -> Vec<Arc<Browser>> {
        if let Phase::Live(connection) = &self.phase { connection.web.browsers() } else { Vec::new() }
    }

    /// Turns the web version on at launch when some browser is paired with it.
    pub fn resume(app: &mut App) {
        let Ok(db) = &app.db else { return };
        let paired = db.paired_browsers().is_ok_and(|b| !b.is_empty());
        if paired && db.database_path().and_then(Saved::read).is_some_and(|s| s.on) { Self::begin(app); }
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
        match &self.phase {
            Phase::Live(connection) => connection.web.end_code(),
            Phase::Discovering(_) | Phase::Choose(..) => self.phase = Phase::Idle,
            _ => {}
        }
    }

    fn cancel(&mut self) {
        self.close();
        self.phase = Phase::Idle;
        self.retry_at = None;
    }

    fn renew(&mut self) {
        if let Phase::Live(connection) = &self.phase { self.problem = connection.web.new_code().err(); }
    }

    fn remove(&mut self, id: &str) {
        if let Phase::Live(connection) = &self.phase { self.problem = connection.web.remove(id).err(); }
    }

    fn turn_off(app: &mut App) {
        let saved = app.db.as_ref().ok().and_then(|db| db.database_path()).and_then(|path| Some((path, Saved::read(path)?)));
        if let Some((path, saved)) = saved && let Err(e) = (Saved { on: false, ..saved }).save(path) {
            app.pairing.problem = Some(e);
            return;
        }
        app.pairing.cancel();
    }

    /// Connects the saved address, or looks for the domains there are to choose from.
    fn begin(app: &mut App) {
        let Some(path) = app.db.as_ref().ok().and_then(|db| db.database_path()).map(ToOwned::to_owned) else {
            app.pairing.phase = Phase::Failed("The design library is not open. Restart Sheet and try again.".into());
            return;
        };
        app.pairing.retry_at = None;
        match Saved::read(&path) {
            Some(saved) => app.pairing.phase = Phase::Preparing(run(move || cloudflare::prepare(&path, Site::Reuse(saved)))),
            None => Self::choose(app),
        }
    }

    fn choose(app: &mut App) {
        let saved = app.db.as_ref().ok().and_then(|db| db.database_path()).and_then(Saved::read);
        let address = saved.as_ref().and_then(|s| s.host.split_once('.'));
        let pairing = &mut app.pairing;
        pairing.shown = true;
        pairing.retry_at = None;
        pairing.subdomain = rune::TextEdit::new(address.map_or("sheet", |(prefix, _)| prefix));
        pairing.subdomain.set_selection(0, pairing.subdomain.text.len());
        pairing.zone = address.map(|(_, zone)| zone.to_owned());
        pairing.phase = Phase::Discovering(run(cloudflare::discover));
    }

    fn submit(app: &mut App) {
        let pairing = &mut app.pairing;
        match &pairing.phase {
            Phase::Choose(Choices::Accounts(items), Some(i)) => {
                let Some(account) = items.get(*i).cloned() else { return };
                pairing.phase = Phase::Discovering(run(move || cloudflare::list(account)));
            }
            Phase::Choose(Choices::Domains(account, sites), Some(i)) => {
                let Some(zone) = sites.get(*i) else { return };
                let Ok(domain) = zone.address(&pairing.subdomain.text) else { return };
                let Some(path) = app.db.as_ref().ok().and_then(|db| db.database_path()).map(ToOwned::to_owned) else { return };
                pairing.zone = Some(zone.name.clone());
                let account = account.clone();
                pairing.phase = Phase::SettingUp(run(move || cloudflare::prepare(&path, Site::Setup(account, domain))));
            }
            _ => {}
        }
    }

    fn advance(&mut self, clock: f64, accent: crate::theme::Accent) -> Result<bool, String> {
        match &mut self.phase {
            Phase::Discovering(job) => {
                let Some(choices) = result(job)? else { return Ok(false) };
                let selected = match &choices {
                    Choices::Domains(_, sites) => sites.iter().position(|s| Some(&s.name) == self.zone.as_ref())
                        .or_else(|| (sites.len() == 1).then_some(0)),
                    Choices::Accounts(_) => None,
                };
                self.phase = Phase::Choose(choices, selected);
            }
            Phase::Preparing(job) | Phase::SettingUp(job) => {
                let Some(Prepared { web, connector }) = result(job)? else { return Ok(false) };
                let connector = connector.map(Connector::launch).transpose()?.map(Mutex::new);
                let connection = Arc::new(Connection { web, connector });
                let (host, probe) = (connection.web.host().to_owned(), connection.web.probe().to_owned());
                let fresh = matches!(self.phase, Phase::SettingUp(_));
                let weak = Arc::downgrade(&connection);
                let verify = run(move || cloudflare::verify(&host, &probe, fresh, || weak.strong_count() > 0));
                self.phase = Phase::Connecting(connection, verify);
            }
            Phase::Connecting(connection, job) => {
                connection.check()?;
                if result(job)?.is_none() { return Ok(false); }
                self.phase = Phase::Live(connection.clone());
            }
            Phase::Live(connection) => {
                connection.web.set_accent(accent.id());
                let mut changed = false;
                if clock - self.checked >= 1. {
                    connection.check()?;
                    self.checked = clock;
                    // The minutes left on the code move too.
                    changed = self.shown;
                }
                if self.shown && self.problem.is_none() && connection.web.code().is_none() {
                    self.problem = connection.web.new_code().err();
                    changed = true;
                }
                let seen: Vec<_> = connection.web.browsers().iter().map(|b| (b.id.clone(), b.connected())).collect();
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
    let accent = app.prefs.accent;
    let pairing = &mut app.pairing;
    if let Some(at) = pairing.retry_at { tx.wake_at(at); }
    let copied = matches!(pairing.copied, Some(Ok(at)) if clock - at >= 2.);
    if copied { pairing.copied = None; }
    let busy = matches!(pairing.phase, Phase::Discovering(_) | Phase::Preparing(_) | Phase::SettingUp(_) | Phase::Connecting(..));
    let animate = busy && pairing.shown;
    if busy {
        tx.wake_after(if animate { Duration::ZERO } else { Duration::from_millis(100) });
        pairing.angle = if animate { (tx.clock() % 0.85 / 0.85) as f32 * std::f32::consts::TAU } else { 0. };
    }
    match pairing.advance(clock, accent) {
        Ok(changed) => {
            if matches!(pairing.phase, Phase::Live(_)) { tx.wake_after(Duration::from_millis(if pairing.shown { 500 } else { 2_000 })); }
            if changed && pairing.shown && let Phase::Choose(Choices::Domains(..), selected) = &pairing.phase {
                tx.focus("pair/subdomain", false);
                if let Some(i) = selected { tx.scroll_to_instant("pair/options", 0., *i as f32 * 36.); }
            }
            changed || animate || copied
        }
        Err(message) => {
            // A browser that is already paired waits for this computer to come back.
            let returns = matches!(pairing.phase, Phase::Live(_) | Phase::Preparing(_) | Phase::Connecting(..));
            pairing.phase = Phase::Failed(message);
            if returns && app.db.as_ref().is_ok_and(|db| db.paired_browsers().is_ok_and(|b| !b.is_empty())) {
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
    match Web::start(&path, "sheet.example.com".into(), 0).and_then(|web| web.new_code().map(|()| web)) {
        Ok(web) => app.pairing = Pairing { phase: Phase::Live(Arc::new(Connection { connector: None, web })), shown: true, ..Pairing::default() },
        Err(e) => app.show_error(e),
    }
}
