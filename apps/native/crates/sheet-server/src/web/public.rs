//! Anonymous access to a single design, independent of the paired browser's library and room.
use std::collections::HashSet;
use std::io::{self, Write};

use sheet_css::{paint::Image, style::Display};
use sheet_model::guest::{Change, Update};
use sheet_render::images::{asset_id, intrinsic_size, percent_decode};

use super::*;

pub(super) struct View {
    _slot: Slot,
    state: Arc<State>,
    id: String,
}

pub(super) struct Picture {
    path: std::path::PathBuf,
    id: String,
    revision: i64,
    asset: Option<String>,
}

fn allowed(db: &Db, id: &str) -> bool {
    db.is_public(id).unwrap_or(false)
}

fn owned(db: &Db, id: &str, asset: &str) -> bool {
    db.asset_owner(asset).ok().flatten().flatten().as_deref() == Some(id)
}

fn projection(db: &Db, id: &str, doc: &Document) -> Document {
    let mut public = doc.for_guests();
    let private: Vec<_> = sheet_model::assets::references(&public).into_iter()
        .filter(|asset| !owned(db, id, asset)).map(|asset| asset.into_owned()).collect();
    for asset in private {
        sheet_model::assets::replace(&mut public, &asset, "");
    }
    public
}

impl State {
    pub(super) fn public(self: &Arc<Self>, db: &Db, req: Request, id: &str, action: &str, downloads: &image::Downloads) {
        static VIEWS: AtomicUsize = AtomicUsize::new(0);
        let status = match action {
            "live" | "image" if !allowed(db, id) => 410,
            "live" => {
                if let Some(slot) = Slot::take(&VIEWS, DESIGN_STREAMS) {
                    let view = View { _slot: slot, state: self.clone(), id: id.into() };
                    return stream::Stream::Public(view).run(req);
                }
                503
            }
            "image" => {
                let Some(encoded) = header(&req, "X-Sheet-Image") else { let _ = req.respond(error(400)); return };
                let src = String::from_utf8_lossy(&percent_decode(encoded)).into_owned();
                let Ok((revision, doc)) = db.live_document(id) else { let _ = req.respond(error(410)); return };
                if !sources(db, id, &doc.for_guests()).contains(&src) {
                    let mut missing = error(404);
                    if let Some(h) = crate::header("X-Sheet-Stale", "1") { missing.add_header(h); }
                    let _ = req.respond(missing);
                    return;
                }
                let picture = Picture { path: self.path.clone(), id: id.into(), revision, asset: asset_id(&src).map(str::to_owned) };
                if let Some(asset) = &picture.asset {
                    let bytes = db.asset_bytes(asset).ok().flatten().map(|(_, bytes)| bytes.into());
                    return picture.send(req, bytes);
                }
                return self.remote_picture(image::Recipient::Public(picture), src, req, downloads);
            }
            _ => 404,
        };
        let _ = req.respond(unavailable(status));
    }
}

impl View {
    pub(super) fn send(&self, out: &mut impl Write) -> io::Result<()> {
        let db = Db::open_worker(&self.state.path).map_err(io::Error::other)?;
        let mut sent: Option<(i64, Document)> = None;
        let mut last = Instant::now();
        let open = || !self.state.stopped.load(Ordering::Acquire) && allowed(&db, &self.id);
        loop {
            let seen = db.edit_generation();
            if !open() { break; }
            let Ok((revision, current)) = db.live_document(&self.id) else { break };
            if sent.as_ref().is_none_or(|(r, doc)| *r != revision || doc.name != current.name) {
                let doc = projection(&db, &self.id, &current);
                let update = match &sent {
                    None => Update { document: Some(Box::new(doc.clone())), ..Update::default() },
                    Some((_, before)) => Update { change: Change::between(before, &doc), ..Update::default() },
                };
                if update != Update::default() {
                    let text = serde_json::to_string(&update).map_err(io::Error::other)?;
                    if !open() { break; }
                    stream::event(out, Some(&text))?;
                    last = Instant::now();
                }
                sent = Some((revision, doc));
            }
            if last.elapsed() >= stream::HEARTBEAT {
                stream::event(out, None)?;
                last = Instant::now();
            }
            db.wait_for_edit(seen, RECHECK);
        }
        Ok(())
    }
}

impl Picture {
    fn current(&self, db: &Db) -> bool {
        db.live_design_revision(&self.id).ok().flatten() == Some(self.revision) && allowed(db, &self.id)
            && self.asset.as_ref().is_none_or(|asset| owned(db, &self.id, asset))
    }

    pub(super) fn send(self, req: Request, bytes: Option<Arc<[u8]>>) {
        let Ok(db) = Db::open_worker(&self.path) else { let _ = req.respond(error(503)); return };
        let _ = if !allowed(&db, &self.id) {
            req.respond(error(410))
        } else if !self.current(&db) {
            let mut missing = error(404);
            if let Some(h) = crate::header("X-Sheet-Stale", "1") { missing.add_header(h); }
            req.respond(missing)
        } else if let Some(bytes) = bytes && let Some(mime) = image::mime(&bytes) {
            let len = bytes.len();
            let body = Delivery { db, picture: self, data: Cursor::new(bytes), deadline: Instant::now() + GUEST_TTL };
            req.respond(reply(200, mime, &[][..]).with_data(body, Some(len)))
        } else {
            req.respond(error(404))
        };
    }
}

struct Delivery {
    db: Db,
    picture: Picture,
    data: Cursor<Arc<[u8]>>,
    deadline: Instant,
}

impl Read for Delivery {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline || !self.picture.current(&self.db) {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        self.data.read(buf)
    }
}

fn sources(db: &Db, id: &str, doc: &Document) -> HashSet<String> {
    let natural = |src: &str| {
        let id = asset_id(src).filter(|asset| owned(db, id, asset))?;
        let (_, bytes) = db.asset_bytes(id).ok()??;
        intrinsic_size(&bytes).ok()
    };
    let mut pictures = HashSet::new();
    let mut add = |src: &str| {
        let src = src.trim();
        if asset_id(src).is_some_and(|asset| owned(db, id, asset)) || src.starts_with("https://") || src.starts_with("http://") {
            pictures.insert(src.to_owned());
        }
    };
    for page in doc.pages() {
        let roots = doc.visible_roots(&page.id);
        let viewport = sheet_render::page_box(doc, &page.id);
        let mut styled = sheet_render::style_page(doc, &roots, viewport);
        if styled.container_queries {
            styled = sheet_render::style_with_containers(doc, &roots, viewport, &natural);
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
