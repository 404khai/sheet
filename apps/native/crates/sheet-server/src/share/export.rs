//! Files a guest who edits asks for. A page can't read its own GPU back, so the desktop draws them.
use std::collections::HashSet;
use std::io::Read;
use std::sync::atomic::AtomicUsize;

use crate::export::Request as Wanted;

use super::*;

const MAX_REQUEST: usize = 4096;
/// Requests being read or drawn. More are turned away before they take a thread.
const EXPORTS: usize = 4;
static EXPORTING: AtomicUsize = AtomicUsize::new(0);

struct Exporting;

impl Exporting {
    fn begin() -> Option<Self> {
        let claim = |n: usize| (n < EXPORTS).then_some(n + 1);
        EXPORTING.try_update(Ordering::AcqRel, Ordering::Acquire, claim).ok().map(|_| Self)
    }
}

impl Drop for Exporting {
    fn drop(&mut self) { EXPORTING.fetch_sub(1, Ordering::AcqRel); }
}

fn busy() -> Reply {
    let mut reply = refused(503, "The desktop is making another export.");
    if let Some(h) = crate::header("Retry-After", "1") { reply.add_header(h); }
    reply
}

/// Drawing takes the owner's GPU, so guests wait for each other.
static DRAWING: Mutex<()> = Mutex::new(());

impl State {
    pub(super) fn export(self: &Arc<Self>, design: Arc<Design>, mut req: Request) {
        let Some(exporting) = Exporting::begin() else { let _ = req.respond(busy()); return };
        let state = self.clone();
        let _ = std::thread::Builder::new().name("sheet-viewer-export".into()).stack_size(8 * 1024 * 1024).spawn(move || {
            let _exporting = exporting;
            let reply = state.file(&design, &mut req).unwrap_or_else(|reply| reply);
            if !state.stopped.load(Ordering::Acquire) { let _ = req.respond(reply); }
        });
    }

    fn file(&self, design: &Design, req: &mut Request) -> Result<Reply, Reply> {
        let key = header(req, "X-Sheet-Guest").filter(|k| valid_guest(k)).ok_or_else(|| error(400))?.to_owned();
        lock(&design.room).visit(&key, Instant::now()).ok_or_else(|| error(429))?;
        if req.body_length().is_some_and(|len| len > MAX_REQUEST) { return Err(error(413)); }
        let mut body = Vec::new();
        req.as_reader().take(MAX_REQUEST as u64).read_to_end(&mut body).map_err(|_| error(400))?;
        let wanted: Wanted = serde_json::from_slice(&body).map_err(|_| error(400))?;
        if !(0.1..=4.0).contains(&wanted.scale) { return Err(error(400)); }
        let Ok(_drawing) = DRAWING.try_lock() else { return Err(busy()) };
        let db = Db::open_worker(&self.path).map_err(|_| error(503))?;
        let (_, doc) = db.live_document(&design.target.design).map_err(|e| error(unread(&e)))?;
        design.refresh(&db).map_err(error)?;
        let path = self.path.clone();
        let allowed: HashSet<String> = sheet_render::asset_ids_in(&doc).into_iter().filter(|id| lock(&design.scene).readable(id)).collect();
        let assets: sheet_render::AssetSource = Arc::new(move |id| allowed.contains(id).then(|| Db::read_asset_at(&path, id).ok().flatten()).flatten().map(|(_, bytes)| bytes));
        // A guest chooses these addresses, so they must not reach the owner's own network.
        let agent = image::public_agent();
        let images = sheet_render::Images::web_through(assets, move |src| image::download(&agent, src).map(|bytes| bytes.to_vec()));
        let (made, failed) = sheet_render::Images::failing(|| wanted.run(&db, &doc, &images));
        let bytes = made.map_err(|e| refused(409, &e))?;
        if design.revoked.load(Ordering::Acquire) { return Err(error(403)); }
        let mut file = reply(200, "application/octet-stream", bytes);
        if failed && let Some(h) = crate::header("X-Sheet-Images", "missing") { file.add_header(h); }
        Ok(file)
    }
}
