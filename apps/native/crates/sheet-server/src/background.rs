//! The server while Sheet's window is closed. It answers agents at the app's own address and keeps
//! paired browsers connected. The port decides who serves: the app asks this one to stop,
//! then takes the port, and starts another as it quits.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};

use super::*;
use crate::web::Web;

pub(crate) const STOP: &str = "/api/background/stop";
/// How long to wait for the app that started this to let go of the port.
const HANDOVER: Duration = Duration::from_secs(15);
/// How long calls already running may take to finish once the app wants the port.
const DRAIN: Duration = Duration::from_secs(1);
const TAKEOVER: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_secs(20);
/// Agents idle for longer than this open a new session.
const REMEMBER_MS: i64 = 7 * 24 * 60 * 60_000;

static CALLS: AtomicUsize = AtomicUsize::new(0);

/// A request being answered.
pub(crate) struct Call;

impl Call {
    pub(crate) fn begin() -> Call {
        CALLS.fetch_add(1, Ordering::AcqRel);
        Call
    }
}

impl Drop for Call {
    fn drop(&mut self) { CALLS.fetch_sub(1, Ordering::AcqRel); }
}

fn sessions_path(db: &Path) -> PathBuf { db.with_file_name("mcp-sessions.json") }

/// Whether an agent has ever worked in this library through its server.
pub fn used(db: &Path) -> bool { sessions_path(db).is_file() }

/// Keeps the open sessions for the next server, so agents carry on without reconnecting.
pub fn save_sessions(db: &Path, presence: &Presence) -> Result<(), String> {
    presence.sessions().map_or(Ok(()), |sessions| save(db, &sessions))
}

pub(crate) fn save(db: &Path, sessions: &Mutex<Sessions>) -> Result<(), String> {
    let path = sessions_path(db);
    let mut open: Vec<_> = {
        let sessions = sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.active.iter().filter(|(_, s)| matches!(s.participation, Participation::Established))
            .map(|(id, s)| (s.number, json!({ "id": id, "client": s.agent.kind.label(), "lastSeen": s.last_seen }))).collect()
    };
    if open.is_empty() && !path.exists() { return Ok(()); }
    open.sort_by_key(|(number, _)| *number);
    let list = Value::Array(open.into_iter().map(|(_, s)| s).collect());
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut file, list.to_string().as_bytes()).map_err(|e| e.to_string())?;
    file.persist(&path).map(drop).map_err(|e| e.to_string())
}

pub(crate) fn restore(db: &Path, sessions: &Mutex<Sessions>) {
    let Some(Value::Array(saved)) = std::fs::read(sessions_path(db)).ok().and_then(|b| serde_json::from_slice(&b).ok()) else { return };
    let now = sheet_db::now_ms();
    let mut sessions = sessions.lock().unwrap_or_else(|e| e.into_inner());
    for s in &saved {
        let (Some(id), Some(client), Some(last_seen)) = (s["id"].as_str(), s["client"].as_str(), s["lastSeen"].as_i64()) else { continue };
        if now.saturating_sub(last_seen) > REMEMBER_MS || sessions.active.contains_key(id) { continue; }
        sessions.add(id, AgentKind::from_client(client));
        if let Some(session) = sessions.active.get_mut(id) {
            session.participation = Participation::Established;
            session.last_seen = last_seen;
        }
    }
}

/// [`spawn`] for the app: a background server on the address gives it up first.
pub fn claim(addr: &str, db_path: PathBuf, presence: Presence) -> Result<SocketAddr, ServeError> {
    let busy = match spawn(addr, db_path.clone(), presence.clone()) {
        Err(e @ ServeError::Bind { .. }) => e,
        other => return other,
    };
    if !ask_to_stop(addr) { return Err(busy); }
    let until = Instant::now() + TAKEOVER;
    loop {
        match spawn(addr, db_path.clone(), presence.clone()) {
            Err(ServeError::Bind { .. }) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            other => return other,
        }
    }
}

fn ask_to_stop(addr: &str) -> bool {
    if !addr.parse::<SocketAddr>().is_ok_and(|a| a.ip().is_loopback()) { return false; }
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(3)).redirects(0).try_proxy_from_env(false).build();
    agent.post(&format!("http://{addr}{STOP}")).call().is_ok()
}

/// `sheet mcp --background`: serves until the app asks for the address.
pub(crate) fn run(path: PathBuf) -> i32 {
    let addr = std::env::var("SHEET_MCP_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.into());
    let (stop, stopped) = sync_channel(1);
    let until = Instant::now() + HANDOVER;
    let bound = loop {
        match serve(&addr, path.clone(), Presence::default(), Some(stop.clone())) {
            Ok(bound) => break bound,
            Err(ServeError::Bind { .. }) if Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                eprintln!("[sheet-mcp] {e}");
                return 1;
            }
        }
    };
    eprintln!("[sheet-mcp] background MCP on http://{bound}/mcp, database {}", path.display());
    let _projects = sheet_db::repository::projects::SyncWorker::start(&path)
        .inspect_err(|e| eprintln!("[sheet-mcp] project folders are not syncing ({e})"));
    let library = path.clone();
    if let Err(e) = std::thread::Builder::new().name("sheet-browsers".into()).spawn(move || connect_browsers(&library)) {
        eprintln!("[sheet-mcp] paired browsers are not connected ({e})");
    }
    let _ = stopped.recv();
    let until = Instant::now() + DRAIN;
    while CALLS.load(Ordering::Acquire) > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    0
}

fn connect_browsers(path: &Path) {
    if !Db::open_worker(path).is_ok_and(|db| Web::needed(&db)) { return; }
    let web = loop {
        match Web::hosted(path) {
            Ok(web) => break web,
            Err(e) => eprintln!("[sheet-mcp] paired browsers are not connected ({e})"),
        }
        std::thread::sleep(RETRY);
    };
    let prefs: Value = std::fs::read(path.with_file_name("settings.json")).ok()
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    web.set_appearance(prefs["accent"].as_str().unwrap_or_default(), prefs["language"].as_str().unwrap_or_default());
    loop { std::thread::park(); }
}

pub(crate) type Stop = SyncSender<()>;
