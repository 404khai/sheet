//! Files a page asks for. It can't read its own GPU back, so the desktop draws them.
use crate::export::Request as Wanted;

use super::edit::busy;
use super::*;

const MAX_REQUEST: usize = 4096;
/// Requests being read or drawn.
const EXPORTS: usize = 4;
static EXPORTING: AtomicUsize = AtomicUsize::new(0);

/// Drawing takes the owner's GPU, so pages wait for each other.
pub(super) static DRAWING: Mutex<()> = Mutex::new(());

impl State {
    pub(super) fn export(self: &Arc<Self>, browser: Arc<Browser>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&EXPORTING, EXPORTS), req, move |state, req| state.file(&browser, &id, req));
    }

    /// The pictures a design shows. A page chooses the addresses, so they load only from public
    /// ones and never reach the owner's own network or files.
    pub(super) fn images(&self) -> sheet_render::Images {
        let path = self.path.clone();
        let assets: sheet_render::AssetSource = Arc::new(move |id| Db::read_asset_at(&path, id).ok().flatten().map(|(_, bytes)| bytes));
        let agent = image::public_agent();
        sheet_render::Images::web_through(assets, move |src| image::download(&agent, src).map(|bytes| bytes.to_vec()))
    }

    fn file(&self, browser: &Browser, id: &str, req: &mut Request) -> Result<Reply, Reply> {
        let body = body(req, MAX_REQUEST)?;
        let wanted: Wanted = serde_json::from_slice(&body).map_err(|_| error(400))?;
        if !(0.1..=4.0).contains(&wanted.scale) { return Err(error(400)); }
        let Ok(_drawing) = DRAWING.try_lock() else { return Err(busy()) };
        let db = Db::open_worker(&self.path).map_err(|_| error(503))?;
        let (_, doc) = db.live_document(id).map_err(|e| error(unread(&e)))?;
        let images = self.images();
        let (made, failed) = sheet_render::Images::failing(|| wanted.run(&db, &doc, &images));
        let bytes = made.map_err(|e| refused(409, &e))?;
        if browser.removed() { return Err(error(403)); }
        let mut file = reply(200, "application/octet-stream", bytes);
        if failed && let Some(h) = crate::header("X-Sheet-Images", "missing") { file.add_header(h); }
        Ok(file)
    }
}
