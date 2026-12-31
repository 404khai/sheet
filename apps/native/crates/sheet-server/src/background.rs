//! The server while Sheet's window is closed. It answers agents at the app's own address and keeps
//! paired browsers connected. The port decides who serves: the app asks this one to stop,
//! then takes the port, and starts another as it quits.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::Condvar;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::*;
use crate::web::Web;

pub(crate) const STOP: &str = "/api/background/stop";
pub(crate) const LIBRARY_HEADER: &str = "X-Sheet-Library";
/// How long to wait for the app that started this to let go of the port.
const HANDOVER: Duration = Duration::from_secs(15);
/// How long calls already running may take to finish once the app wants the port.
pub(crate) const DRAIN: Duration = Duration::from_secs(1);
const TAKEOVER: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_secs(20);
/// Agents idle for longer than this open a new session.
const REMEMBER_MS: i64 = 7 * 24 * 60 * 60_000;

/// Tracks an in-flight request on a server instance.
pub(crate) struct InFlight<'a>(&'a AtomicUsize);

impl<'a> InFlight<'a> {
    pub(crate) fn begin(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self(counter)
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}

/// Stable identifier for a library database, used to ensure a takeover only stops the same library.
pub(crate) fn library_id(db: &Path) -> String {
    let resolved = std::fs::canonicalize(db).unwrap_or_else(|_| db.to_path_buf());
    format!("{:x}", Sha256::digest(resolved.as_os_str().as_encoded_bytes()))
}

pub(crate) fn sessions_path(db: &Path) -> PathBuf {
    match db.file_name().and_then(|n| n.to_str()) {
        Some(name) if name != "sheet.db" => db.with_file_name(format!("mcp-sessions-{name}.json")),
        _ => db.with_file_name("mcp-sessions.json"),
    }
}

/// Whether an agent has ever worked in this library through its server.
pub fn used(db: &Path) -> bool { sessions_path(db).is_file() }

/// Stops admitting requests on the app's server, drains in-flight calls, saves sessions, and
/// releases the port so the background server can take over cleanly.
pub fn shutdown_and_save(db: &Path, presence: &Presence) -> Result<(), String> {
    if let Some(handle) = presence.take_server() {
        handle.finish()
    } else {
        save_sessions(db, presence)
    }
}

/// Keeps the open sessions for the next server, so agents carry on without reconnecting.
pub fn save_sessions(db: &Path, presence: &Presence) -> Result<(), String> {
    presence.sessions().map_or(Ok(()), |sessions| save(db, &sessions))
}

pub(crate) fn save(db: &Path, sessions: &Mutex<Sessions>) -> Result<(), String> {
    let path = sessions_path(db);
    let mut open: Vec<_> = {
        let sessions = sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.active.iter().filter(|(_, s)| matches!(s.participation, Participation::Established))
            .map(|(id, s)| (s.number, json!({ "id": id, "client": s.agent.kind.label(), "lastSeen": s.last_seen, "chat": s.agent.chat }))).collect()
    };
    if open.is_empty() && !path.exists() { return Ok(()); }
    open.sort_by_key(|(number, _)| *number);
    let list = Value::Array(open.into_iter().map(|(_, s)| s).collect());
    let write = || -> Result<(), String> {
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut file, list.to_string().as_bytes()).map_err(|e| e.to_string())?;
        file.persist(&path).map(drop).map_err(|e| e.to_string())
    };
    write().inspect_err(|_| { let _ = std::fs::write(&path, "[]"); })
}

pub(crate) fn restore(db: &Path, sessions: &Mutex<Sessions>) {
    let path = sessions_path(db);
    let Some(Value::Array(saved)) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()) else { return };
    // Consume the snapshot once loaded so a crash or failed save can never revive a deleted session.
    let _ = std::fs::write(&path, "[]");
    let now = sheet_db::now_ms();
    let mut sessions = sessions.lock().unwrap_or_else(|e| e.into_inner());
    for s in &saved {
        let (Some(id), Some(client), Some(last_seen)) = (s["id"].as_str(), s["client"].as_str(), s["lastSeen"].as_i64()) else { continue };
        if now.saturating_sub(last_seen) > REMEMBER_MS || sessions.active.contains_key(id) { continue; }
        // Old snapshots lack the optional field. Refuse a damaged tag
        // rather than restoring the session as an unscoped writer.
        let chat = match &s["chat"] {
            Value::Null => None,
            Value::String(tag) if valid_chat_tag(tag) => Some(tag.as_str()),
            _ => continue,
        };
        sessions.add_with_chat(id, AgentKind::from_client(client), chat);
        if let Some(session) = sessions.active.get_mut(id) {
            session.participation = Participation::Established;
            session.last_seen = last_seen;
        }
    }
}

/// [`spawn`] for the app: a background server on the address gives it up first if it serves the same library.
pub fn claim(addr: &str, db_path: PathBuf, presence: Presence) -> Result<SocketAddr, ServeError> {
    let busy = match spawn(addr, db_path.clone(), presence.clone()) {
        Err(e @ ServeError::Bind { .. }) => e,
        other => return other,
    };
    if !ask_to_stop(addr, &db_path) { return Err(busy); }
    let until = Instant::now() + TAKEOVER;
    loop {
        match spawn(addr, db_path.clone(), presence.clone()) {
            Err(ServeError::Bind { .. }) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            other => return other,
        }
    }
}

/// Asks a running background server for `db_path` on `addr` to stop.
pub fn stop_existing(addr: &str, db_path: &Path) -> bool {
    ask_to_stop(addr, db_path)
}

fn ask_to_stop(addr: &str, db_path: &Path) -> bool {
    use std::net::ToSocketAddrs;
    let Ok(addrs) = addr.to_socket_addrs() else { return false };
    let id = library_id(db_path);
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(3)).redirects(0).try_proxy_from_env(false).build();
    addrs.filter(|a| a.ip().is_loopback()).any(|sock| {
        agent.post(&format!("http://{sock}{STOP}"))
            .set(LIBRARY_HEADER, &id)
            .call().is_ok()
    })
}

/// `sheet mcp --background`: serves until the app asks for the address.
pub(crate) fn run(path: PathBuf, addr: &str) -> i32 {
    let settings = path.with_file_name("settings.json");
    let (stop, stopped) = sync_channel(1);
    let until = Instant::now() + HANDOVER;
    let (bound, handle, prefs) = loop {
        // Sheet can disable background access while a login launch waits for the port.
        let prefs: Value = std::fs::read(&settings).ok()
            .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if prefs["backgroundAgents"].as_bool() == Some(false) {
            return 0;
        }
        match serve(addr, path.clone(), Presence::default(), Some(stop.clone())) {
            Ok((bound, handle)) => break (bound, handle, prefs),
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
    let web_stop = Arc::new((Mutex::new(false), Condvar::new()));
    let library = path.clone();
    let web_gate = web_stop.clone();
    let browsers = std::thread::Builder::new().name("sheet-browsers".into())
        .spawn(move || connect_browsers(&library, &web_gate, &prefs))
        .inspect_err(|e| eprintln!("[sheet-mcp] paired browsers are not connected ({e})"))
        .ok();
    let _ = stopped.recv();
    {
        let mut done = web_stop.0.lock().unwrap_or_else(|e| e.into_inner());
        *done = true;
        web_stop.1.notify_all();
    }
    if let Some(thread) = browsers {
        let _ = thread.join();
    }
    if let Err(e) = handle.finish() {
        eprintln!("[sheet-mcp] agents will have to reconnect ({e})");
    }
    0
}

fn connect_browsers(path: &Path, stop: &(Mutex<bool>, Condvar), prefs: &Value) {
    if !Db::open_worker(path).is_ok_and(|db| Web::needed(&db)) { return; }
    let web = loop {
        if *stop.0.lock().unwrap_or_else(|e| e.into_inner()) { return; }
        match Web::hosted(path) {
            Ok(web) => break web,
            Err(e) => eprintln!("[sheet-mcp] paired browsers are not connected ({e})"),
        }
        let done = stop.0.lock().unwrap_or_else(|e| e.into_inner());
        let (done, _) = stop.1.wait_timeout_while(done, RETRY, |done| !*done).unwrap_or_else(|e| e.into_inner());
        if *done { return; }
    };
    web.set_appearance(prefs["accent"].as_str().unwrap_or_default(), prefs["language"].as_str().unwrap_or_default());
    let done = stop.0.lock().unwrap_or_else(|e| e.into_inner());
    drop(stop.1.wait_while(done, |done| !*done));
    drop(web);
}

pub(crate) type Stop = SyncSender<()>;
