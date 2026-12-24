//! One dedicated loopback listener for the owner's hostname.
//! Each tab owns a revocable link, which lets guests view the design or, when the owner chose so,
//! edit it. Only an edit link's token is ever accepted for a write. Neither a design ID nor another tab's
//! credential grants access to a design. Guests hold one stream each, which
//! carries the design's drawable layers and then every change to them.
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use sheet_db::{Db, b64, remote::Beside};
use sheet_model::Document;
pub use sheet_model::guest::Guest;
use sheet_model::guest::{Git, Held};
use tiny_http::{Method, Request, Response, Server};

mod edit;
mod export;
mod git;
mod image;
mod stream;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod tests;

const GUEST_TTL: Duration = Duration::from_secs(18);
const WORKERS: usize = 8;
const MAX_STREAMS: usize = 4;
const LINK_STREAMS: usize = 32;
const LISTENER_STREAMS: usize = 64;
// Other processes and link revocation do not signal local commits.
const RECHECK: Duration = Duration::from_millis(250);

pub struct Target {
    pub design: String,
    pub page: sheet_model::PageId,
}

struct Visitor {
    key: String,
    guest: Guest,
    seen: Instant,
    streams: usize,
}

#[derive(Default)]
struct Room(Vec<Visitor>);

impl Room {
    fn prune(&mut self, now: Instant) {
        self.0.retain(|v| v.streams != 0 || now.saturating_duration_since(v.seen) < GUEST_TTL);
    }

    fn active(&mut self, now: Instant) -> Vec<Guest> {
        self.prune(now);
        self.0.iter().filter(|v| now.saturating_duration_since(v.seen) < GUEST_TTL).map(|v| v.guest.clone()).collect()
    }

    fn visit(&mut self, key: &str, now: Instant) -> Option<Guest> {
        self.prune(now);
        if let Some(v) = self.0.iter_mut().find(|v| v.key == key) {
            v.seen = now;
            return Some(v.guest.clone());
        }
        const ADJECTIVES: [&str; 10] = ["Curious", "Swift", "Sunny", "Quiet", "Merry", "Brave", "Nimble", "Clever", "Gentle", "Lucky"];
        const ANIMALS: [&str; 10] = ["Otter", "Finch", "Moth", "Panda", "Gecko", "Lynx", "Fox", "Heron", "Koala", "Seal"];
        if self.0.len() >= 64 { return None; }
        let mut seed = [0u8; 2];
        getrandom::getrandom(&mut seed).ok()?;
        for offset in 0..100 {
            let i = (usize::from(u16::from_le_bytes(seed)) + offset) % 100;
            let name = format!("{} {}", ADJECTIVES[i / 10], ANIMALS[i % 10]);
            if self.0.iter().all(|v| v.guest.name != name) {
                let color = (0..8).min_by_key(|&c| self.0.iter().filter(|v| v.guest.color == c).count())?;
                let guest = Guest { name, color };
                self.0.push(Visitor { key: key.into(), guest: guest.clone(), seen: now, streams: 0 });
                return Some(guest);
            }
        }
        None
    }

    /// A guest with an open stream. Leaving the last one frees the name at once.
    fn join(&mut self, key: &str, now: Instant) -> Option<Guest> {
        if self.0.iter().map(|v| v.streams).sum::<usize>() >= LINK_STREAMS { return None; }
        let guest = self.visit(key, now)?;
        let visitor = self.0.iter_mut().find(|v| v.key == key).filter(|v| v.streams < MAX_STREAMS)?;
        visitor.streams += 1;
        Some(guest)
    }

    fn leave(&mut self, key: &str) {
        self.0.retain_mut(|v| {
            if v.key == key { v.streams = v.streams.saturating_sub(1); }
            v.key != key || v.streams > 0
        });
    }
}

pub struct Viewer {
    state: Arc<State>,
    server: Arc<Server>,
}

struct State {
    path: std::path::PathBuf,
    host: String,
    probe: String,
    links: Mutex<HashMap<String, Arc<Design>>>,
    stopped: AtomicBool,
    accent: Mutex<String>,
    /// Signalled when the first stream opens, so a library nobody views is never polled.
    streams: (Mutex<usize>, Condvar),
}

pub struct Link {
    state: Arc<State>,
    token: String,
    design: Arc<Design>,
}

struct Design {
    target: Target,
    editable: bool,
    room: Mutex<Room>,
    scene: Mutex<Scene>,
    /// Signalled when the scene, the room or the accent changes.
    changed: Condvar,
    /// The document last stripped for guests, with the one it came from.
    stripped: Mutex<Option<(Arc<Document>, Arc<Document>)>>,
    /// The last change written out, which guests at the same point share.
    wire: Mutex<Option<(Arc<Document>, Arc<Document>, Arc<str>)>>,
    git: Mutex<git::Seen>,
    remote: Mutex<image::Remote>,
    sources: Mutex<image::Sources>,
    revoked: AtomicBool,
    /// Held while a guest's edit is saved. Revoking waits for it, so none is saved afterwards.
    saving: Mutex<()>,
}

#[derive(Default)]
struct Scene {
    turn: u64,
    saved: Option<(i64, Arc<Document>)>,
    assets: i64,
    /// What the owner's tab shows, ahead of the save while something is being dragged.
    shown: Option<(i64, Arc<Document>)>,
    held: Held,
    git: Arc<Git>,
    /// Kept for guests who edit.
    beside: Arc<Beside>,
    /// Every asset the design has shown while it was shared, so a guest can undo its removal.
    granted: HashSet<String>,
}

impl Scene {
    /// Whether a guest who edits may see an asset. An edit can't bring in one of another design's,
    /// so what the document names came from the owner.
    fn readable(&self, id: &str) -> bool {
        self.granted.contains(id) || self.beside.assets.iter().any(|a| a.id == id)
    }

    fn document(&self) -> Option<(&Arc<Document>, bool)> {
        match (&self.shown, &self.saved) {
            (Some((shown, doc)), Some((saved, _))) if shown >= saved => Some((doc, true)),
            (_, Some((_, doc))) => Some((doc, false)),
            (_, None) => None,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn random_key() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| "Could not generate a private link. Try sharing again.")?;
    Ok(b64::encode_url(&bytes))
}

impl Viewer {
    pub fn start(path: &Path, host: String, port: u16) -> Result<Self, String> {
        Self::with_agent(path, host, port, image::public_agent())
    }

    fn with_agent(path: &Path, host: String, port: u16, agent: ureq::Agent) -> Result<Self, String> {
        let busy = || format!("Sharing port {port} is busy. Close the other copy of Sheet or free this port and retry.");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|_| busy())?;
        // Connections take this from the listener. Without it a small change waits for the
        // guest to acknowledge the one before.
        let socket = socket2::SockRef::from(&listener);
        let _ = socket.set_tcp_nodelay(true);
        socket.set_write_timeout(Some(GUEST_TTL)).map_err(|_| "Could not limit viewer write time. Restart Sheet and try again.")?;
        let server = Arc::new(Server::from_listener(listener, None).map_err(|_| busy())?);
        let state = Arc::new(State {
            path: path.into(),
            host,
            probe: random_key()?,
            links: Mutex::default(),
            stopped: AtomicBool::new(false),
            accent: Mutex::new("mono".into()),
            streams: Default::default(),
        });
        let viewer = Self { state, server };
        let open = || Db::open_worker(path).map_err(|_| "Could not open the design library. Reopen this file and try again.");
        let (db, state) = (open()?, viewer.state.clone());
        std::thread::Builder::new().name("sheet-viewer-updates".into()).spawn(move || state.follow(&db))
            .map_err(|_| "Could not start live updates. Close unused tabs and try again.")?;
        let (db, state) = (open()?, viewer.state.clone());
        std::thread::Builder::new().name("sheet-viewer-git".into()).spawn(move || state.follow_git(&db))
            .map_err(|_| "Could not start live updates. Close unused tabs and try again.")?;
        let downloads = image::workers(&viewer.state, open, agent)?;
        for _ in 0..WORKERS {
            let db = open()?;
            let state = viewer.state.clone();
            let server = viewer.server.clone();
            let downloads = downloads.clone();
            std::thread::Builder::new().name("sheet-viewer".into()).spawn(move || {
                while !state.stopped.load(Ordering::Acquire) {
                    let Ok(req) = server.recv() else { break };
                    state.respond(&db, req, &downloads);
                }
            }).map_err(|_| "Could not start the viewer. Close unused tabs and try again.")?;
        }
        Ok(viewer)
    }

    pub fn host(&self) -> &str { &self.state.host }
    pub fn probe(&self) -> &str { &self.state.probe }

    /// The owner's accent id ("blue", "mono", …), which guests' controls follow.
    pub fn set_accent(&self, accent: &str) {
        if accent.is_empty() || accent.len() > 16 || !accent.bytes().all(|b| b.is_ascii_lowercase()) { return; }
        let mut current = lock(&self.state.accent);
        if *current == accent { return; }
        accent.clone_into(&mut current);
        drop(current);
        for design in lock(&self.state.links).values() { design.touch(); }
    }

    /// A link whose guests only view.
    pub fn share(&self, target: Target) -> Result<Link, String> {
        self.link(target, false)
    }

    /// A link whose guests change the design too. They get all of it, with the hidden layers,
    /// components and comments that viewers never see.
    pub fn share_editing(&self, target: Target) -> Result<Link, String> {
        self.link(target, true)
    }

    fn link(&self, target: Target, editable: bool) -> Result<Link, String> {
        if !valid_id(&target.design) { return Err("This design has an invalid ID. Duplicate it and share the copy.".into()); }
        let token = random_key()?;
        let design = Arc::new(Design {
            target,
            editable,
            room: Mutex::default(),
            scene: Mutex::default(),
            changed: Condvar::new(),
            stripped: Mutex::default(),
            wire: Mutex::default(),
            git: Mutex::default(),
            remote: Mutex::default(),
            sources: Mutex::default(),
            revoked: AtomicBool::new(false),
            saving: Mutex::default(),
        });
        lock(&self.state.links).insert(token.clone(), design.clone());
        Ok(Link { state: self.state.clone(), token, design })
    }
}

impl Link {
    pub fn url(&self) -> String {
        // The secret share ID stays out of the request path and proxy URL logs.
        let page = if self.design.editable { "edit" } else { "design" };
        format!("https://{}/{page}/{}#{}", self.state.host, self.design.target.design, self.token)
    }

    pub fn editable(&self) -> bool { self.design.editable }

    pub fn guests(&self) -> Vec<Guest> {
        lock(&self.design.room).active(Instant::now())
    }

    /// Shows guests the document as the owner's tab has it now, saved or not, with `layers`
    /// moved `by`. Costs nothing when neither changed.
    pub fn show(&self, revision: i64, document: &Arc<Document>, layers: impl FnOnce() -> Vec<String>, by: [f32; 2]) {
        // Editors get what is saved, which their own edits build on.
        if self.design.editable { return; }
        let mut scene = lock(&self.design.scene);
        let same = scene.shown.as_ref().is_some_and(|(r, doc)| *r == revision && Arc::ptr_eq(doc, document));
        if same && scene.held.by == by { return; }
        scene.held = if by == [0.0; 2] { Held::default() } else { Held { layers: layers(), by } };
        scene.shown = Some((revision, document.clone()));
        scene.turn += 1;
        drop(scene);
        self.design.changed.notify_all();
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.design.revoke();
        lock(&self.state.links).remove(&self.token);
        self.design.touch();
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.state.stopped.store(true, Ordering::Release);
        let waiting = lock(&self.state.streams.0);
        self.state.streams.1.notify_all();
        drop(waiting);
        for design in lock(&self.state.links).values() {
            design.revoke();
            design.touch();
        }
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

/// Says why in words the guest is shown.
fn refused(status: u16, reason: &str) -> Reply {
    reply(status, "text/plain; charset=utf-8", reason.as_bytes())
}

fn error(status: u16) -> Reply {
    reply(status, "text/plain", "Unavailable".as_bytes())
}

/// A file `scripts/build-viewer.sh` compressed.
fn packed(mime: &'static str, data: Arc<[u8]>) -> Reply {
    let mut file = reply_kept(200, mime, KEPT, data);
    if let Some(h) = crate::header("Content-Encoding", "gzip") { file.add_header(h); }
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

    fn authorized(&self, req: &Request, id: &str) -> Option<Arc<Design>> {
        let token = header(req, "Authorization")?.strip_prefix("Bearer ")?;
        lock(&self.links).get(token).filter(|d| d.target.design == id).cloned()
    }

    fn respond(self: &Arc<Self>, db: &Db, req: Request, downloads: &image::Downloads) {
        let action = req.url().strip_prefix("/design/").and_then(|p| p.split_once('/'));
        let reply = match action {
            Some((id, "edit")) if self.accepts(&req, &Method::Post) => match self.authorized(&req, id) {
                Some(design) if design.editable => return self.edit(design, req),
                _ => error(403),
            },
            Some((id, "export")) if self.accepts(&req, &Method::Post) => match self.authorized(&req, id) {
                Some(design) if design.editable => return self.export(design, req),
                _ => error(403),
            },
            _ if !self.accepts(&req, &Method::Get) => error(404),
            Some((id, "live")) => match self.open_stream(db, &req, id) {
                Ok(stream) => return stream.run(req),
                Err(503) => {
                    let mut busy = error(503);
                    if let Some(h) = crate::header("Retry-After", "2") { busy.add_header(h); }
                    busy
                }
                Err(status) => error(status),
            },
            Some((id, "image")) => match self.authorized(&req, id) {
                Some(design) => return design.image(db, req, downloads),
                None => error(403),
            },
            Some((id, "picture")) => match self.authorized(&req, id) {
                Some(design) if design.editable => design.picture(db, &req),
                _ => error(403),
            },
            _ => self.handle(&req),
        };
        if !self.stopped.load(Ordering::Acquire) {
            let _ = req.respond(reply);
        }
    }

    fn handle(&self, req: &Request) -> Reply {
        static JS: OnceLock<Arc<[u8]>> = OnceLock::new();
        static WASM: OnceLock<Arc<[u8]>> = OnceLock::new();
        static EDITOR_JS: OnceLock<Arc<[u8]>> = OnceLock::new();
        static EDITOR: OnceLock<Arc<[u8]>> = OnceLock::new();
        let url = req.url();
        match url.split_once('?').map_or(url, |(path, _)| path) {
            "/viewer.js" => return packed("text/javascript", JS.get_or_init(|| include_bytes!("../viewer/viewer.js.gz").as_slice().into()).clone()),
            "/viewer.wasm" => return packed("application/wasm", WASM.get_or_init(|| include_bytes!("../viewer/viewer.wasm.gz").as_slice().into()).clone()),
            "/editor.js" => return packed("text/javascript", EDITOR_JS.get_or_init(|| include_bytes!("../viewer/editor.js.gz").as_slice().into()).clone()),
            "/editor.wasm" => return packed("application/wasm", EDITOR.get_or_init(|| include_bytes!("../viewer/editor.wasm.gz").as_slice().into()).clone()),
            "/.well-known/sheet-viewer" => return reply(200, "text/plain", self.probe.as_bytes()),
            path => {
                if let Some(face) = path.strip_prefix("/font/") {
                    return sheet_render::fonts::file(face).map_or_else(|| error(404), |data| reply_kept(200, "font/ttf", KEPT, data));
                }
                if let Some(name) = path.strip_prefix("/shader/") {
                    let source = sheet_shaders::get(name).ok_or(404).and_then(|s| sheet_shaders::element::wgsl(s).map_err(|_| 503));
                    return source.map_or_else(error, |wgsl| reply_kept(200, "text/plain; charset=utf-8", KEPT, wgsl.into_bytes()));
                }
            }
        }
        if url.strip_prefix("/design/").is_some_and(valid_id) {
            return reply(200, "text/html; charset=utf-8", &include_bytes!("../viewer/index.html")[..]);
        }
        if url.strip_prefix("/edit/").is_some_and(valid_id) {
            return reply(200, "text/html; charset=utf-8", &include_bytes!("../viewer/editor.html")[..]);
        }
        error(404)
    }

    fn wait_for_guests(&self) {
        let waiting = lock(&self.streams.0);
        let idle = |count: &mut usize| *count == 0 && !self.stopped.load(Ordering::Acquire);
        drop(self.streams.1.wait_while(waiting, idle).unwrap_or_else(|e| e.into_inner()));
    }

    fn viewed(&self) -> Vec<Arc<Design>> {
        lock(&self.links).values().filter(|d| !lock(&d.room).0.is_empty()).cloned().collect()
    }

    /// Reads each viewed design again after every save.
    fn follow(&self, db: &Db) {
        while !self.stopped.load(Ordering::Acquire) {
            self.wait_for_guests();
            let seen = db.edit_generation();
            for design in self.viewed() { let _ = design.refresh(db); }
            db.wait_for_edit(seen, RECHECK);
        }
    }
}

impl Design {
    fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
        drop(lock(&self.saving));
    }

    fn touch(&self) {
        lock(&self.scene).turn += 1;
        self.changed.notify_all();
    }

    /// Picks up the saved design, or says why guests can't have it.
    fn refresh(&self, db: &Db) -> Result<(), u16> {
        let id = &self.target.design;
        let assets = db.asset_stamp().map_err(|_| 503u16)?;
        let revision = match db.live_design_revision(id) {
            Ok(Some(revision)) => revision,
            Ok(None) => {
                let mut scene = lock(&self.scene);
                if scene.saved.take().is_some() || self.editable {
                    scene.turn += 1;
                    drop(scene);
                    self.changed.notify_all();
                }
                return Err(410);
            }
            Err(_) => return Err(503),
        };
        if self.editable { return self.refresh_whole(db, assets); }
        let current = |scene: &Scene| scene.saved.as_ref().is_some_and(|(r, _)| *r >= revision) && scene.assets >= assets;
        if current(&lock(&self.scene)) { return Ok(()); }
        let (revision, document) = db.live_document(id).map_err(|e| unread(&e))?;
        let mut scene = lock(&self.scene);
        if scene.saved.as_ref().is_none_or(|(r, _)| *r <= revision) { scene.saved = Some((revision, document)); }
        scene.assets = scene.assets.max(assets);
        scene.turn += 1;
        drop(scene);
        self.changed.notify_all();
        Ok(())
    }

    fn strip(&self, document: &Arc<Document>) -> Arc<Document> {
        let mut last = lock(&self.stripped);
        if let Some((from, guest)) = &*last && Arc::ptr_eq(from, document) { return guest.clone(); }
        let guest = Arc::new(sheet_css::selector::guest_document(document));
        *last = Some((document.clone(), guest.clone()));
        guest
    }
}
