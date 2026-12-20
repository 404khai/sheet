//! One dedicated, read-only loopback listener for the owner's hostname.
//! Each tab owns a revocable link. Neither a design ID nor another tab's
//! credential grants access to a design.
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use sheet_db::{Db, b64};
use tiny_http::{Method, Request, Response, Server};

#[cfg(test)]
mod tests;
mod updates;
mod shader;

const GUEST_TTL: Duration = Duration::from_secs(18);
const WORKERS: usize = 8;
const WARM_WORKERS: usize = 3;
const MAX_PREPARED: usize = 24;
const MAX_RESPONSES: usize = 256;
const MAX_BYTES: usize = 128 * 1024 * 1024;
const MAX_WARM_BYTES: usize = 96 * 1024 * 1024;

pub struct Target {
    pub design: String,
    pub branch: Option<String>,
    pub branch_name: String,
    pub page: sheet_model::PageId,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Guest {
    pub name: String,
    pub color: usize,
}

struct Visitor {
    key: String,
    guest: Guest,
    seen: Instant,
}

#[derive(Default)]
struct Room(Vec<Visitor>);

impl Room {
    fn active(&mut self, now: Instant) -> Vec<Guest> {
        self.0.retain(|v| now.saturating_duration_since(v.seen) < GUEST_TTL);
        self.0.iter().map(|v| v.guest.clone()).collect()
    }

    fn visit(&mut self, key: &str, now: Instant) -> Option<Guest> {
        self.0.retain(|v| now.saturating_duration_since(v.seen) < GUEST_TTL);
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
                self.0.push(Visitor { key: key.into(), guest: guest.clone(), seen: now });
                return Some(guest);
            }
        }
        None
    }
}

pub struct Viewer {
    state: Arc<State>,
    server: Arc<Server>,
}

enum WarmJob {
    Discover(Weak<Design>),
    Page(Weak<Design>, String, usize),
}

struct State {
    host: String,
    probe: String,
    links: Mutex<HashMap<String, Arc<Design>>>,
    warm_queue: Mutex<VecDeque<WarmJob>>,
    warm_ready: Condvar,
    stopped: AtomicBool,
    accent: Mutex<String>,
}

pub struct Link {
    state: Arc<State>,
    token: String,
    design: Arc<Design>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum InflightKey {
    Doc(i64),
    Preview(String, usize),
    Render(String, usize, Artwork),
}

#[derive(Default)]
struct Inflight {
    active: Mutex<HashSet<InflightKey>>,
    done: Condvar,
}

struct InflightGuard<'a> {
    inflight: &'a Inflight,
    key: InflightKey,
}

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        self.inflight.active.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        self.inflight.done.notify_all();
    }
}

impl Inflight {
    /// Wait if another worker is already computing `key`, or claim it with an RAII guard.
    fn claim_or_wait(&self, key: InflightKey) -> Option<InflightGuard<'_>> {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if active.contains(&key) {
            let _active = self.done.wait_while(active, |set| set.contains(&key)).unwrap_or_else(|e| e.into_inner());
            return None;
        }
        active.insert(key.clone());
        Some(InflightGuard { inflight: self, key })
    }
}

struct Design {
    target: Target,
    room: Mutex<Room>,
    cache: Mutex<PageCache>,
    inflight: Inflight,
    remote: sheet_render::Images,
    revoked: AtomicBool,
}

#[derive(Default)]
struct PageCache {
    stamp: (i64, i64, u64),
    version: String,
    warmed_version: String,
    doc: Option<Arc<sheet_model::Document>>,
    doc_name: String,
    page_ids: Vec<sheet_model::PageId>,
    page_names: Vec<String>,
    default_index: usize,
    prepared: VecDeque<(usize, Arc<sheet_render::capture::PagePreview>)>,
    responses: HashMap<(usize, Artwork), Arc<[u8]>>,
    order: VecDeque<(usize, Artwork)>,
    total_bytes: usize,
    overview_bytes: usize,
}

impl PageCache {
    fn touch_prepared(&mut self, index: usize) -> Option<Arc<sheet_render::capture::PagePreview>> {
        let pos = self.prepared.iter().position(|(i, _)| *i == index)?;
        let entry = self.prepared.remove(pos)?;
        let preview = entry.1.clone();
        self.prepared.push_back(entry);
        Some(preview)
    }

    fn insert_prepared(&mut self, index: usize, preview: Arc<sheet_render::capture::PagePreview>) -> Arc<sheet_render::capture::PagePreview> {
        if let Some(existing) = self.touch_prepared(index) {
            return existing;
        }
        if self.prepared.len() >= MAX_PREPARED {
            self.prepared.pop_front();
        }
        self.prepared.push_back((index, preview.clone()));
        preview
    }

    fn insert_response(&mut self, index: usize, artwork: Artwork, bytes: Arc<[u8]>) {
        if self.responses.contains_key(&(index, artwork)) {
            return;
        }
        while self.order.len() >= MAX_RESPONSES
            || (!self.order.is_empty() && self.total_bytes + bytes.len() > MAX_BYTES)
        {
            let victim = self.order.iter().position(|&(_, a)| a.versioned())
                .or_else(|| self.order.iter().position(|&(_, a)| a == Artwork::Overview))
                .or_else(|| self.order.iter().position(|&(_, a)| a == Artwork::FastOverview))
                .unwrap_or(0);
            if let Some(evicted_key) = self.order.remove(victim)
                && let Some(evicted) = self.responses.remove(&evicted_key)
            {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.len());
                if matches!(evicted_key.1, Artwork::Overview | Artwork::FastOverview) {
                    self.overview_bytes = self.overview_bytes.saturating_sub(evicted.len());
                }
            }
        }
        self.total_bytes += bytes.len();
        if matches!(artwork, Artwork::Overview | Artwork::FastOverview) {
            self.overview_bytes += bytes.len();
        }
        self.responses.insert((index, artwork), bytes);
        self.order.push_back((index, artwork));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Artwork {
    Overview,
    FastOverview,
    Atlas,
    Shader(usize),
    Tile { level: i8, column: u32, row: u32 },
}

impl Artwork {
    fn versioned(self) -> bool {
        matches!(self, Self::Tile { .. } | Self::Shader(_))
    }

    fn mime(self) -> &'static str {
        match self { Self::Tile { .. } => "image/png", _ => "application/octet-stream" }
    }
}

fn random_key() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| "Could not generate a private link. Try sharing again.")?;
    Ok(b64::encode_url(&bytes))
}

impl Viewer {
    pub fn start(path: &Path, host: String, port: u16) -> Result<Self, String> {
        let server = Arc::new(Server::http((Ipv4Addr::LOCALHOST, port))
            .map_err(|_| format!("Sharing port {port} is busy. Close the other copy of Sheet or free this port and retry."))?);
        let state = Arc::new(State {
            host,
            probe: random_key()?,
            links: Mutex::default(),
            warm_queue: Mutex::default(),
            warm_ready: Condvar::new(),
            stopped: AtomicBool::new(false),
            accent: Mutex::new("mono".into()),
        });
        let viewer = Self { state, server };
        let updates = updates::start(viewer.state.clone(), path)?;
        for _ in 0..WORKERS {
            let db = Db::open_worker(path).map_err(|_| "Could not open the design library. Reopen this file and try again.")?;
            let state = viewer.state.clone();
            let server = viewer.server.clone();
            let updates = updates.clone();
            std::thread::Builder::new().name("sheet-viewer".into()).spawn(move || {
                while !state.stopped.load(Ordering::Acquire) {
                    let Ok(req) = server.recv() else { break };
                    state.dispatch(&db, req, &updates);
                }
            }).map_err(|_| "Could not start the viewer. Close unused tabs and try again.")?;
        }
        for _ in 0..WARM_WORKERS {
            let db = Db::open_worker(path).map_err(|_| "Could not open the design library. Reopen this file and try again.")?;
            let state = viewer.state.clone();
            std::thread::Builder::new().name("sheet-viewer-warm".into()).spawn(move || {
                state.warm_loop(&db);
            }).map_err(|_| "Could not start the viewer prewarmer. Close unused tabs and try again.")?;
        }
        Ok(viewer)
    }

    pub fn host(&self) -> &str { &self.state.host }
    pub fn probe(&self) -> &str { &self.state.probe }

    /// The owner's accent id ("blue", "mono", …). Guests pick it up on their next heartbeat.
    pub fn set_accent(&self, accent: &str) {
        if accent.is_empty() || accent.len() > 16 || !accent.bytes().all(|b| b.is_ascii_lowercase()) { return; }
        let mut current = self.state.accent.lock().unwrap_or_else(|e| e.into_inner());
        if *current != accent { accent.clone_into(&mut current); }
    }

    pub fn share(&self, target: Target) -> Result<Link, String> {
        if !valid_id(&target.design) { return Err("This design has an invalid ID. Duplicate it and share the copy.".into()); }
        let token = random_key()?;
        let design = Arc::new(Design {
            target,
            room: Mutex::default(),
            cache: Mutex::default(),
            inflight: Inflight::default(),
            revoked: AtomicBool::new(false),
            remote: sheet_render::Images::new(Arc::new(|_| None), true),
        });
        self.state.links.lock().unwrap_or_else(|e| e.into_inner()).insert(token.clone(), design.clone());
        // Pre-warm all pages immediately so first load and page switches hit RAM.
        self.state.enqueue_discover(&design);
        Ok(Link { state: self.state.clone(), token, design })
    }
}

impl Link {
    pub fn url(&self) -> String {
        // The secret share ID stays out of the request path and proxy URL logs.
        format!("https://{}/design/{}#{}", self.state.host, self.design.target.design, self.token)
    }

    pub fn guests(&self) -> Vec<Guest> {
        self.design.room.lock().unwrap_or_else(|e| e.into_inner()).active(Instant::now())
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.design.revoked.store(true, Ordering::Release);
        self.state.links.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.token);
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.state.stopped.store(true, Ordering::Release);
        self.state.warm_ready.notify_all();
        for _ in 0..WORKERS { self.server.unblock(); }
    }
}

type Reply = Response<Cursor<Arc<[u8]>>>;

fn reply(status: u16, mime: &str, data: impl Into<Arc<[u8]>>) -> Reply {
    let bytes = data.into();
    let headers = [
        ("Content-Type", mime),
        ("Cache-Control", "private, no-store, no-transform"),
        ("Referrer-Policy", "no-referrer"),
        ("X-Content-Type-Options", "nosniff"),
        ("X-Robots-Tag", "noindex, nofollow"),
        ("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src data: blob: 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"),
    ].into_iter().filter_map(|(k, v)| crate::header(k, v)).collect();
    Response::new(tiny_http::StatusCode(status), headers, Cursor::new(bytes.clone()), Some(bytes.len()), None)
        .with_chunked_threshold(usize::MAX)
}

fn error(status: u16) -> Reply {
    reply(status, "text/plain", "Unavailable".as_bytes())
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
    fn accepts(&self, req: &Request) -> bool {
        req.method() == &Method::Get && header(req, "Host").is_some_and(|h| h.eq_ignore_ascii_case(&self.host))
    }

    fn authorized(&self, req: &Request, id: &str) -> Option<Arc<Design>> {
        let token = header(req, "Authorization")?.strip_prefix("Bearer ")?;
        self.links.lock().unwrap_or_else(|e| e.into_inner()).get(token).filter(|d| d.target.design == id).cloned()
    }

    fn enqueue_discover(&self, design: &Arc<Design>) {
        if self.stopped.load(Ordering::Acquire) || design.revoked.load(Ordering::Acquire) {
            return;
        }
        let mut queue = self.warm_queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.push_back(WarmJob::Discover(Arc::downgrade(design)));
        self.warm_ready.notify_one();
    }

    fn warm_loop(&self, db: &Db) {
        loop {
            let job = {
                let mut queue = self.warm_queue.lock().unwrap_or_else(|e| e.into_inner());
                while queue.is_empty() && !self.stopped.load(Ordering::Acquire) {
                    queue = self.warm_ready.wait(queue).unwrap_or_else(|e| e.into_inner());
                }
                if self.stopped.load(Ordering::Acquire) {
                    return;
                }
                queue.pop_front()
            };
            let Some(job) = job else { continue };
            match job {
                WarmJob::Discover(weak) => {
                    let Some(design) = weak.upgrade() else { continue };
                    if design.revoked.load(Ordering::Acquire) { continue; }
                    let Ok(Some(revision)) = db.live_design_revision(&design.target.design, design.target.branch.as_deref()) else { continue };
                    let Ok(version) = design.version(db, revision) else { continue };
                    if design.ensure_doc(db, revision, &version).is_err() { continue; }
                    let pages_to_warm = {
                        let mut cache = design.cache.lock().unwrap_or_else(|e| e.into_inner());
                        if cache.version != version || cache.warmed_version == version {
                            continue;
                        }
                        cache.warmed_version = version.clone();
                        let count = cache.page_ids.len();
                        let default_idx = cache.default_index.min(count.saturating_sub(1));
                        let mut order = Vec::with_capacity(count);
                        if count > 0 {
                            order.push(default_idx);
                            for dist in 1..count {
                                if default_idx + dist < count { order.push(default_idx + dist); }
                                if dist <= default_idx { order.push(default_idx - dist); }
                            }
                        }
                        order.retain(|&i| !cache.responses.contains_key(&(i, Artwork::FastOverview)));
                        order
                    };
                    if !pages_to_warm.is_empty() {
                        let mut queue = self.warm_queue.lock().unwrap_or_else(|e| e.into_inner());
                        for idx in pages_to_warm {
                            queue.push_back(WarmJob::Page(Arc::downgrade(&design), version.clone(), idx));
                        }
                        self.warm_ready.notify_all();
                    }
                }
                WarmJob::Page(weak, version, index) => {
                    let Some(design) = weak.upgrade() else { continue };
                    if self.stopped.load(Ordering::Acquire) || design.revoked.load(Ordering::Acquire) { continue; }
                    let should_warm = {
                        let cache = design.cache.lock().unwrap_or_else(|e| e.into_inner());
                        cache.version == version
                            && index < cache.page_ids.len()
                            && !cache.responses.contains_key(&(index, Artwork::FastOverview))
                            && cache.overview_bytes < MAX_WARM_BYTES
                    };
                    if should_warm {
                        let _ = design.render_cached(db, &version, index, Artwork::FastOverview);
                    }
                }
            }
        }
    }

    fn handle(&self, db: &Db, req: &Request) -> Reply {
        if !self.accepts(req) {
            return error(404);
        }
        match req.url() {
            "/viewer.css" => return reply(200, "text/css", &include_bytes!("../../../../site/viewer/viewer.css")[..]),
            "/viewer.js" => {
                let mut script = reply(200, "text/javascript", &include_bytes!("../../../../site/viewer/viewer.js.gz")[..]);
                if let Some(h) = crate::header("Content-Encoding", "gzip") { script.add_header(h); }
                return script;
            }
            "/loader-ring.svg" => return reply(200, "image/svg+xml", &include_bytes!("../../../apps/sheet/icons/glyphwork/solid/loader-ring.svg")[..]),
            "/geist.ttf" => return reply(200, "font/ttf", &include_bytes!("../../sheet-render/fonts/geist-latin.ttf")[..]),
            "/.well-known/sheet-viewer" => return reply(200, "text/plain", self.probe.as_bytes()),
            _ => {}
        }
        let Some(path) = req.url().strip_prefix("/design/") else { return error(404) };
        if valid_id(path) {
            return reply(200, "text/html; charset=utf-8", &include_bytes!("../../../../site/viewer/index.html")[..]);
        }
        let Some((id, action)) = path.split_once('/') else { return error(404) };
        let Some(design) = self.authorized(req, id) else { return error(403) };
        let response = match action {
            "session" => design.presence(self, db, header(req, "X-Sheet-Guest")),
            "page" => design.page(self, db, None, Artwork::Overview, None),
            "fast" => design.page(self, db, None, Artwork::FastOverview, None),
            "previews" => design.page(self, db, None, Artwork::Atlas, None),
            _ => {
                let mut parts = action.split('/');
                let kind = parts.next();
                let Some(index) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                let artwork = match kind {
                    Some("page" | "detail") => Artwork::Overview,
                    Some("fast") => Artwork::FastOverview,
                    Some("shader") => {
                        let Some(slot) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                        Artwork::Shader(slot)
                    }
                    Some("tile") => {
                        let Some(level) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                        let Some(column) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                        let Some(row) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                        Artwork::Tile { level, column, row }
                    }
                    _ => return error(404),
                };
                if parts.next().is_some() { return error(404); }
                design.page(self, db, Some(index), artwork, header(req, "X-Sheet-Version"))
            }
        };
        if design.revoked.load(Ordering::Acquire) { error(410) } else { response }
    }
}

impl Design {
    fn version_stamp(&self, db: &Db, revision: i64) -> Result<((i64, i64, u64), String), sheet_db::DbError> {
        let assets = db.asset_stamp()?;
        let remote = self.remote.generation();
        Ok(((revision, assets, remote), format!("{revision}:{assets}:{remote}")))
    }

    fn version(&self, db: &Db, revision: i64) -> Result<String, sheet_db::DbError> {
        self.version_stamp(db, revision).map(|(_, v)| v)
    }

    fn presence(self: &Arc<Self>, state: &State, db: &Db, key: Option<&str>) -> Reply {
        let Some(key) = key.filter(|s| valid_guest(s)) else { return error(400) };
        let t = &self.target;
        let Ok(Some(revision)) = db.live_design_revision(&t.design, t.branch.as_deref()) else { return error(410) };
        let Ok(version) = self.version(db, revision) else { return error(503) };
        let now = Instant::now();
        let mut room = self.room.lock().unwrap_or_else(|e| e.into_inner());
        let Some(guest) = room.visit(key, now) else { return error(429) };
        let guests = room.active(now);
        drop(room);
        let accent = state.accent.lock().unwrap_or_else(|e| e.into_inner()).clone();
        reply(200, "application/json", json!({"version":version, "guests":guests, "you":guest.name, "accent":accent}).to_string().into_bytes())
    }

    fn ensure_doc(&self, db: &Db, revision: i64, expected_version: &str) -> Result<String, u16> {
        loop {
            {
                let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                if cache.version == expected_version && cache.doc.is_some() {
                    return Ok(cache.version.clone());
                }
            }
            if self.revoked.load(Ordering::Acquire) { return Err(410); }
            let Some(_guard) = self.inflight.claim_or_wait(InflightKey::Doc(revision)) else {
                continue;
            };
            {
                let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                if cache.version == expected_version && cache.doc.is_some() {
                    return Ok(cache.version.clone());
                }
            }
            let t = &self.target;
            let Ok((doc_rev, doc)) = db.live_document(&t.design, t.branch.as_deref()) else { return Err(410) };
            let Ok((doc_stamp, doc_version)) = self.version_stamp(db, doc_rev) else { return Err(503) };
            let pages = doc.pages();
            let default_index = pages.iter().position(|p| p.id == t.page).unwrap_or(0);
            let page_ids: Vec<_> = pages.iter().map(|p| p.id.clone()).collect();
            let page_names: Vec<_> = pages.iter().map(|p| p.name.clone()).collect();
            let doc_name = doc.name.clone();
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.doc.is_none() || doc_stamp > cache.stamp {
                *cache = PageCache {
                    stamp: doc_stamp,
                    version: doc_version.clone(),
                    warmed_version: String::new(),
                    doc: Some(doc),
                    doc_name,
                    page_ids,
                    page_names,
                    default_index,
                    ..Default::default()
                };
            }
            return Ok(cache.version.clone());
        }
    }

    fn get_or_prepare_preview(&self, db: &Db, version: &str, index: usize) -> Result<Arc<sheet_render::capture::PagePreview>, u16> {
        loop {
            let doc_and_page = {
                let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                if cache.version != version { return Err(409); }
                if let Some(hit) = cache.touch_prepared(index) {
                    return Ok(hit);
                }
                let Some(doc) = cache.doc.clone() else { return Err(503) };
                let Some(page_id) = cache.page_ids.get(index).cloned() else { return Err(404) };
                (doc, page_id)
            };
            if self.revoked.load(Ordering::Acquire) { return Err(410); }
            let Some(_guard) = self.inflight.claim_or_wait(InflightKey::Preview(version.to_owned(), index)) else {
                continue;
            };
            {
                let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                if cache.version != version { return Err(409); }
                if let Some(hit) = cache.touch_prepared(index) {
                    return Ok(hit);
                }
            }
            let (doc, page_id) = doc_and_page;
            let images = self.remote.web_preview(crate::tools::design_images(db, &doc).asset_source());
            let built = Arc::new(sheet_render::capture::page_preview(doc, &page_id, &images));
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.version == version {
                return Ok(cache.insert_prepared(index, built));
            }
            return Ok(built);
        }
    }

    fn render_cached(&self, db: &Db, version: &str, index: usize, artwork: Artwork) -> Result<Arc<[u8]>, u16> {
        loop {
            {
                let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                if cache.version == version
                    && let Some(hit) = cache.responses.get(&(index, artwork))
                {
                    return Ok(hit.clone());
                }
            }
            if self.revoked.load(Ordering::Acquire) { return Err(410); }
            let Some(_guard) = self.inflight.claim_or_wait(InflightKey::Render(version.to_owned(), index, artwork)) else {
                continue;
            };
            let (doc_name, page_names, atlas) = {
                let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                if cache.version != version { return Err(409); }
                if let Some(hit) = cache.responses.get(&(index, artwork)) {
                    return Ok(hit.clone());
                }
                let atlas = (artwork == Artwork::Atlas).then(|| (cache.doc.clone(), cache.page_ids.clone()));
                (cache.doc_name.clone(), cache.page_names.clone(), atlas)
            };
            let bytes: Arc<[u8]> = if let Artwork::Shader(slot) = artwork {
                let preview = self.get_or_prepare_preview(db, version, index)?;
                shader::response(&preview, slot)?
            } else if let Artwork::Tile { level, column, row } = artwork {
                match self.get_or_prepare_preview(db, version, index)?.tile(level, column, row) {
                    Ok(image) => image.bytes.into(),
                    Err(sheet_render::CaptureError::InvalidPreview(_)) => return Err(404),
                    Err(_) => return Err(503),
                }
            } else {
                let mut meta = json!({
                    "name": doc_name, "branch": self.target.branch_name, "version": version,
                    "pages": page_names, "index": index, "more": false,
                });
                let image = if let Some((Some(doc), ids)) = atlas {
                    let images = self.remote.web_preview(crate::tools::design_images(db, &doc).asset_source());
                    let (image, pages) = sheet_render::capture::page_atlas(doc, &ids, &images).map_err(|_| 503u16)?;
                    meta["previews"] = pages.into_iter().map(|p| json!({
                        "region": p.region, "layers": p.layers, "crop": p.crop,
                    })).collect();
                    image
                } else {
                    let preview = self.get_or_prepare_preview(db, version, index)?;
                    meta["region"] = json!(preview.region());
                    meta["layers"] = json!(preview.layers);
                    if !preview.surfaces.is_empty() {
                        meta["motion"] = preview.surfaces.iter().map(|surface| json!(surface.bounds)).collect();
                    }
                    let rendered = if artwork == Artwork::FastOverview { preview.fast_overview() } else { preview.overview() };
                    rendered.map_err(|_| 503u16)?
                };
                meta["mime"] = json!(image.format.mime());
                let mut data = meta.to_string().into_bytes();
                data.reserve(1 + image.bytes.len());
                data.push(b'\n');
                data.extend_from_slice(&image.bytes);
                data.into()
            };
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.version == version {
                cache.insert_response(index, artwork, bytes.clone());
            }
            return Ok(bytes);
        }
    }

    fn page(self: &Arc<Self>, state: &State, db: &Db, requested: Option<usize>, artwork: Artwork, expected: Option<&str>) -> Reply {
        let t = &self.target;
        let Ok(Some(revision)) = db.live_design_revision(&t.design, t.branch.as_deref()) else { return error(410) };
        let Ok(version) = self.version(db, revision) else { return error(503) };
        if artwork.versioned() && expected != Some(version.as_str()) {
            return error(409);
        }

        // Fast path: cache hit on current version.
        let mut loaded_version = version.clone();
        {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.version == version && cache.doc.is_some() {
                let page_count = cache.page_ids.len();
                if artwork.versioned() && requested.is_none_or(|i| i >= page_count) {
                    return error(404);
                }
                let index = requested.filter(|&i| i < page_count).unwrap_or(cache.default_index);
                if let Some(hit) = cache.responses.get(&(index, artwork)) {
                    return reply(200, artwork.mime(), hit.clone());
                }
            } else {
                drop(cache);
                match self.ensure_doc(db, revision, &version) {
                    Ok(v) => loaded_version = v,
                    Err(code) => return error(code),
                }
                if artwork.versioned() && expected != Some(loaded_version.as_str()) {
                    return error(409);
                }
                // A new visitor needs the atlas. A live edit only needs the
                // requested page, even when agents are saving many revisions.
                if artwork == Artwork::Atlas { state.enqueue_discover(self); }
            }
        }

        let (index, artwork) = {
            let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            let page_count = cache.page_ids.len();
            if artwork.versioned() && requested.is_none_or(|i| i >= page_count) {
                return error(404);
            }
            let idx = requested.filter(|&i| i < page_count).unwrap_or(cache.default_index);
            if idx >= page_count { return error(404); }
            let artwork = if artwork == Artwork::Atlas && page_count == 1 { Artwork::FastOverview } else { artwork };
            (idx, artwork)
        };

        match self.render_cached(db, &loaded_version, index, artwork) {
            Ok(bytes) => reply(200, artwork.mime(), bytes),
            Err(code) => error(code),
        }
    }
}
