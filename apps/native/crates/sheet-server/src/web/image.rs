//! The pictures a page shows. It names one by the source its layers have.
use std::collections::VecDeque;
use std::io;
use std::sync::mpsc::{SyncSender, sync_channel};

pub(super) use sheet_render::images::public_agent;
#[cfg(test)]
pub(super) use sheet_render::images::public_address;
use sheet_render::images::{MAX_REMOTE_BYTES, asset_id};

use super::*;

const MAX_REMOTE: usize = 64 * 1024 * 1024;
const DOWNLOADERS: usize = 4;
const QUEUED: usize = 32;

pub(super) enum Recipient {
    Browser(Arc<Browser>),
    Public(public::Picture),
}

impl Recipient {
    fn send(self, req: Request, bytes: Option<Arc<[u8]>>) {
        match self {
            Self::Browser(browser) => send_image(&browser, req, bytes),
            Self::Public(picture) => picture.send(req, bytes),
        }
    }
}

#[derive(Default)]
pub(super) struct Remote {
    kept: VecDeque<(String, Arc<[u8]>)>,
    pub(super) waiting: HashMap<String, Vec<(Recipient, Request)>>,
}

pub(super) type Downloads = SyncSender<String>;

pub(super) fn download(agent: &ureq::Agent, src: &str) -> Option<Arc<[u8]>> {
    let response = agent.get(src).call().ok()?;
    if !(200..300).contains(&response.status()) { return None; }
    let mut bytes = Vec::new();
    response.into_reader().take(MAX_REMOTE_BYTES).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 >= MAX_REMOTE_BYTES || mime(&bytes).is_none() { return None; }
    Some(bytes.into())
}

pub(super) fn workers(state: &Arc<State>, agent: ureq::Agent) -> Result<Downloads, String> {
    let (send, receive) = sync_channel::<String>(QUEUED);
    let receive = Arc::new(Mutex::new(receive));
    for _ in 0..DOWNLOADERS {
        let (state, receive, agent) = (state.clone(), receive.clone(), agent.clone());
        std::thread::Builder::new().name("sheet-web-image".into()).spawn(move || {
            while !state.stopped.load(Ordering::Acquire) {
                let Ok(src) = lock(&receive).recv() else { break };
                let bytes = download(&agent, &src);
                let waiting = lock(&state.pictures).finish(&src, bytes.clone());
                for (recipient, req) in waiting {
                    if state.stopped.load(Ordering::Acquire) { return; }
                    recipient.send(req, bytes.clone());
                }
            }
        }).map_err(|_| "Could not start picture downloads. Close other apps and try again.")?;
    }
    Ok(send)
}

impl Remote {
    fn finish(&mut self, src: &str, bytes: Option<Arc<[u8]>>) -> Vec<(Recipient, Request)> {
        if let Some(bytes) = bytes {
            self.kept.push_back((src.to_owned(), bytes));
            while self.kept.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_REMOTE { self.kept.pop_front(); }
        }
        self.waiting.remove(src).unwrap_or_default()
    }
}

pub(super) fn mime(bytes: &[u8]) -> Option<&'static str> {
    match ::image::guess_format(bytes) {
        Ok(format) => Some(format.to_mime_type()),
        Err(_) if sheet_render::images::is_svg(bytes) => Some("image/svg+xml"),
        Err(_) => None,
    }
}

pub(super) struct Delivery<'a> {
    pub(super) data: Cursor<Arc<[u8]>>,
    pub(super) deadline: Instant,
    pub(super) browser: &'a Browser,
}

impl Read for Delivery<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.browser.removed() { return Err(io::ErrorKind::ConnectionAborted.into()); }
        if Instant::now() >= self.deadline { return Err(io::ErrorKind::TimedOut.into()); }
        self.data.read(buf)
    }
}

fn send_image(browser: &Browser, req: Request, bytes: Option<Arc<[u8]>>) {
    let _ = if browser.removed() {
        req.respond(error(403))
    } else if let Some(bytes) = bytes && let Some(mime) = mime(&bytes) {
        let len = bytes.len();
        let body = Delivery { data: Cursor::new(bytes), deadline: Instant::now() + GUEST_TTL, browser };
        req.respond(reply(200, mime, &[][..]).with_data(body, Some(len)))
    } else {
        req.respond(error(404))
    };
}

impl State {
    pub(super) fn image(&self, browser: Arc<Browser>, db: &Db, req: Request, downloads: &Downloads) {
        let Some(encoded) = header(&req, "X-Sheet-Image") else { let _ = req.respond(error(400)); return };
        let src = String::from_utf8_lossy(&sheet_render::images::percent_decode(encoded)).into_owned();
        if let Some(id) = asset_id(&src) {
            let Some((_, bytes)) = db.asset_bytes(id).ok().flatten() else {
                // The edit that brings it can still be on its way.
                let mut missing = error(404);
                if let Some(h) = crate::header("X-Sheet-Stale", "1") { missing.add_header(h); }
                let _ = req.respond(missing);
                return;
            };
            return send_image(&browser, req, Some(bytes.into()));
        }
        if !src.starts_with("https://") && !src.starts_with("http://") {
            let _ = req.respond(error(404));
            return;
        }
        self.remote_picture(Recipient::Browser(browser), src, req, downloads);
    }

    pub(super) fn remote_picture(&self, recipient: Recipient, src: String, req: Request, downloads: &Downloads) {
        let mut remote = lock(&self.pictures);
        if let Some((_, bytes)) = remote.kept.iter().find(|(s, _)| s == &src) {
            let bytes = bytes.clone();
            drop(remote);
            return recipient.send(req, Some(bytes));
        }
        if let Some(waiting) = remote.waiting.get_mut(&src) {
            if waiting.len() < DESIGN_STREAMS {
                waiting.push((recipient, req));
                return;
            }
        } else if downloads.try_send(src.clone()).is_ok() {
            remote.waiting.insert(src, vec![(recipient, req)]);
            return;
        }
        drop(remote);
        let _ = req.respond(error(503));
    }
}
