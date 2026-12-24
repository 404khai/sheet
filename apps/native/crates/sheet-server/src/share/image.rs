//! The pictures a shared design shows. A guest names one by the source its layers have, and gets
//! nothing the design doesn't use.
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::io::{self, Read};
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::mpsc::{SyncSender, sync_channel};

use sheet_css::{paint::Image, style::Display};
use sheet_render::images::{MAX_REMOTE_BYTES, asset_id, inline_size, intrinsic_size};

use super::*;

const MAX_REMOTE: usize = 64 * 1024 * 1024;
const DOWNLOADERS: usize = 4;
const QUEUED: usize = 32;

#[derive(Default)]
pub(super) struct Remote {
    kept: VecDeque<(String, Arc<[u8]>)>,
    pub(super) waiting: HashMap<String, Vec<Request>>,
}

pub(super) type Downloads = SyncSender<(Arc<Design>, String)>;

pub(super) fn public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !ip.is_private() && !ip.is_loopback() && !ip.is_link_local() && !ip.is_documentation()
            && !matches!(ip.octets(), [0 | 224.., ..] | [100, 64..=127, ..] | [192, 0, 0, _] | [192, 88, 99, _]
                | [198, 18..=19, ..] | [168, 63, 129, 16]),
        IpAddr::V6(ip) => matches!(ip.segments()[0], 0x2000..=0x3fff)
            && !matches!(ip.segments(), [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..]),
    }
}

pub(super) fn public_agent() -> ureq::Agent {
    ureq::AgentBuilder::new().try_proxy_from_env(false).timeout(Duration::from_secs(15))
        .resolver(|netloc: &str| {
            let addresses: Vec<_> = netloc.to_socket_addrs()?.collect();
            if addresses.is_empty() || addresses.iter().any(|addr| !public_address(addr.ip())) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            Ok(addresses)
        }).build()
}

pub(super) fn download(agent: &ureq::Agent, src: &str) -> Option<Arc<[u8]>> {
    let response = agent.get(src).call().ok()?;
    if !(200..300).contains(&response.status()) { return None; }
    let mut bytes = Vec::new();
    response.into_reader().take(MAX_REMOTE_BYTES).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 >= MAX_REMOTE_BYTES || mime(&bytes).is_none() { return None; }
    Some(bytes.into())
}

pub(super) fn workers(state: &Arc<State>, open: impl Fn() -> Result<Db, &'static str>, agent: ureq::Agent) -> Result<Downloads, String> {
    let (send, receive) = sync_channel::<(Arc<Design>, String)>(QUEUED);
    let receive = Arc::new(Mutex::new(receive));
    for _ in 0..DOWNLOADERS {
        let (state, receive, db) = (state.clone(), receive.clone(), open()?);
        let agent = agent.clone();
        std::thread::Builder::new().name("sheet-viewer-image".into()).spawn(move || {
            while !state.stopped.load(Ordering::Acquire) {
                let Ok((design, src)) = lock(&receive).recv() else { break };
                let checked = design.check_image(&db, &src);
                let bytes = checked.ok().and_then(|_| download(&agent, &src));
                let waiting = lock(&design.remote).finish(&src, bytes.clone());
                if bytes.is_some() {
                    let mut sources = lock(&design.sources);
                    if sources.sizes.remove(&src).is_some() { sources.doc = None; }
                }
                for req in waiting {
                    if state.stopped.load(Ordering::Acquire) { return; }
                    match checked {
                        Ok(()) => design.send_image(&db, req, &src, bytes.clone()),
                        Err(status) => { let _ = req.respond(rejected(status)); }
                    }
                }
            }
        }).map_err(|_| "Could not start picture downloads. Close unused tabs and try again.")?;
    }
    Ok(send)
}

impl Remote {
    fn finish(&mut self, src: &str, bytes: Option<Arc<[u8]>>) -> Vec<Request> {
        if let Some(bytes) = bytes {
            self.kept.push_back((src.to_owned(), bytes));
            while self.kept.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_REMOTE { self.kept.pop_front(); }
        }
        self.waiting.remove(src).unwrap_or_default()
    }
}

fn mime(bytes: &[u8]) -> Option<&'static str> {
    match ::image::guess_format(bytes) {
        Ok(format) => Some(format.to_mime_type()),
        Err(_) if sheet_render::images::is_svg(bytes) => Some("image/svg+xml"),
        Err(_) => None,
    }
}

#[derive(Default)]
pub(super) struct Sources {
    doc: Option<Arc<Document>>,
    assets: i64,
    allowed: HashSet<String>,
    sizes: HashMap<String, Option<(f32, f32)>>,
}

impl Sources {
    fn refresh(&mut self, doc: &Arc<Document>, assets: i64, db: &Db, remote: &Mutex<Remote>) {
        if self.doc.as_ref().is_some_and(|old| Arc::ptr_eq(old, doc)) && self.assets == assets { return; }
        let sizes = RefCell::new(HashMap::new());
        let natural = |src: &str| {
            let src = src.trim();
            if let Some(size) = sizes.borrow().get(src) { return *size; }
            let size = if let Some(id) = asset_id(src) {
                db.asset_bytes(id).ok().flatten().and_then(|(_, bytes)| intrinsic_size(&bytes).ok())
            } else if src.starts_with("data:") {
                inline_size(src)
            } else {
                let cached = lock(remote).kept.iter().find(|(url, _)| url == src).map(|(_, data)| data.clone());
                cached.and_then(|data| intrinsic_size(&data).ok()).or_else(|| self.sizes.get(src).copied().flatten())
            };
            sizes.borrow_mut().insert(src.to_owned(), size);
            size
        };
        let allowed = sources(doc, &natural);
        *self = Self { doc: Some(doc.clone()), assets, allowed, sizes: sizes.into_inner() };
    }
}

fn sources(doc: &Document, natural: &dyn Fn(&str) -> Option<(f32, f32)>) -> HashSet<String> {
    let mut pictures = HashSet::new();
    let mut add = |src: &str| {
        let src = src.trim();
        if asset_id(src).is_some() || src.starts_with("https://") || src.starts_with("http://") {
            pictures.insert(src.to_owned());
        }
    };
    for page in doc.pages() {
        let roots = doc.visible_roots(&page.id);
        let viewport = sheet_render::page_box(doc, &page.id);
        let mut styled = sheet_render::style_page(doc, &roots, viewport);
        if styled.container_queries {
            styled = sheet_render::style_with_containers(doc, &roots, viewport, natural);
        }
        let mut pending: Vec<_> = styled.nodes.iter().enumerate().filter_map(|(i, n)| n.parent.is_none().then_some(i)).collect();
        while let Some(i) = pending.pop() {
            let node = &styled.nodes[i];
            let style = &node.style;
            if style.display == Display::None { continue; }
            if style.display != Display::Contents && (!style.visible || style.opacity <= 0.001) { continue; }
            pending.extend(node.children.iter().copied());
            if style.display == Display::Contents { continue; }
            let attr = |key: &str| node.attributes.get(key);
            let direct = match node.tag() {
                Some("img") => attr("src"),
                Some("image") => attr("href").or_else(|| attr("xlink:href")),
                Some("video") => attr("poster"),
                _ => None,
            };
            if let Some(src) = direct { add(src); }
            if let Some((_, params)) = sheet_shaders::read(&node.attributes) && let Some(src) = params.image() { add(src); }
            let masks = style.effects.as_deref().map_or(&[][..], |fx| &fx.mask_images);
            for layer in style.background_images().iter().chain(masks) {
                if let Image::Url(src) = layer { add(src); }
            }
        }
    }
    pictures
}

pub(super) struct Delivery<'a> {
    pub(super) data: Cursor<Arc<[u8]>>,
    pub(super) deadline: Instant,
    pub(super) revoked: &'a AtomicBool,
}

impl Read for Delivery<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.revoked.load(Ordering::Acquire) { return Err(io::ErrorKind::ConnectionAborted.into()); }
        if Instant::now() >= self.deadline { return Err(io::ErrorKind::TimedOut.into()); }
        self.data.read(buf)
    }
}

fn rejected(status: u16) -> Reply {
    let mut reply = error(status);
    if status == 404 && let Some(h) = crate::header("X-Sheet-Stale", "1") { reply.add_header(h); }
    reply
}

impl Design {
    fn check_image(&self, db: &Db, src: &str) -> Result<(), u16> {
        if self.revoked.load(Ordering::Acquire) { return Err(410); }
        self.refresh(db)?;
        let scene = lock(&self.scene);
        let current = scene.document().map(|(doc, _)| doc.clone()).ok_or(410u16)?;
        let assets = scene.assets;
        drop(scene);
        let doc = if self.editable { current.clone() } else { self.strip(&current) };
        if self.editable {
            // They can put any public address in the design, so asking first tells them nothing.
            let listed = asset_id(src).is_none_or(|id| lock(&self.scene).beside.assets.iter().any(|a| a.id == id)
                || sheet_model::assets::references(&doc).contains(id));
            return if listed { Ok(()) } else { Err(404) };
        }
        let mut cache = lock(&self.sources);
        cache.refresh(&doc, assets, db, &self.remote);
        if !cache.allowed.contains(src) { return Err(404); }
        drop(cache);
        let scene = lock(&self.scene);
        (scene.assets == assets && scene.document().is_some_and(|(doc, _)| Arc::ptr_eq(doc, &current))).then_some(()).ok_or(404)
    }

    fn send_image(&self, db: &Db, req: Request, src: &str, bytes: Option<Arc<[u8]>>) {
        if let Err(status) = self.check_image(db, src) {
            let _ = req.respond(rejected(status));
        } else if let Some(bytes) = bytes && let Some(mime) = mime(&bytes) {
            let len = bytes.len();
            let body = Delivery { data: Cursor::new(bytes), deadline: Instant::now() + GUEST_TTL, revoked: &self.revoked };
            let _ = req.respond(reply(200, mime, &[][..]).with_data(body, Some(len)));
        } else {
            let _ = req.respond(error(404));
        }
    }

    pub(super) fn image(self: &Arc<Self>, db: &Db, req: Request, downloads: &Downloads) {
        let Some(encoded) = header(&req, "X-Sheet-Image") else { let _ = req.respond(error(400)); return };
        let src = String::from_utf8_lossy(&sheet_render::images::percent_decode(encoded)).into_owned();
        let asset = asset_id(&src);
        if asset.is_none() && !src.starts_with("https://") && !src.starts_with("http://") {
            let _ = req.respond(error(404));
            return;
        }
        if let Err(status) = self.check_image(db, &src) {
            let _ = req.respond(rejected(status));
            return;
        }
        if let Some(id) = asset {
            let bytes = db.asset_bytes(id).ok().flatten().map(|(_, bytes)| bytes.into());
            return self.send_image(db, req, &src, bytes);
        }
        let mut remote = lock(&self.remote);
        if let Some((_, bytes)) = remote.kept.iter().find(|(s, _)| s == &src) {
            let bytes = bytes.clone();
            drop(remote);
            return self.send_image(db, req, &src, Some(bytes));
        }
        if let Some(waiting) = remote.waiting.get_mut(&src) {
            if waiting.len() < LINK_STREAMS {
                waiting.push(req);
                return;
            }
        } else if downloads.try_send((self.clone(), src.clone())).is_ok() {
            remote.waiting.insert(src, vec![req]);
            return;
        }
        drop(remote);
        let _ = req.respond(error(503));
    }
}
