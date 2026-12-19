//! One dedicated, read-only loopback listener for the owner's hostname.
//! Each tab owns a revocable link. Neither a design ID nor another tab's
//! credential grants access to a design.
use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use sheet_db::{Db, b64};
use tiny_http::{Method, Request, Response, Server};

#[cfg(test)]
mod tests;

const GUEST_TTL: Duration = Duration::from_secs(18);
const WORKERS: usize = 3;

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

struct State {
    host: String,
    probe: String,
    links: Mutex<HashMap<String, Arc<Design>>>,
    stopped: AtomicBool,
}

pub struct Link {
    state: Arc<State>,
    token: String,
    design: Arc<Design>,
}

struct Design {
    target: Target,
    room: Mutex<Room>,
    cache: Mutex<PageCache>,
    remote: sheet_render::Images,
    revoked: AtomicBool,
}

#[derive(Default)]
struct PageCache {
    version: String,
    prepared: Option<(usize, sheet_render::capture::PagePreview)>,
    responses: VecDeque<CachedPage>,
}

#[derive(Clone, Copy, PartialEq)]
enum Artwork {
    Overview,
    Tile { level: i8, column: u32, row: u32 },
}

impl Artwork {
    fn mime(self) -> &'static str {
        match self { Self::Tile { .. } => "image/png", _ => "application/octet-stream" }
    }
}

struct CachedPage {
    index: usize,
    artwork: Artwork,
    bytes: Arc<[u8]>,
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
            host, probe: random_key()?, links: Mutex::default(), stopped: AtomicBool::new(false),
        });
        let viewer = Self { state, server };
        for _ in 0..WORKERS {
            let db = Db::open_worker(path).map_err(|_| "Could not open the design library. Reopen this file and try again.")?;
            let state = viewer.state.clone();
            let server = viewer.server.clone();
            std::thread::Builder::new().name("sheet-viewer".into()).spawn(move || {
                while !state.stopped.load(Ordering::Acquire) {
                    let Ok(req) = server.recv() else { break };
                    let response = state.handle(&db, &req);
                    if !state.stopped.load(Ordering::Acquire) {
                        let _ = req.respond(response);
                    }
                }
            }).map_err(|_| "Could not start the viewer. Close unused tabs and try again.")?;
        }
        Ok(viewer)
    }

    pub fn host(&self) -> &str { &self.state.host }
    pub fn probe(&self) -> &str { &self.state.probe }

    pub fn share(&self, target: Target) -> Result<Link, String> {
        if !valid_id(&target.design) { return Err("This design has an invalid ID. Duplicate it and share the copy.".into()); }
        let token = random_key()?;
        let design = Arc::new(Design {
            target, room: Mutex::default(), cache: Mutex::default(), revoked: AtomicBool::new(false),
            remote: sheet_render::Images::new(Arc::new(|_| None), true),
        });
        self.state.links.lock().unwrap_or_else(|e| e.into_inner()).insert(token.clone(), design.clone());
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

impl State {
    fn handle(&self, db: &Db, req: &Request) -> Reply {
        let header = |key: &'static str| req.headers().iter().find(|h| h.field.equiv(key)).map(|h| h.value.as_str());
        if req.method() != &Method::Get || !header("Host").is_some_and(|h| h.eq_ignore_ascii_case(&self.host)) {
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
        let Some(token) = header("Authorization").and_then(|v| v.strip_prefix("Bearer ")) else { return error(403) };
        let design = self.links.lock().unwrap_or_else(|e| e.into_inner()).get(token).cloned();
        let Some(design) = design.filter(|d| d.target.design == id) else { return error(403) };
        let response = match action {
            "session" => design.presence(db, header("X-Sheet-Guest")),
            "page" => design.page(db, None, Artwork::Overview, None),
            _ => {
                let mut parts = action.split('/');
                let kind = parts.next();
                let Some(index) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                let artwork = match kind {
                    Some("page" | "detail") => Artwork::Overview,
                    Some("tile") => {
                        let Some(level) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                        let Some(column) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                        let Some(row) = parts.next().and_then(|s| s.parse().ok()) else { return error(404) };
                        Artwork::Tile { level, column, row }
                    }
                    _ => return error(404),
                };
                if parts.next().is_some() { return error(404); }
                design.page(db, Some(index), artwork, header("X-Sheet-Version"))
            }
        };
        if design.revoked.load(Ordering::Acquire) { error(410) } else { response }
    }
}

impl Design {
    fn version(&self, db: &Db, revision: i64) -> Result<String, sheet_db::DbError> {
        Ok(format!("{revision}:{}:{}", db.asset_stamp()?, self.remote.generation()))
    }

    fn presence(&self, db: &Db, key: Option<&str>) -> Reply {
        let Some(key) = key.filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())) else { return error(400) };
        let t = &self.target;
        let Ok(Some(revision)) = db.live_design_revision(&t.design, t.branch.as_deref()) else { return error(410) };
        let Ok(version) = self.version(db, revision) else { return error(503) };
        let now = Instant::now();
        let mut room = self.room.lock().unwrap_or_else(|e| e.into_inner());
        let Some(guest) = room.visit(key, now) else { return error(429) };
        let guests = room.active(now);
        drop(room);
        reply(200, "application/json", json!({"version":version, "guests":guests, "you":guest.name}).to_string().into_bytes())
    }

    fn page(&self, db: &Db, requested: Option<usize>, artwork: Artwork, expected: Option<&str>) -> Reply {
        // Read after taking the render lock. A queued request cannot roll back
        // the cache to an older revision or spin waiting for edits to stop.
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let t = &self.target;
        let Ok((revision, doc)) = db.live_document(&t.design, t.branch.as_deref()) else { return error(410) };
        let Ok(version) = self.version(db, revision) else { return error(503) };
        let pages = doc.pages();
        if matches!(artwork, Artwork::Tile { .. }) {
            if expected != Some(version.as_str()) { return error(409); }
            if requested.is_none_or(|i| i >= pages.len()) { return error(404); }
        }
        let index = requested.filter(|&i| i < pages.len()).unwrap_or_else(||
            pages.iter().position(|p| p.id == t.page).unwrap_or(0));
        if cache.version != version {
            *cache = PageCache { version, ..Default::default() };
        }
        if let Some(hit) = cache.responses.iter().find(|p| p.index == index && p.artwork == artwork) {
            return reply(200, artwork.mime(), hit.bytes.clone());
        }
        if self.revoked.load(Ordering::Acquire) { return error(410); }
        let Some(page) = pages.get(index) else { return error(404) };
        if cache.prepared.as_ref().is_none_or(|(i, _)| *i != index) {
            let images = self.remote.web_preview(crate::tools::design_images(db, &doc).asset_source());
            cache.prepared = Some((index, sheet_render::capture::page_preview(doc.clone(), &page.id, &images)));
        }
        let Some((_, preview)) = &cache.prepared else { return error(503) };
        let bytes: Arc<[u8]> = match artwork {
            Artwork::Tile { level, column, row } => match preview.tile(level, column, row) {
                Ok(image) => image.bytes.into(),
                Err(sheet_render::CaptureError::InvalidPreview(_)) => return error(404),
                Err(_) => return error(503),
            },
            Artwork::Overview => {
                let Ok(image) = preview.overview() else { return error(503) };
                // One JSON line followed by the complete page image. Tiles reuse this layout.
                let mut data = json!({
                    "name": doc.name, "branch": t.branch_name, "version": cache.version,
                    "pages": pages.iter().map(|p| &p.name).collect::<Vec<_>>(), "index": index,
                    "region": preview.region(), "layers": preview.layers, "mime": image.format.mime(), "more": false,
                }).to_string().into_bytes();
                data.push(b'\n');
                data.extend_from_slice(&image.bytes);
                data.into()
            }
        };
        let responses = &mut cache.responses;
        while responses.len() >= 40 || (!responses.is_empty() && responses.iter().map(|c| c.bytes.len()).sum::<usize>() + bytes.len() > 32 * 1024 * 1024) {
            // Panning through a page shouldn't evict its expensive first render.
            let victim = responses.iter().position(|p| p.index != index || p.artwork != Artwork::Overview);
            responses.remove(victim.unwrap_or(0));
        }
        responses.push_back(CachedPage { index, artwork, bytes: bytes.clone() });
        reply(200, artwork.mime(), bytes)
    }
}
