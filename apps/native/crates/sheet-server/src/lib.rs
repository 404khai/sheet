//! Sheet's local server in Rust: MCP over Streamable HTTP (stateless JSON responses) on the
//! loopback interface, plus health, asset, and hand-off routes. Every tool runs against the same
//! SQLite file the editor uses; the editor sees agent writes by watching revisions.

#![forbid(unsafe_code)]
// Presence is shared whole, though only a server fills it.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

#[cfg(not(target_arch = "wasm32"))]
pub mod background;
#[cfg(not(target_arch = "wasm32"))]
mod budget;
#[cfg(not(target_arch = "wasm32"))]
mod canvas_layout;
#[cfg(not(target_arch = "wasm32"))]
pub mod canvas_tools;
#[cfg(not(target_arch = "wasm32"))]
mod comment_tools;
#[cfg(not(target_arch = "wasm32"))]
mod component_tools;
#[cfg(not(target_arch = "wasm32"))]
mod capture;
#[cfg(not(target_arch = "wasm32"))]
mod frame_overflow;
mod frame_placement;
#[cfg(not(target_arch = "wasm32"))]
pub mod git;
#[cfg(not(target_arch = "wasm32"))]
pub mod handoff;
#[cfg(not(target_arch = "wasm32"))]
mod kit_tools;
#[cfg(not(target_arch = "wasm32"))]
mod three_tools;
#[cfg(not(target_arch = "wasm32"))]
mod links;
#[cfg(not(target_arch = "wasm32"))]
mod share;
#[cfg(not(target_arch = "wasm32"))]
pub mod play;
pub mod presence;
#[cfg(not(target_arch = "wasm32"))]
pub mod projects;
#[cfg(not(target_arch = "wasm32"))]
pub mod web;
#[cfg(not(target_arch = "wasm32"))]
mod screenshots;
#[cfg(not(target_arch = "wasm32"))]
mod tool_catalog;
#[cfg(not(target_arch = "wasm32"))]
pub mod tools;
#[cfg(not(target_arch = "wasm32"))]
mod upload;
pub mod export;
pub mod mobile;
pub mod web_export;

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
#[cfg(not(target_arch = "wasm32"))]
use std::net::SocketAddr;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Mutex;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[cfg(not(target_arch = "wasm32"))]
use serde_json::{Value, json};
#[cfg(not(target_arch = "wasm32"))]
use sheet_db::Db;
#[cfg(not(target_arch = "wasm32"))]
use tiny_http::{Header, Method, Request, Response, Server};

pub use presence::{Activity, Agent, AgentKind, Presence};

pub const APP_NAME: &str = if cfg!(debug_assertions) { "Sheet Dev" } else { "Sheet" };
/// Also used as the key in agent configs. Both builds can be connected at once.
pub const MCP_SERVER_NAME: &str = if cfg!(debug_assertions) { "sheet-dev" } else { "sheet" };
pub const DEFAULT_ADDR: &str = if cfg!(debug_assertions) { "127.0.0.1:4101" } else { "127.0.0.1:4100" };
pub const DESIGN_URL_PREFIX: &str = if cfg!(debug_assertions) { "sheet-dev://design/" } else { "sheet://design/" };

/// A parsed `sheet://design/<id>` (or `sheet-dev://design/<id>`) deep link.
/// Optional query parameters: `page=<pageId>` (`1` or `default` for Page 1),
/// `node=<nodeId>`, and `frame=<frameId>` (alias for `node`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignLink {
    pub design_id: String,
    /// `Some(None)` targets Page 1; `Some(Some(id))` targets a page node.
    pub page: Option<Option<String>>,
    /// Node or frame ID to select and focus.
    pub node: Option<String>,
}

fn is_valid_link_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

impl DesignLink {
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url.strip_prefix(DESIGN_URL_PREFIX)?;
        let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
        let (id, query) = rest.split_once('?').map_or((rest, ""), |(id, q)| (id, q));
        if !is_valid_link_id(id) {
            return None;
        }
        let mut page = None;
        let mut node = None;
        let mut frame = None;
        if !query.is_empty() {
            for pair in query.split('&') {
                if pair.is_empty() { continue; }
                let (key, value) = pair.split_once('=')?;
                match key {
                    "page" => {
                        if matches!(value, "1" | "default") {
                            page = Some(None);
                        } else if is_valid_link_id(value) {
                            page = Some(Some(value.to_owned()));
                        } else {
                            return None;
                        }
                    }
                    "node" => {
                        if !is_valid_link_id(value) { return None; }
                        node = Some(value.to_owned());
                    }
                    "frame" => {
                        if !is_valid_link_id(value) { return None; }
                        frame = Some(value.to_owned());
                    }
                    _ => {}
                }
            }
        }
        Some(Self { design_id: id.to_owned(), page, node: node.or(frame) })
    }

    pub fn to_url(&self) -> String {
        let mut url = format!("{DESIGN_URL_PREFIX}{}", self.design_id);
        let mut params = Vec::new();
        if let Some(page) = &self.page {
            match page {
                None => params.push("page=1".to_owned()),
                Some(id) => params.push(format!("page={id}")),
            }
        }
        if let Some(node) = &self.node {
            params.push(format!("node={node}"));
        }
        if !params.is_empty() {
            url.push('?');
            url.push_str(&params.join("&"));
        }
        url
    }
}

/// A generated command must use the library selected in Sheet. Only an unpinned
/// manual launch may create a library from the agent's environment.
#[cfg(not(target_arch = "wasm32"))]
fn stdio_database(flags: &[String]) -> Result<(PathBuf, Db), String> {
    let mut paths = flags.iter().filter_map(|arg| {
        if arg == "--database" { Some("") } else { arg.strip_prefix("--database=") }
    });
    let Some(path) = paths.next() else {
        let path = sheet_db::default_path();
        let db = Db::open(&path).map_err(|e| e.to_string())?;
        return Ok((path, db));
    };
    let path = Path::new(path);
    if !path.is_absolute() || paths.next().is_some() {
        return Err("Supply a single --database=<absolute path> or repair the agent in Sheet.".into());
    }
    let db = Db::open_existing(path).map_err(|e| {
        format!("The configured library is unavailable ({e}). Open it in Sheet and repair the agent in Settings → Agents.")
    })?;
    Ok((path.to_owned(), db))
}

#[cfg(not(target_arch = "wasm32"))]
/// The standalone server's command line, shared by `sheet-mcp` and `sheet mcp`: `--stdio`
/// speaks MCP on stdin and stdout, otherwise Streamable HTTP on `SHEET_MCP_ADDR` (default
/// [`DEFAULT_ADDR`]). Returns only on failure, with the process exit code.
pub fn cli_main(args: impl IntoIterator<Item = String>) -> i32 {
    let mut args = args.into_iter().peekable();
    if args.peek().is_some_and(|a| a == "git") {
        return git::run(args.skip(1));
    }
    if args.peek().is_some_and(|a| a == "project") {
        return projects::run(args.skip(1));
    }
    let flags: Vec<String> = args.collect();
    if flags.iter().any(|a| a == sheet_kits::engine::WORKER) {
        return sheet_kits::engine::worker();
    }
    let addr = std::env::var("SHEET_MCP_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.into());
    if flags.iter().any(|a| a == "--background") {
        return background::run(sheet_db::default_path(), &addr);
    }
    let sync_projects = |path: &Path| sheet_db::repository::projects::SyncWorker::start(path)
        .inspect_err(|e| eprintln!("[sheet-mcp] project folders are not syncing ({e})"));
    if flags.iter().any(|a| a == "--stdio") {
        let (path, db) = match stdio_database(&flags) {
            Ok(library) => library,
            Err(message) => {
                eprintln!("[sheet-mcp] {message}");
                return 1;
            }
        };
        let _projects = sync_projects(&path);
        eprintln!("[sheet-mcp] stdio ready, database {}", path.display());
        let client = flags.iter().find_map(|arg| arg.strip_prefix("--client="));
        let shared = Shared::new(path, Presence::default());
        serve_stdio_as(&shared, &db, std::io::stdin().lock(), std::io::stdout().lock(), client);
        return 0;
    }
    let path = sheet_db::default_path();
    match spawn(&addr, path.clone(), Presence::default()) {
        Ok(bound) => {
            let _projects = sync_projects(&path);
            eprintln!("[sheet-mcp] MCP on http://{bound}/mcp, database {}", path.display());
            loop {
                std::thread::park();
            }
        }
        Err(e) => {
            eprintln!("[sheet-mcp] {e}");
            1
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
const TOOLS_JSON: &str = include_str!("tools.json");
#[cfg(not(target_arch = "wasm32"))]
const MAX_BODY: usize = 8 * 1024 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const WORKERS: usize = 16;

#[cfg(not(target_arch = "wasm32"))]
pub const INSTRUCTIONS: &str = r#"Groups take flat {op,...}. ? marks optional fields. Standalone tools take no op. For the active editor use context({op:"getSelection",compact:true}). For a name use context({op:"listDesigns",name}) for ID, revision and outline, or compact:true for exact matches only. Renames keep revisions. Verify the ID independently if permission depends on the name.

On a new or blank:true canvas, go straight to writeHtml({designId,expectedRevision,html,preview:"final"}). Page 1 needs no pageId. The PNG is the visual check. Inspect it, fix real defects at their source. finished:true ends presence, otherwise use design op=finishWork when done.
- One screen per write. Desktop: sized root and shared <style>. Phone: add preset (optional name, statusBar), fill the frame, inset controls once. Defaults "iPhone 18 Pro" 402×874 safe top/bottom 62/34, "Google Pixel 11" 412×924 safe 60/24. Bar and camera included. For unknown sizes use design op=createFrame then write inside parentId:frameId.
- One distinctive idea, clear hierarchy, aligned spacing, >=4.5:1 body contrast. Check wrapping and clipping. Use system-ui for system text, shared classes, and simple inline SVG (no defs, url(#...) or clip-path). Use <i data-sheet-repeat='height:14 28 20'/> for marks and <li data-sheet-repeat='rows:Tea|3;Coffee|4'><b>{0}</b>{1}</li> for lists. Use <sheet-icon name='search'/> (Lucide) for standard icons. Check unfamiliar names together via catalog op=searchIcons names:[...]. Use previewIcons if ambiguous.
- Separate variants: cssScope:"local", omit parentId and replaceId. For glass over artwork: -sheet-material:liquid-glass or vibrancy. For requested kits: catalog op=listUiKits then insert op=insertUiKit with JSX. Use insert op=insertThree for 3D, captureWebsite for site copies.

Read narrowly with inspect op=getTreeSummary, query, rootId or nodeIds. Use expectedRevision on dependent writes and reuse keys only on identical retries. Preview code sync first. Claim review threads before fixing and resolving. Project files use Git."#;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub enum ServeError {
    Bind { addr: String, detail: String },
    Db(sheet_db::DbError),
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServeError::Bind { addr, detail } => write!(f, "the Sheet server could not listen on {addr} ({detail}); another Sheet may be running there. Agents can keep using that one"),
            ServeError::Db(e) => write!(f, "the Sheet server could not open its database: {e}"),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::error::Error for ServeError {}

#[derive(Default)]
struct Numbers {
    last: usize,
    free: std::collections::BTreeSet<usize>,
}

#[derive(Default)]
struct Sessions {
    active: HashMap<String, Session>,
    labels: HashMap<AgentKind, Numbers>,
    sweep_at: i64,
}

struct Session {
    number: usize,
    agent: Arc<Agent>,
    participation: Participation,
    last_seen: i64,
    /// For each design, the other agents this session was last told about.
    told: HashMap<String, String>,
}

// A script can open a fresh HTTP session for each tool and never DELETE it.
// Keep its identity for authorization, but wait for discovery or reuse before
// giving an unidentified client a lasting place in the design.
enum Participation {
    New,
    OneCall(i64),
    Established,
}

fn valid_chat_tag(tag: &str) -> bool {
    tag.strip_prefix("chat_").is_some_and(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()))
}

impl Sessions {
    // Only the registry may still hold an abandoned one-shot session. A long
    // tool call or another request on its way to dispatch keeps it alive.
    fn sweep(&mut self, now: i64) {
        if now < self.sweep_at { return; }
        let expired: Vec<_> = self.active.iter()
            .filter(|(_, s)| matches!(s.participation, Participation::OneCall(at) if now - at >= presence::IDLE_MS)
                && Arc::strong_count(&s.agent) == 1)
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired { self.remove(&id); }
        self.sweep_at = now.saturating_add(presence::CLAIM_MS);
    }

    #[cfg(test)]
    fn add(&mut self, sid: &str, kind: AgentKind) -> Arc<Agent> {
        self.add_with_chat(sid, kind, None)
    }

    /// Reuse the lowest free number without scanning or formatting every
    /// active name while other requests are waiting on the session lock.
    fn add_with_chat(&mut self, sid: &str, kind: AgentKind, chat: Option<&str>) -> Arc<Agent> {
        let last_seen = sheet_db::now_ms();
        self.sweep(last_seen);
        let labels = self.labels.entry(kind).or_default();
        let number = labels.free.pop_first().unwrap_or_else(|| {
            labels.last += 1;
            labels.last
        });
        let name = if number == 1 { kind.label().to_owned() } else { format!("{} {number}", kind.label()) };
        let agent = Arc::new(Agent { chat: chat.map(str::to_owned), session: sid.to_owned(), kind, name });
        let participation = if kind == AgentKind::Other { Participation::New } else { Participation::Established };
        self.active.insert(sid.to_owned(), Session { number, agent: agent.clone(), participation, last_seen, told: HashMap::new() });
        agent
    }

    fn remove(&mut self, sid: &str) -> bool {
        let Some(Session { number, agent, .. }) = self.active.remove(sid) else { return false };
        let labels = self.labels.entry(agent.kind).or_default();
        labels.free.insert(number);
        while labels.last > 0 && labels.free.remove(&labels.last) {
            labels.last -= 1;
        }
        if self.active.capacity() > self.active.len().saturating_mul(4).max(64) {
            self.active.shrink_to_fit();
        }
        true
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Shared {
    pages: canvas_layout::PageCache,
    screenshots: screenshots::Screenshots,
    db_path: PathBuf,
    presence: Presence,
    sessions: Arc<Mutex<Sessions>>,
    /// The bound HTTP address; `None` over stdio.
    addr: Option<SocketAddr>,
    /// Ends a background server when the app wants its address.
    stop: Option<background::Stop>,
    closing: AtomicBool,
    in_flight: AtomicUsize,
}

#[cfg(not(target_arch = "wasm32"))]
impl Shared {
    fn agent(&self, sid: &str) -> Option<Arc<Agent>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions.active.get_mut(sid)?;
        let now = sheet_db::now_ms();
        let returning = matches!(session.participation, Participation::Established)
            && now.saturating_sub(session.last_seen) >= presence::IDLE_MS;
        session.last_seen = now;
        let agent = session.agent.clone();
        // A replay can restore the connection without changing a design badge.
        // Observers may read the session registry in response.
        drop(sessions);
        if returning { self.presence.changed(); }
        Some(agent)
    }

    fn disconnect(&self, sid: &str) -> bool {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if !sessions.remove(sid) {
            return false;
        }
        self.presence.leave(sid);
        drop(sessions);
        self.presence.changed();
        true
    }

    fn new(db_path: PathBuf, presence: Presence) -> Shared {
        let sessions = Arc::default();
        presence.watch_sessions(&sessions);
        Shared { db_path, presence, pages: Default::default(), screenshots: Default::default(), sessions, addr: None, stop: None, closing: AtomicBool::new(false), in_flight: AtomicUsize::new(0) }
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// MCP over stdio: one JSON-RPC message per line in, one reply per line out. One process
/// serves one client, so the session `initialize` opens is the process's for good.
pub fn serve_stdio(db_path: PathBuf, presence: Presence, input: impl std::io::BufRead, output: impl std::io::Write) -> Result<(), ServeError> {
    let db = Db::open(&db_path).map_err(ServeError::Db)?;
    serve_stdio_as(&Shared::new(db_path, presence), &db, input, output, None);
    Ok(())
}

/// Like HTTP's `?client=`, `--client=` identifies clients that send a generic name.
#[cfg(not(target_arch = "wasm32"))]
fn serve_stdio_as(shared: &Shared, db: &Db, input: impl std::io::BufRead, mut output: impl std::io::Write, client: Option<&str>) {
    let mut session = None;
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let (_, reply, opened) = mcp(shared, db, &line, session.as_ref(), client);
        if opened.is_some() {
            session = opened;
        }
        if let Some(reply) = reply
            && writeln!(output, "{reply}").and_then(|_| output.flush()).is_err()
        {
            break;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct ServerHandle {
    shared: Arc<Shared>,
    server: Mutex<Option<Arc<Server>>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl ServerHandle {
    /// Stops admitting requests, waits for in-flight calls to finish, saves sessions, and closes the listener.
    pub(crate) fn finish(&self) -> Result<(), String> {
        self.shared.closing.store(true, Ordering::Release);
        if let Some(server) = self.server.lock().unwrap_or_else(|e| e.into_inner()).as_ref().cloned() {
            for _ in 0..WORKERS {
                server.unblock();
            }
        }
        let until = std::time::Instant::now() + background::DRAIN;
        while self.shared.in_flight.load(Ordering::Acquire) > 0 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let saved = background::save(&self.shared.db_path, &self.shared.sessions);
        self.server.lock().unwrap_or_else(|e| e.into_inner()).take();
        saved
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Starts the server on its own threads; returns the bound address.
pub fn spawn(addr: &str, db_path: PathBuf, presence: Presence) -> Result<SocketAddr, ServeError> {
    serve(addr, db_path, presence, None).map(|(bound, _)| bound)
}

#[cfg(not(target_arch = "wasm32"))]
fn serve(addr: &str, db_path: PathBuf, presence: Presence, stop: Option<background::Stop>) -> Result<(SocketAddr, Arc<ServerHandle>), ServeError> {
    // Open once up front so a bad path fails here, not on the first request.
    let first = Db::open(&db_path).map_err(ServeError::Db)?;
    // A private in-memory database cannot be shared by the pool or Play's
    // event connections. Single-connection stdio still supports it.
    if first.file().is_none() {
        return Err(ServeError::Db(sheet_db::DbError::Invalid(
            "HTTP workers need a shared database. Set SHEET_SQLITE_PATH to a file or use --stdio.".into(),
        )));
    }
    let idle = Arc::new(Mutex::new(vec![first]));
    let server = Server::http(addr).map_err(|e| ServeError::Bind { addr: addr.into(), detail: e.to_string() })?;
    let bound = server.server_addr().to_ip().ok_or_else(|| ServeError::Bind { addr: addr.into(), detail: "not an IP socket".into() })?;
    let mut shared = Shared::new(db_path, presence);
    shared.addr = Some(bound);
    shared.stop = stop;
    background::restore(&shared.db_path, &shared.sessions);
    let shared = Arc::new(shared);
    let server = Arc::new(server);
    // Enough workers that two comment waits, a slow render and several agents' edits never
    // queue behind each other. SQLite in WAL mode lets readers run alongside the one writer.
    for _ in 0..WORKERS {
        let server = server.clone();
        let shared = shared.clone();
        let idle = idle.clone();
        std::thread::spawn(move || {
            // Serial requests can reuse one connection, prepared statements and
            // SQLite page cache even when they land on different workers. Borrow
            // exclusively and never hold the pool lock across a request or open.
            const MAX_IDLE: usize = 8;
            while !shared.closing.load(Ordering::Acquire) {
                let Ok(request) = server.recv() else { break };
                let _call = background::InFlight::begin(&shared.in_flight);
                if shared.closing.load(Ordering::Acquire) {
                    respond(request, 503, json!({ "error": "Sheet is handing over its server. Retry in a moment." }).to_string(), Vec::new());
                    break;
                }
                let available = idle.lock().unwrap_or_else(|e| e.into_inner()).pop();
                let db = match available.map_or_else(|| Db::open_worker(&shared.db_path), Ok) {
                    Ok(db) => db,
                    Err(e) => {
                        eprintln!("[sheet-mcp] worker could not open the database: {e}");
                        respond(request, 503, "null".into(), Vec::new());
                        continue;
                    }
                };
                handle(&shared, &db, bound, request);
                let mut pool = idle.lock().unwrap_or_else(|e| e.into_inner());
                if pool.len() < MAX_IDLE {
                    pool.push(db);
                }
            }
        });
    }
    let handle = Arc::new(ServerHandle { shared: shared.clone(), server: Mutex::new(Some(server)) });
    shared.presence.attach_server(handle.clone());
    Ok((bound, handle))
}

#[cfg(not(target_arch = "wasm32"))]
fn header(name: &str, value: &str) -> Option<Header> {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn respond(request: Request, status: u16, body: String, extra: Vec<Header>) {
    // Whole bodies with a length, never chunked: screenshots run to megabytes, and every
    // client (and the tests' plain socket reader) handles a sized body.
    let mut response = Response::from_string(body).with_status_code(status).with_chunked_threshold(usize::MAX);
    if let Some(h) = header("Content-Type", "application/json") {
        response.add_header(h);
    }
    for h in extra {
        response.add_header(h);
    }
    let _ = request.respond(response);
}

#[cfg(not(target_arch = "wasm32"))]
/// Only the window or a local process may call: reject browser pages on other origins.
fn foreign_origin(request: &Request) -> bool {
    request.headers().iter().any(|h| {
        if !h.field.equiv("Origin") {
            return false;
        }
        let origin = h.value.as_str();
        let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"].into_iter().any(|base| {
            origin == base || origin.strip_prefix(base).and_then(|suffix| suffix.strip_prefix(':'))
                .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok())
        });
        let isolated_read = origin == "null" && request.method() == &Method::Get &&
            (request.url().starts_with("/api/play/") || request.url().starts_with("/api/asset/"));
        let app_origin = if cfg!(debug_assertions) { "sheet-dev://" } else { "sheet://" };
        !(loopback || isolated_read || origin.starts_with(app_origin))
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn session_id(request: &Request) -> Option<&str> {
    request.headers().iter().find(|h| h.field.equiv("Mcp-Session-Id")).map(|h| h.value.as_str())
}

#[cfg(not(target_arch = "wasm32"))]
fn unknown_session(request: Request) {
    let error = rpc_error(Value::Null, -32000, "Unknown or expired MCP session. Send initialize without Mcp-Session-Id.");
    respond(request, 404, error.to_string(), Vec::new());
}

#[cfg(not(target_arch = "wasm32"))]
fn handle(shared: &Shared, db: &Db, bound: SocketAddr, mut request: Request) {
    let url = request.url().to_owned();
    let path = url.split('?').next().unwrap_or("");
    if path == "/api/capture" && request.method() == &Method::Post {
        let origin = request.headers().iter().find(|h| h.field.equiv("Origin")).map_or("none", |h| h.value.as_str());
        if ![capture::ORIGIN, capture::STORE_ORIGIN].contains(&origin) {
            eprintln!("[sheet-mcp] refused a capture from unrecognized origin {origin:?}");
            let error = format!("Unrecognized extension origin ({origin}). Install Sheet Web Capture from the Chrome Web Store, or rebuild it from source with the manifest key unchanged.");
            respond(request, 403, json!({ "error": error }).to_string(), vec![]);
            return;
        }
        let mut body = Vec::new();
        if request.as_reader().take(capture::LIMIT as u64 + 1).read_to_end(&mut body).is_err() || body.len() > capture::LIMIT {
            respond(request, 413, json!({"error":"Capture exceeds 32 MiB. Try a smaller window."}).to_string(), vec![]);
            return;
        }
        match capture::extension(db, &body, url.ends_with("?into=open")) {
            Ok(saved) => respond(request, 200, saved.to_string(), vec![]),
            Err(error) => respond(request, 400, json!({"error":error.0}).to_string(), vec![]),
        }
        return;
    }
    if foreign_origin(&request) {
        respond(request, 403, json!({ "error": "Requests from web pages on other origins are refused." }).to_string(), Vec::new());
        return;
    }
    match (request.method(), path) {
        (Method::Get, "/ready") => {
            let dir = shared.db_path.parent().unwrap_or(std::path::Path::new("."));
            let proof = url.split_once("?challenge=").and_then(|(_, challenge)| handoff::proof(&handoff::existing_secret(dir)?, challenge));
            let body = match proof {
                Some(proof) => json!({ "ready": true, "proof": proof }),
                None => json!({ "ready": true }),
            };
            respond(request, 200, body.to_string(), Vec::new())
        }
        (Method::Post, background::STOP) if let Some(stop) = &shared.stop => {
            let requested = request.headers().iter()
                .find(|h| h.field.equiv(background::LIBRARY_HEADER))
                .map(|h| h.value.as_str());
            if requested != Some(background::library_id(&shared.db_path).as_str()) {
                respond(request, 409, json!({ "error": "This server belongs to another library." }).to_string(), Vec::new());
                return;
            }
            shared.closing.store(true, Ordering::Release);
            respond(request, 200, "{}".into(), Vec::new());
            let _ = stop.try_send(());
        }
        (Method::Post, "/mcp") => {
            let mut body = String::new();
            if request.as_reader().take(MAX_BODY as u64 + 1).read_to_string(&mut body).is_err() || body.len() > MAX_BODY {
                respond(request, 413, rpc_error(Value::Null, -32600, "The request body is not UTF-8 JSON under 8 MiB.").to_string(), Vec::new());
                return;
            }
            // Resolve once before dispatching any part of a batch. A client with
            // a stale ID needs a 404 to reconnect after a server restart.
            let session = match session_id(&request) {
                None => None,
                Some(id) => {
                    let Some(agent) = shared.agent(id) else { return unknown_session(request) };
                    Some(agent)
                }
            };
            let query = url.split_once('?').map_or("", |(_, query)| query);
            // `/mcp?client=<name>` names a client whose own `initialize` does not.
            let client = query.split('&').find_map(|p| p.strip_prefix("client="));
            let (status, out, opened) = mcp(shared, db, &body, session.as_ref(), client);
            let extra = opened.and_then(|a| header("Mcp-Session-Id", &a.session)).into_iter().collect();
            match out {
                Some(v) => respond(request, status, v.to_string(), extra),
                None => {
                    let mut response = Response::empty(202);
                    for h in extra {
                        response.add_header(h);
                    }
                    let _ = request.respond(response);
                }
            }
        }
        (Method::Get, "/mcp") => {
            if session_id(&request).is_some_and(|id| shared.agent(id).is_none()) {
                return unknown_session(request);
            }
            respond(request, 405, json!({ "error": "This server answers POST /mcp with JSON; it opens no event stream." }).to_string(), Vec::new());
        }
        (Method::Delete, "/mcp") => {
            if session_id(&request).is_some_and(|id| !shared.disconnect(id)) {
                return unknown_session(request);
            }
            respond(request, 200, "{}".into(), Vec::new());
        }
        (Method::Get, p) if p.starts_with("/api/asset/") => {
            serve_asset(request, db, &p["/api/asset/".len()..], false);
        }
        (Method::Get, p) if p.starts_with("/api/handoff/") => {
            serve_handoff(request, shared, db, bound, &p["/api/handoff/".len()..]);
        }
        (Method::Get, p) if p.starts_with("/api/play/") => {
            play::serve(request, db, &shared.db_path, bound, &p["/api/play/".len()..]);
        }
        _ => respond(request, 404, json!({ "error": "Not found. The server answers /ready, /mcp, /api/asset/:id, /api/handoff/:token and /api/play/:token." }).to_string(), Vec::new()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn serve_handoff(request: Request, shared: &Shared, db: &Db, bound: SocketAddr, path: &str) {
    let (token, asset) = path.split_once("/asset/").map_or((path, None), |(t, id)| (t, Some(id)));
    let dir = shared.db_path.parent().unwrap_or(std::path::Path::new("."));
    // Link readers use the existing key. Only creating a share should write one.
    let claims = handoff::existing_secret(dir).and_then(|key| handoff::read(&key, token));
    let no_store = || header("Cache-Control", "no-store").into_iter().collect();
    let Some(claims) = claims else {
        let body = json!({ "error": "This hand-off link is not valid or has expired. Ask for a new one." });
        return respond(request, 404, body.to_string(), no_store());
    };
    if let Some(id) = asset {
        if handoff::references_asset(db, &claims, id) {
            return serve_asset(request, db, id, true);
        }
        return respond(request, 404, json!({ "error": "No such asset in this hand-off." }).to_string(), no_store());
    }
    match handoff::payload(db, token, &claims, &format!("http://{bound}")) {
        Some(body) => respond(request, 200, body.to_string(), no_store()),
        None => respond(request, 404, json!({ "error": "The handed-off design no longer exists." }).to_string(), no_store()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn serve_asset(request: Request, db: &Db, id: &str, scoped: bool) {
    match db.asset_reader(id) {
        Ok(Some((media, len, reader))) => {
            let mut response = Response::new(tiny_http::StatusCode(200), Vec::new(), reader, Some(len), None).with_chunked_threshold(usize::MAX);
            for h in [
                header("Content-Type", &media),
                header("X-Content-Type-Options", "nosniff"),
                header("Content-Security-Policy", "sandbox"),
                scoped.then(|| header("Cache-Control", "no-store")).flatten(),
            ].into_iter().flatten() {
                response.add_header(h);
            }
            let _ = request.respond(response);
        }
        Ok(None) => respond(request, 404, json!({ "error": "No such asset." }).to_string(), Vec::new()),
        Err(e) => respond(request, 500, json!({ "error": e.to_string() }).to_string(), Vec::new()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use sheet_db::b64::{decode as base64_decode, encode as base64_encode};

#[cfg(not(target_arch = "wasm32"))]
fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(not(target_arch = "wasm32"))]
/// One JSON-RPC message (or batch). `named` is who the address says is calling. Returns the HTTP status, the response (none for
/// notifications), and the new session after `initialize`.
fn mcp(shared: &Shared, db: &Db, body: &str, session: Option<&Arc<Agent>>, named: Option<&str>) -> (u16, Option<Value>, Option<Arc<Agent>>) {
    static ANONYMOUS: std::sync::LazyLock<Agent> = std::sync::LazyLock::new(|| Agent {
        chat: None, session: String::new(), kind: AgentKind::Other, name: "Agent".into(),
    });
    let parsed: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(e) => return (400, Some(rpc_error(Value::Null, -32700, &format!("The body is not JSON: {e}"))), None),
    };
    let chat = named.and_then(|client| client.split_once('.')).map(|(_, tag)| tag).filter(|tag| valid_chat_tag(tag));
    let mut new_session: Option<Arc<Agent>> = None;
    let mut one = |msg: &Value| -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").unwrap_or(&Value::Null);
        let id = id?;
        Some(match method {
            "initialize" => {
                // A retry on the same transport must not allocate a second agent.
                if let Some(existing) = session {
                    new_session = Some(existing.clone());
                } else if new_session.is_none() {
                    let client = named.or_else(|| params.pointer("/clientInfo/name").and_then(Value::as_str)).unwrap_or("agent");
                    let mut bytes = [0; 16];
                    if getrandom::getrandom(&mut bytes).is_err() {
                        return Some(rpc_error(id, -32603, "Unable to open a new session. Retry initialize."));
                    }
                    let sid = format!("mcp_{:032x}", u128::from_be_bytes(bytes));
                    let kind = AgentKind::from_client(client);
                    let mut sessions = shared.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    new_session = Some(sessions.add_with_chat(&sid, kind, chat));
                }
                let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18");
                json!({ "jsonrpc": "2.0", "id": id, "result": {
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": MCP_SERVER_NAME, "title": APP_NAME, "version": env!("CARGO_PKG_VERSION") },
                    "instructions": format!("This server handles {APP_NAME} designs ({DESIGN_URL_PREFIX}…). Keep each design on its original server.\n\n{INSTRUCTIONS}"),
                } })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => {
                if let Some(agent) = session.or(new_session.as_ref())
                    && let Some(s) = shared.sessions.lock().unwrap_or_else(|e| e.into_inner()).active.get_mut(&agent.session)
                {
                    s.participation = Participation::Established;
                }
                json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tool_catalog::listed() } })
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let empty = Value::Object(Default::default());
                let args = params.get("arguments").unwrap_or(&empty);
                let agent = session.or(new_session.as_ref()).map(Arc::as_ref).unwrap_or_else(|| &ANONYMOUS);
                if chat.is_some() && agent.chat.as_deref() != chat {
                    return Some(rpc_error(id, -32600, "Initialize this chat and use its MCP session ID."));
                }
                let ctx = tools::Ctx { db, addr: shared.addr, pages: &shared.pages, screenshots: &shared.screenshots, agent, presence: &shared.presence };
                let started = std::time::Instant::now();
                let (result, company) = tool_catalog::call(shared, &ctx, name, args);
                let is_error = result.is_err();
                let text_block = |text: String| {
                    let mut block = json!({ "type": "text" });
                    block["text"] = Value::String(text);
                    block
                };
                let mut content = match result {
                    Ok(mut v) => match v.get_mut(tools::CONTENT_KEY) {
                        Some(Value::Array(blocks)) => std::mem::take(blocks),
                        _ => vec![text_block(v.to_string())],
                    },
                    Err(e) => vec![text_block(e.0)],
                };
                if let Some(note) = company {
                    content.push(text_block(note.to_string()));
                }
                if started.elapsed().as_millis() > 2_000 {
                    eprintln!("[sheet-mcp] slow tool {name} took {}ms", started.elapsed().as_millis());
                }
                let mut reply = json!({ "jsonrpc": "2.0", "id": id, "result": { "isError": is_error } });
                reply["result"]["content"] = Value::Array(content);
                reply
            }
            "resources/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "resources": [] } }),
            "prompts/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "prompts": [] } }),
            _ => rpc_error(id, -32601, &format!("Method `{method}` is not supported by Sheet's MCP server.")),
        })
    };
    let out = match &parsed {
        Value::Array(batch) => {
            let replies: Vec<Value> = batch.iter().filter_map(&mut one).collect();
            if replies.is_empty() { None } else { Some(Value::Array(replies)) }
        }
        msg => one(msg),
    };
    (200, out, new_session)
}

#[cfg(test)]
mod tests;
