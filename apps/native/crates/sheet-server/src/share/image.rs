//! The pictures a shared design shows. A guest names one by the source its layers have, and gets
//! nothing the design doesn't use.
use std::collections::VecDeque;
use std::sync::mpsc::{SyncSender, sync_channel};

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

pub(super) fn workers(state: &Arc<State>, open: impl Fn() -> Result<Db, &'static str>) -> Result<Downloads, String> {
    let (send, receive) = sync_channel::<(Arc<Design>, String)>(QUEUED);
    let receive = Arc::new(Mutex::new(receive));
    for _ in 0..DOWNLOADERS {
        let (state, receive, db) = (state.clone(), receive.clone(), open()?);
        std::thread::Builder::new().name("sheet-viewer-image".into()).spawn(move || {
            while !state.stopped.load(Ordering::Acquire) {
                let Ok((design, src)) = lock(&receive).recv() else { break };
                let checked = design.check_image(&db, &src);
                let bytes = checked.ok().and_then(|_| sheet_render::images::download(&src)).filter(|b| mime(b).is_some()).map(Arc::<[u8]>::from);
                let waiting = lock(&design.remote).finish(&src, bytes.clone());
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

/// Whether a layer or a rule names `src`, whole.
fn names(doc: &Document, src: &str) -> bool {
    let style = |v: &String| sheet_model::assets::urls(v).any(|(_, url)| url == src);
    doc.nodes.values().filter_map(sheet_model::Node::as_element).any(|e| {
        let attr = |name: &str| e.attributes.get(name).is_some_and(|v| v.trim() == src);
        match e.tag.as_str() {
            "img" if attr("src") => true,
            "image" if attr("href") || attr("xlink:href") => true,
            "video" if attr("poster") => true,
            _ => e.styles.values().any(style) || sheet_shaders::read(&e.attributes).is_some_and(|(_, params)| params.image() == Some(src)),
        }
    }) || doc.stylesheets.values().flat_map(|s| s.rules.values()).any(|r| r.declarations.values().any(style))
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
        let doc = lock(&self.scene).document().map(|(doc, _)| doc.clone()).ok_or(410u16)?;
        let doc = self.strip(&doc);
        let allowed = if let Some(id) = sheet_render::images::asset_id(src) {
            sheet_render::asset_ids_in(&doc).iter().any(|a| a == id)
        } else { names(&doc, src) };
        allowed.then_some(()).ok_or(404)
    }

    fn send_image(&self, db: &Db, req: Request, src: &str, bytes: Option<Arc<[u8]>>) {
        let response = match self.check_image(db, src) {
            Err(status) => rejected(status),
            Ok(()) => match bytes.and_then(|b| Some((mime(&b)?, b))) {
                Some((mime, bytes)) => reply(200, mime, bytes),
                None => error(404),
            },
        };
        let _ = req.respond(if self.revoked.load(Ordering::Acquire) { error(410) } else { response });
    }

    pub(super) fn image(self: &Arc<Self>, db: &Db, req: Request, downloads: &Downloads) {
        let Some(encoded) = header(&req, "X-Sheet-Image") else { let _ = req.respond(error(400)); return };
        let src = String::from_utf8_lossy(&sheet_render::images::percent_decode(encoded)).into_owned();
        let asset = sheet_render::images::asset_id(&src);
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
