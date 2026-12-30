//! The web version: Sheet's editor in a browser, working on this library.
//! One private loopback listener per library. A browser pairs once with a short-lived code
//! and gets a token, which every owner request must carry. Only the token's hash is stored, and removing
//! the browser ends its streams and refuses its edits. A page holds one stream for the list of
//! designs and one for each design it has open.
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use sheet_db::remote::{Beside, Library};
use sheet_db::{Db, b64};
use sheet_model::Document;
pub use sheet_model::guest::Guest;
use sheet_model::guest::Git;
use tiny_http::{Method, Request, Response, Server};

mod edit;
mod export;
mod git;
mod image;
mod kits;
mod library;
mod pair;
mod public;
mod relay;
mod snapshot;
mod stream;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod tests;

pub use pair::{Browser, CODE_TTL};
pub use relay::{HOST, device_id};

const GUEST_TTL: Duration = Duration::from_secs(18);
const WORKERS: usize = 8;
const MAX_STREAMS: usize = 4;
const DESIGN_STREAMS: usize = 32;
const LISTENER_STREAMS: usize = 96;
// Other processes do not signal local commits.
const RECHECK: Duration = Duration::from_millis(250);

struct Visitor {
    key: String,
    guest: Guest,
    seen: Instant,
    streams: Vec<Arc<Subscription>>,
}

/// A tab may reconnect before the old HTTP writer notices the disconnect.
#[derive(Default)]
struct Subscription {
    tab: Option<String>,
    replaced: AtomicBool,
}

#[derive(Default)]
struct Room(Vec<Visitor>);

impl Room {
    fn prune(&mut self, now: Instant) {
        self.0.retain(|v| !v.streams.is_empty() || now.saturating_duration_since(v.seen) < GUEST_TTL);
    }

    fn active(&mut self, now: Instant) -> Vec<Guest> {
        self.prune(now);
        self.0.iter().filter(|v| now.saturating_duration_since(v.seen) < GUEST_TTL).map(|v| v.guest.clone()).collect()
    }

    fn visit(&mut self, key: &str, name: &str, now: Instant) -> Option<Guest> {
        self.prune(now);
        if let Some(v) = self.0.iter_mut().find(|v| v.key == key) {
            v.seen = now;
            return Some(v.guest.clone());
        }
        if self.0.len() >= 64 { return None; }
        let color = (0..8).min_by_key(|&c| self.0.iter().filter(|v| v.guest.color == c).count())?;
        let guest = Guest { name: name.into(), color };
        self.0.push(Visitor { key: key.into(), guest: guest.clone(), seen: now, streams: Vec::new() });
        Some(guest)
    }

    /// Reconnecting the same tab replaces its writer without taking another slot.
    fn join(&mut self, key: &str, name: &str, now: Instant, stream: &Arc<Subscription>) -> Option<Guest> {
        if stream.tab.is_some() && let Some(v) = self.0.iter_mut().find(|v| v.key == key)
            && let Some(old) = v.streams.iter_mut().find(|other| other.tab == stream.tab)
        {
            old.replaced.store(true, Ordering::Release);
            *old = stream.clone();
            v.seen = now;
            return Some(v.guest.clone());
        }
        if self.0.iter().map(|v| v.streams.len()).sum::<usize>() >= DESIGN_STREAMS { return None; }
        let guest = self.visit(key, name, now)?;
        let visitor = self.0.iter_mut().find(|v| v.key == key).filter(|v| v.streams.len() < MAX_STREAMS)?;
        visitor.streams.push(stream.clone());
        Some(guest)
    }

    fn leave(&mut self, key: &str, stream: &Arc<Subscription>) {
        self.0.retain_mut(|v| {
            if v.key != key { return true; }
            v.streams.retain(|other| !Arc::ptr_eq(other, stream));
            !v.streams.is_empty()
        });
    }
}

pub struct Web {
    state: Arc<State>,
    server: Arc<Server>,
}

struct State {
    path: std::path::PathBuf,
    host: String,
    probe: String,
    browsers: Mutex<Vec<Arc<Browser>>>,
    code: Mutex<Option<pair::Code>>,
    designs: Mutex<HashMap<String, Arc<Design>>>,
    library: (Mutex<library::Listed>, Condvar),
    thumbnails: Mutex<HashMap<String, library::Thumbnail>>,
    pictures: Mutex<image::Remote>,
    stopped: AtomicBool,
    online: AtomicBool,
    /// An open pairing panel should not wait out a background reconnect delay.
    code_changed: Condvar,
    pairing_wake: OnceLock<Arc<dyn Fn() + Send + Sync>>,
    /// Signalled when the first stream opens, so a library nobody has open is never polled.
    streams: (Mutex<usize>, Condvar),
}

/// A design some page has open, as it was last read.
struct Design {
    id: String,
    room: Mutex<Room>,
    scene: Mutex<Scene>,
    /// Signalled when the scene or the room changes.
    changed: Condvar,
    /// The last change written out, which pages at the same point share.
    wire: Mutex<Option<(Arc<Document>, Arc<Document>, Arc<str>)>>,
    git: Mutex<git::Seen>,
}

#[derive(Default)]
struct Scene {
    turn: u64,
    saved: Option<(i64, Arc<Document>)>,
    assets: i64,
    git: Arc<Git>,
    beside: Arc<Beside>,
}

/// A place among a few requests that each take a thread. More are turned away before they do.
struct Slot(&'static AtomicUsize);

impl Slot {
    fn take(of: &'static AtomicUsize, most: usize) -> Option<Self> {
        of.try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < most).then_some(n + 1)).ok().map(|_| Self(of))
    }
}

impl Drop for Slot {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}

/// Reads no more than `most` bytes, however many arrive.
fn body(req: &mut Request, most: usize) -> Result<Vec<u8>, Reply> {
    if req.body_length().is_some_and(|len| len > most) { return Err(error(413)); }
    let mut body = Vec::new();
    req.as_reader().take(most as u64 + 1).read_to_end(&mut body).map_err(|_| error(400))?;
    if body.len() > most { return Err(error(413)); }
    Ok(body)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn random_key() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| "This computer gave no random numbers. Restart Sheet and try again.")?;
    Ok(b64::encode_url(&bytes))
}

impl Web {
    /// Shared by desktop startup, background MCP and the pairing retry timer.
    pub fn needed(db: &Db) -> bool {
        if !Self::relay_enabled() { return false; }
        db.paired_browsers().is_ok_and(|b| !b.is_empty())
            || db.pending_web_removal().is_ok_and(|id| id.is_some())
            || db.public_designs().is_ok_and(|ids| !ids.is_empty())
    }

    pub fn start(path: &Path, host: String, port: u16) -> Result<Self, String> {
        Self::with_agent(path, host, port, image::public_agent())
    }

    fn with_agent(path: &Path, host: String, port: u16, agent: ureq::Agent) -> Result<Self, String> {
        let busy = || format!("Port {port} is busy. Close the other copy of Sheet or free this port and retry.");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|_| busy())?;
        // Connections take this from the listener. Without it a small change waits for the
        // page to acknowledge the one before.
        let socket = socket2::SockRef::from(&listener);
        let _ = socket.set_tcp_nodelay(true);
        socket.set_write_timeout(Some(GUEST_TTL)).map_err(|_| "Could not limit write time. Restart Sheet and try again.")?;
        let server = Arc::new(Server::from_listener(listener, None).map_err(|_| busy())?);
        let open = || Db::open_worker(path).map_err(|_| "Could not open the design library. Restart Sheet and try again.");
        let browsers = open()?.paired_browsers().map_err(|e| e.to_string())?.into_iter().map(|b| Arc::new(b.into())).collect();
        let state = Arc::new(State {
            path: path.into(),
            host,
            probe: random_key()?,
            browsers: Mutex::new(browsers),
            code: Mutex::default(),
            designs: Mutex::default(),
            library: Default::default(),
            thumbnails: Mutex::default(),
            pictures: Mutex::default(),
            stopped: AtomicBool::new(false),
            online: AtomicBool::new(false),
            code_changed: Condvar::new(),
            pairing_wake: OnceLock::new(),
            streams: Default::default(),
        });
        let web = Self { state, server };
        let failed = |_| "Could not start the web version. Close other apps and try again.";
        let (db, state) = (open()?, web.state.clone());
        std::thread::Builder::new().name("sheet-web-updates".into()).spawn(move || state.follow(&db)).map_err(failed)?;
        let (db, state) = (open()?, web.state.clone());
        std::thread::Builder::new().name("sheet-web-git".into()).spawn(move || state.follow_git(&db)).map_err(failed)?;
        let downloads = image::workers(&web.state, agent)?;
        for _ in 0..WORKERS {
            let db = open()?;
            let state = web.state.clone();
            let server = web.server.clone();
            let downloads = downloads.clone();
            std::thread::Builder::new().name("sheet-web".into()).spawn(move || {
                while !state.stopped.load(Ordering::Acquire) {
                    let Ok(req) = server.recv() else { break };
                    state.respond(&db, req, &downloads);
                }
            }).map_err(failed)?;
        }
        Ok(web)
    }

    pub fn host(&self) -> &str { &self.state.host }
    pub fn probe(&self) -> &str { &self.state.probe }

    pub fn set_appearance(&self, accent: &str, language: &str) {
        let mut listed = lock(&self.state.library.0);
        if listed.library.accent == accent && listed.library.language == language { return; }
        accent.clone_into(&mut listed.library.accent);
        language.clone_into(&mut listed.library.language);
        listed.turn += 1;
        drop(listed);
        self.state.library.1.notify_all();
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        self.state.stopped.store(true, Ordering::Release);
        self.end_code();
        self.state.code_changed.notify_all();
        let waiting = lock(&self.state.streams.0);
        self.state.streams.1.notify_all();
        drop(waiting);
        self.state.touch_all();
        for _ in 0..WORKERS { self.server.unblock(); }
    }
}

type Reply = Response<Cursor<Arc<[u8]>>>;

const POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'unsafe-inline'; font-src 'self'; img-src data: blob:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";
/// Files of this build, which the page names with the build's hash.
const KEPT: &str = "public, max-age=31536000, immutable";
const PRIVATE: &str = "private, no-store, no-transform";

fn headers(mime: &'static str, cache: &'static str) -> [(&'static str, &'static str); 6] {
    [
        ("Content-Type", mime),
        ("Cache-Control", cache),
        ("Referrer-Policy", "no-referrer"),
        ("X-Content-Type-Options", "nosniff"),
        ("X-Robots-Tag", "noindex, nofollow"),
        ("Content-Security-Policy", POLICY),
    ]
}

fn reply_kept(status: u16, mime: &'static str, cache: &'static str, data: impl Into<Arc<[u8]>>) -> Reply {
    let bytes = data.into();
    let headers = headers(mime, cache).into_iter().filter_map(|(k, v)| crate::header(k, v)).collect();
    Response::new(tiny_http::StatusCode(status), headers, Cursor::new(bytes.clone()), Some(bytes.len()), None)
        .with_chunked_threshold(usize::MAX)
}

fn reply(status: u16, mime: &'static str, data: impl Into<Arc<[u8]>>) -> Reply {
    reply_kept(status, mime, PRIVATE, data)
}

/// Says why in words the page shows.
fn refused(status: u16, reason: &str) -> Reply {
    reply(status, "text/plain; charset=utf-8", reason.as_bytes())
}

fn error(status: u16) -> Reply {
    reply(status, "text/plain", "Unavailable".as_bytes())
}

/// Whether an `Accept-Encoding` names Brotli, and not only to refuse it with `q=0`.
fn takes_brotli(accepts: &str) -> bool {
    accepts.split(',').any(|coding| {
        let mut parts = coding.split(';').map(str::trim);
        parts.next().is_some_and(|name| name.eq_ignore_ascii_case("br"))
            && parts.find_map(|p| p.strip_prefix("q=").or_else(|| p.strip_prefix("Q="))).is_none_or(|q| q.trim().parse::<f32>().is_ok_and(|q| q > 0.))
    })
}

static WASM_BR: &[u8] = include_bytes!("../web/app.wasm.br");

/// A file `scripts/build-web.sh` compressed with `coding`.
fn packed(mime: &'static str, coding: &str, data: Arc<[u8]>) -> Reply {
    let mut file = reply_kept(200, mime, KEPT, data);
    if let Some(h) = crate::header("Content-Encoding", coding) { file.add_header(h); }
    file
}

/// Whether a design that could not be read is gone for good or worth asking for again.
fn unread(error: &sheet_db::DbError) -> u16 {
    if matches!(error, sheet_db::DbError::NotFound { .. }) { 410 } else { 503 }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn header<'a>(req: &'a Request, key: &'static str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.equiv(key)).map(|h| h.value.as_str())
}

fn valid_guest(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

impl State {
    fn accepts(&self, req: &Request, method: &Method) -> bool {
        req.method() == method && header(req, "Host").is_some_and(|h| h.eq_ignore_ascii_case(&self.host))
    }

    fn respond(self: &Arc<Self>, db: &Db, req: Request, downloads: &image::Downloads) {
        let (get, post) = (self.accepts(&req, &Method::Get), self.accepts(&req, &Method::Post));
        let url = req.url().to_owned();
        let design = url.strip_prefix("/design/").and_then(|p| p.split_once('/')).filter(|(id, _)| valid_id(id));
        let kit = url.strip_prefix("/kit/").map(|p| p.split_once('/').unwrap_or((p, ""))).filter(|(id, _)| valid_id(id));
        let api = design.is_some() || kit.is_some() || matches!(url.as_str(), "/library" | "/designs" | "/image" | "/pair" | "/kits" | "/logout");
        let reply = if !get && !post {
            error(404)
        } else if get && let Some((id, action)) = url.strip_prefix("/public/").and_then(|p| p.split_once('/')).filter(|(id, _)| valid_id(id)) {
            return self.public(db, req, id, action, downloads);
        } else if !api {
            if get { self.handle(&url, header(&req, "Accept-Encoding").unwrap_or_default()) } else { error(404) }
        } else if post && url == "/pair" {
            return self.pair(req);
        } else if let Some(browser) = self.authorized(&req) {
            match (post, design, url.as_str()) {
                (true, None, "/logout") => return self.log_out(&browser, req),
                (true, None, "/kits") => return self.add_kit(browser, req),
                (false, None, "/kits") => return self.kit_directory(req),
                (true, None, _) if let Some((id, "delete")) = kit => return self.remove_kit(browser, id, req),
                (false, None, _) if let Some((id, "")) = kit => return self.kit(id, req),
                (true, Some((id, "edit")), _) => return self.edit(browser, id, req),
                (true, Some((id, "export")), _) => return self.export(browser, id, req),
                (true, Some((id, "delete")), _) => return self.delete(browser, id, req),
                (true, Some((id, "visibility")), _) => return self.visibility(browser, id, req),
                (true, None, "/designs") => return self.create(browser, req),
                (false, None, "/library") => match self.open_library(db, browser) {
                    Ok(stream) => return stream.run(req),
                    Err(status) => unavailable(status),
                },
                (false, None, "/image") => return self.image(browser, db, req, downloads),
                (false, Some((id, "live")), _) => match self.open_stream(db, browser, &req, id) {
                    Ok(stream) => return stream.run(req),
                    Err(status) => unavailable(status),
                },
                (false, Some((id, "picture")), _) => edit::picture(db, id, &req),
                (false, Some((id, "thumbnail")), _) => return self.thumbnail(browser, id, req),
                _ => error(404),
            }
        } else {
            error(403)
        };
        if !self.stopped.load(Ordering::Acquire) {
            let _ = req.respond(reply);
        }
    }

    fn handle(&self, url: &str, accepts: &str) -> Reply {
        static JS: OnceLock<Arc<[u8]>> = OnceLock::new();
        static WASM: OnceLock<Arc<[u8]>> = OnceLock::new();
        let path = url.split_once('?').map_or(url, |(path, _)| path);
        match path {
            "/app.js" => return packed("text/javascript", "gzip", JS.get_or_init(|| include_bytes!("../web/app.js.gz").as_slice().into()).clone()),
            // Some browsers take Brotli only over https, and this may be plain http to the same computer.
            "/app.wasm" if takes_brotli(accepts) => {
                return packed("application/wasm", "br", WASM.get_or_init(|| WASM_BR.into()).clone());
            }
            "/app.wasm" => {
                let mut program = Vec::new();
                return match std::io::Read::read_to_end(&mut brotli_decompressor::Decompressor::new(WASM_BR, 65536), &mut program) {
                    Ok(_) => reply_kept(200, "application/wasm", KEPT, program),
                    Err(_) => error(500),
                };
            }
            "/.well-known/sheet-viewer" => return reply(200, "text/plain", self.probe.as_bytes()),
            _ => {}
        }
        if path == "/font/allo-interface.ttf" {
            return packed("font/ttf", "gzip", include_bytes!("../web/allo-interface.ttf.gz").as_slice().into());
        }
        if let Some(face) = path.strip_prefix("/font/") {
            return sheet_render::fonts::file(face).map_or_else(|| error(404), |data| reply_kept(200, "font/ttf", KEPT, data));
        }
        if let Some(name) = path.strip_prefix("/icons/") {
            return sheet_icons::file(name).map_or_else(|| error(404), |data| reply_kept(200, "application/octet-stream", KEPT, data));
        }
        if let Some(name) = path.strip_prefix("/shader/") {
            let source = sheet_shaders::get(name).ok_or(404).and_then(|s| sheet_shaders::element::wgsl(s).map_err(|_| 503));
            return source.map_or_else(error, |wgsl| reply_kept(200, "text/plain; charset=utf-8", KEPT, wgsl.into_bytes()));
        }
        if path == "/" || path.strip_prefix("/design/").is_some_and(valid_id) {
            return reply(200, "text/html; charset=utf-8", &include_bytes!("../web/index.html")[..]);
        }
        error(404)
    }

    /// The design `id`, once a page has asked for it.
    fn design(&self, db: &Db, id: &str) -> Result<Arc<Design>, u16> {
        if let Some(design) = lock(&self.designs).get(id) { return Ok(design.clone()); }
        if db.live_design_revision(id).map_err(|_| 503u16)?.is_none() { return Err(410); }
        Ok(lock(&self.designs).entry(id.to_owned()).or_insert_with(|| Arc::new(Design::new(id))).clone())
    }

    fn wait_for_guests(&self) {
        let waiting = lock(&self.streams.0);
        let idle = |count: &mut usize| *count == 0 && !self.stopped.load(Ordering::Acquire);
        drop(self.streams.1.wait_while(waiting, idle).unwrap_or_else(|e| e.into_inner()));
    }

    fn viewed(&self) -> Vec<Arc<Design>> {
        lock(&self.designs).values().filter(|d| !lock(&d.room).0.is_empty()).cloned().collect()
    }

    /// Has every stream look at whether it should go on.
    fn touch_all(&self) {
        for design in lock(&self.designs).values() { design.touch(); }
        lock(&self.library.0).turn += 1;
        self.library.1.notify_all();
    }

    /// Reads the list and each open design again after every save.
    fn follow(&self, db: &Db) {
        while !self.stopped.load(Ordering::Acquire) {
            self.wait_for_guests();
            let seen = db.edit_generation();
            let _ = self.refresh_library(db);
            for design in self.viewed() { let _ = design.refresh(db); }
            db.wait_for_edit(seen, RECHECK);
        }
    }
}

/// Turned away for now, unless what was asked for is gone.
fn unavailable(status: u16) -> Reply {
    let mut reply = error(status);
    if status == 503 && let Some(h) = crate::header("Retry-After", "2") { reply.add_header(h); }
    reply
}

impl Design {
    fn new(id: &str) -> Self {
        // A page outlives this computer's restarts, so turns go on from where they were.
        let turn = u64::try_from(sheet_db::now_ms()).unwrap_or_default();
        Self {
            id: id.into(),
            room: Mutex::default(),
            scene: Mutex::new(Scene { turn, ..Scene::default() }),
            changed: Condvar::new(),
            wire: Mutex::default(),
            git: Mutex::default(),
        }
    }

    fn touch(&self) {
        lock(&self.scene).turn += 1;
        self.changed.notify_all();
    }

    /// Picks up everything an editor shows of the saved design, or says why it can't.
    /// Renames, comments and grids don't move the revision.
    fn refresh(&self, db: &Db) -> Result<(), u16> {
        let id = &self.id;
        let assets = db.asset_stamp().map_err(|_| 503u16)?;
        if db.live_design_revision(id).map_err(|_| 503u16)?.is_none() {
            lock(&self.scene).saved = None;
            self.touch();
            return Err(410);
        }
        let mut scene = lock(&self.scene);
        let (revision, document) = db.live_document(id).map_err(|e| unread(&e))?;
        let beside = db.beside(id).map_err(|_| 503u16)?;
        let same = scene.saved.as_ref().is_some_and(|(r, doc)| *r == revision && doc.name == document.name)
            && scene.assets == assets && *scene.beside == beside;
        if same { return Ok(()); }
        scene.saved = Some((revision, document));
        scene.assets = assets;
        if *scene.beside != beside { scene.beside = Arc::new(beside); }
        scene.turn += 1;
        drop(scene);
        self.changed.notify_all();
        Ok(())
    }
}
