//! Files a guest who edits asks for. A page can't read its own GPU back, so the desktop draws them.
use std::io::Read;

use crate::export::Request as Wanted;

use super::*;

const MAX_REQUEST: u64 = 4096;
/// Drawing takes the owner's GPU, so guests wait for each other.
static DRAWING: Mutex<()> = Mutex::new(());

impl State {
    pub(super) fn export(self: &Arc<Self>, design: Arc<Design>, mut req: Request) {
        let state = self.clone();
        let _ = std::thread::Builder::new().name("sheet-viewer-export".into()).stack_size(8 * 1024 * 1024).spawn(move || {
            let reply = state.file(&design, &mut req).unwrap_or_else(|reply| reply);
            if !state.stopped.load(Ordering::Acquire) { let _ = req.respond(reply); }
        });
    }

    fn file(&self, design: &Design, req: &mut Request) -> Result<Reply, Reply> {
        let key = header(req, "X-Sheet-Guest").filter(|k| valid_guest(k)).ok_or_else(|| error(400))?.to_owned();
        lock(&design.room).visit(&key, Instant::now()).ok_or_else(|| error(429))?;
        let mut body = Vec::new();
        req.as_reader().take(MAX_REQUEST).read_to_end(&mut body).map_err(|_| error(400))?;
        let wanted: Wanted = serde_json::from_slice(&body).map_err(|_| error(400))?;
        if !(0.1..=4.0).contains(&wanted.scale) { return Err(error(400)); }
        let Ok(_drawing) = DRAWING.try_lock() else {
            let mut busy = refused(503, "The desktop is making another export.");
            if let Some(h) = crate::header("Retry-After", "1") { busy.add_header(h); }
            return Err(busy);
        };
        let db = Db::open_worker(&self.path).map_err(|_| error(503))?;
        let (_, doc) = db.live_document(&design.target.design).map_err(|_| error(410))?;
        let path = self.path.clone();
        let assets: sheet_render::AssetSource = Arc::new(move |id| Db::read_asset_at(&path, id).ok().flatten().map(|(_, bytes)| bytes));
        // A guest chooses these addresses, so they must not reach the owner's own network.
        let agent = image::public_agent();
        let images = sheet_render::Images::web_through(assets, move |src| image::download(&agent, src).map(|bytes| bytes.to_vec()));
        let bytes = wanted.run(&db, &doc, &images).map_err(|e| refused(409, &e))?;
        if design.revoked.load(Ordering::Acquire) { return Err(error(403)); }
        Ok(reply(200, "application/octet-stream", bytes))
    }
}
