//! Live tabs share one verified domain and connector. Each owns only its link.
//! The final tab releases the connector, leaving the domain ready for next time.
mod cloudflare;
mod view;
#[cfg(test)]
mod tests;

pub use view::{button, panel};
use cloudflare::{Choices, Connector, Prepared, Saved, Site};
use sheet_server::share::{Guest, Link, Target, Viewer};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use rune::time::Instant;

use crate::{App, editor::Editor};

type Job<T> = Receiver<Result<T, String>>;

fn run<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Job<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || { let _ = tx.send(work()); });
    rx
}

fn result<T>(job: &Job<T>) -> Result<Option<T>, String> {
    match job.try_recv() {
        Ok(value) => value.map(Some),
        Err(TryRecvError::Empty) => Ok(None),
        Err(TryRecvError::Disconnected) => Err("Sharing stopped unexpectedly. Please try again.".into()),
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Discovering(Job<Choices>),
    Choose(Choices, Option<usize>),
    Saved(Saved),
    Reuse(Arc<Connection>),
    Preparing(Job<Prepared>),
    SettingUp(Job<Prepared>),
    Connecting(Arc<Connection>, Job<()>),
    Live(Box<Session>),
    Failed(String),
}

struct Connection {
    connector: Option<Mutex<Connector>>,
    viewer: Viewer,
}

impl Connection {
    fn check(&self) -> Result<(), String> {
        if self.connector.as_ref().is_some_and(|c| !c.lock().unwrap_or_else(|e| e.into_inner()).running()) {
            return Err("cloudflared stopped. Check your network and Cloudflare login, then retry.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LivePanel {
    Started(Instant),
    Compact,
    Expanded,
}

struct Session {
    link: Link,
    connection: Arc<Connection>,
    guests: Vec<Guest>,
    panel: LivePanel,
    copy: Option<(Instant, Result<(), ()>)>,
    presence_checked: Instant,
    checked: Instant,
}

#[derive(Default)]
pub struct Sharing {
    phase: Phase,
    angle: f32,
    subdomain: rune::TextEdit,
    zone: Option<String>,
    /// Whether the next link lets guests edit.
    edit: bool,
}

impl Sharing {
    pub fn live(&self) -> bool { matches!(self.phase, Phase::Live(_)) }

    pub fn dismiss(&mut self) -> bool {
        match &mut self.phase {
            Phase::Idle => return false,
            Phase::Live(session) => {
                if session.panel == LivePanel::Compact { return false; }
                session.panel = LivePanel::Compact;
                session.copy = None;
            }
            _ => *self = Self::default(),
        }
        true
    }

    fn begin(app: &mut App, use_saved: bool) {
        let connection = app.background.iter().find_map(|ed| match &ed.sharing.phase {
            Phase::Live(session) => Some(session.connection.clone()),
            _ => None,
        });
        app.with_editor(|ed, db| {
            // Opening Share for a configured library is entirely local, even
            // after a restart. Only first use and Change need CLI discovery.
            let saved = db.database_path().filter(|_| use_saved && connection.is_none())
                .and_then(|path| Saved::read(path, &ed.design.id));
            let address = saved.as_ref().and_then(|s| s.host.split_once('.'));
            let prefix = address.map(|(prefix, _)| prefix)
                .or_else(|| (!use_saved && !ed.sharing.subdomain.text.is_empty()).then_some(ed.sharing.subdomain.text.as_str()))
                .unwrap_or("sheet");
            let mut subdomain = rune::TextEdit::new(prefix);
            subdomain.set_selection(0, subdomain.text.len());
            ed.sharing = Self {
                edit: ed.sharing.edit,
                angle: 0.,
                subdomain,
                zone: address.map(|(_, zone)| zone.to_owned()).or_else(|| ed.sharing.zone.take()),
                phase: match (connection, saved) {
                    (Some(c), _) => Phase::Reuse(c),
                    (_, Some(saved)) => Phase::Saved(saved),
                    _ => Phase::Discovering(run(cloudflare::discover)),
                },
            };
        });
    }

    fn submit(app: &mut App) {
        app.with_editor(|ed, db| {
            let share = &mut ed.sharing;
            let site = match &share.phase {
                Phase::Reuse(c) => {
                    let result = db.database_path().map_or(Ok(()), |path| Saved::remember_live(path, &ed.design.id, c.viewer.host()));
                    share.phase = result.and_then(|_| share.issue(c.clone(), db, &ed.design.id, &ed.page)).unwrap_or_else(Phase::Failed);
                    return;
                }
                Phase::Choose(Choices::Accounts(items), Some(i)) => {
                    let Some(account) = items.get(*i).cloned() else { return };
                    share.phase = Phase::Discovering(run(move || cloudflare::list(account)));
                    return;
                }
                Phase::Choose(Choices::Domains(account, sites), Some(i)) => {
                    let Some(zone) = sites.get(*i) else { return };
                    let Ok(domain) = zone.address(&share.subdomain.text) else { return };
                    share.zone = Some(zone.name.clone());
                    Site::Setup(account.clone(), domain)
                }
                Phase::Saved(saved) => Site::Reuse(saved.clone()),
                _ => return,
            };
            let Some(path) = db.database_path().map(|p| p.to_owned()) else {
                share.phase = Phase::Failed("Save the design to your local library before sharing.".into());
                return;
            };
            let setup = matches!(site, Site::Setup(..));
            let design = ed.design.id.clone();
            let job = run(move || cloudflare::prepare(&path, &design, site));
            share.phase = if setup { Phase::SettingUp(job) } else { Phase::Preparing(job) };
        });
    }

    fn issue(&self, connection: Arc<Connection>, db: &sheet_db::Db, id: &str, page: &sheet_model::PageId) -> Result<Phase, String> {
        connection.check()?;
        if !matches!(db.live_design_revision(id), Ok(Some(_))) {
            return Err("This design is no longer available. Reopen the design and retry.".into());
        }
        let target = Target { design: id.into(), page: page.clone() };
        let link = if self.edit { connection.viewer.share_editing(target)? } else { connection.viewer.share(target)? };
        let now = Instant::now();
        Ok(Phase::Live(Box::new(Session {
            link, connection, guests: vec![], panel: LivePanel::Started(now), copy: None,
            presence_checked: now, checked: now,
        })))
    }

    fn advance(&mut self, db: &sheet_db::Db, id: &str, page: &sheet_model::PageId, accent: crate::theme::Accent) -> Result<bool, String> {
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
                let Some(Prepared { viewer, connector }) = result(job)? else { return Ok(false) };
                let connector = connector.map(Connector::launch).transpose()?.map(Mutex::new);
                let connection = Arc::new(Connection { viewer, connector });
                let domain = connection.viewer.host().to_owned();
                let probe = connection.viewer.probe().to_owned();
                let fresh = matches!(self.phase, Phase::SettingUp(_));
                let weak = Arc::downgrade(&connection);
                let verify = run(move || cloudflare::verify(&domain, &probe, fresh, || weak.strong_count() > 0));
                self.phase = Phase::Connecting(connection, verify);
            }
            Phase::Connecting(connection, job) => {
                connection.check()?;
                if result(job)?.is_none() { return Ok(false); }
                let c = connection.clone();
                self.phase = self.issue(c, db, id, page)?;
            }
            Phase::Live(session) => {
                let mut changed = false;
                // Canvas input can run this at display rate. Read presence only on its heartbeat.
                if session.presence_checked.elapsed() >= Duration::from_millis(500) {
                    session.connection.viewer.set_accent(accent.id());
                    let guests = session.link.guests();
                    changed = session.guests != guests;
                    session.guests = guests;
                    session.presence_checked = Instant::now();
                }
                if session.checked.elapsed() > Duration::from_secs(2) {
                    session.connection.check()?;
                    if !matches!(db.live_design_revision(id), Ok(Some(_))) {
                        return Err("The shared design is unavailable. Sharing has stopped.".into());
                    }
                    session.checked = Instant::now();
                }
                if matches!(session.panel, LivePanel::Started(at) if at.elapsed() >= Duration::from_secs(2)) {
                    session.panel = LivePanel::Compact;
                    changed = true;
                }
                if matches!(session.copy, Some((at, Ok(()))) if at.elapsed() >= Duration::from_secs(2)) {
                    session.copy = None;
                    changed = true;
                }
                return Ok(changed);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn retry(app: &mut App) {
        // An unsuccessful address change may have left the previous default
        // intact. Never silently start a different address on retry.
        let requested = app.editor().and_then(|ed| {
            let share = &ed.sharing;
            Some(format!("{}.{}", share.subdomain.text.trim().to_ascii_lowercase(), share.zone.as_ref()?))
        });
        Self::begin(app, true);
        if let Some(ed) = app.editor() && let Phase::Saved(saved) = &ed.sharing.phase
            && Some(&saved.host) == requested.as_ref() {
            Self::submit(app);
        }
    }

    /// Sends guests what the canvas shows, once per change, while a drag is still going too.
    pub fn show(ed: &Editor) {
        if let Phase::Live(session) = &ed.sharing.phase {
            session.link.show(ed.revision(), &ed.doc, || ed.dragged(), ed.drag_live.get());
        }
    }

    pub fn poll(ed: &mut Editor, db: &sheet_db::Db, tx: &mut rune::Tx, accent: crate::theme::Accent, visible: bool) -> bool {
        Self::show(ed);
        let sharing = &mut ed.sharing;
        let busy = matches!(sharing.phase, Phase::Discovering(_) | Phase::Preparing(_) | Phase::SettingUp(_) | Phase::Connecting(..));
        let animate = busy && visible && !ed.agent_motion.reduced.get();
        if busy {
            tx.wake_after(if animate { Duration::ZERO } else { Duration::from_millis(100) });
            sharing.angle = if animate { (tx.clock() % 0.85 / 0.85) as f32 * std::f32::consts::TAU } else { 0. };
        }
        match sharing.advance(db, &ed.design.id, &ed.page, accent) {
            Ok(changed) => {
                if sharing.live() {
                    tx.wake_after(Duration::from_millis(500));
                }
                if changed && visible && let Phase::Choose(Choices::Domains(..), selected) = &sharing.phase {
                    if tx.focused().is_none_or(|key| key.starts_with("share/")) {
                        tx.focus("share/subdomain", false);
                    }
                    if let Some(i) = selected { tx.scroll_to_instant("share/options", 0., *i as f32 * 36.); }
                }
                changed || animate
            }
            Err(message) => {
                sharing.phase = Phase::Failed(message);
                true
            }
        }
    }
}
