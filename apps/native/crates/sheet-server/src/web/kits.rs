//! The UI kits in the owner's library: a page shows them, adds to them and removes them. The
//! desktop reads and draws a kit, and keeps it.
use sheet_db::remote::KitHead;
use sheet_kits::store::Store;

use super::*;

const READERS: usize = 8;
static READING: AtomicUsize = AtomicUsize::new(0);
/// Drawing a kit takes every processor for a moment.
const ADDERS: usize = 1;
static ADDING: AtomicUsize = AtomicUsize::new(0);
const MAX_ADDRESS: usize = 2048;

impl State {
    fn kits(&self) -> Store { Store::beside(&self.path) }

    pub(super) fn kit_heads(&self) -> Vec<KitHead> {
        self.kits().saved().into_iter().map(|k| KitHead { id: k.id, at: k.at }).collect()
    }

    pub(super) fn kit(self: &Arc<Self>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&READING, READERS), req, move |state, _| {
            let packed = state.kits().packed(&id).map_err(|_| error(404))?;
            Ok(reply(200, "application/octet-stream", packed))
        });
    }

    pub(super) fn kit_directory(self: &Arc<Self>, req: Request) {
        self.apart(Slot::take(&READING, READERS), req, |_, _| {
            let list = sheet_kits::registry::directory().map_err(|e| refused(502, &e))?;
            Ok(reply(200, "application/json", serde_json::to_vec(list).map_err(|_| error(500))?))
        });
    }

    /// Adds the kit a page names and answers with it. A page chooses the address, so it is read
    /// only from public ones.
    pub(super) fn add_kit(self: &Arc<Self>, browser: Arc<Browser>, req: Request) {
        let Some(slot) = Slot::take(&ADDING, ADDERS) else {
            let _ = req.respond(refused(409, "Another kit is being added. Try again when it is done."));
            return;
        };
        self.apart(Some(slot), req, move |state, req| {
            let asked = String::from_utf8(body(req, MAX_ADDRESS)?).map_err(|_| error(400))?;
            let store = state.kits();
            let kit = store.add(&asked, false, &|_| !browser.ended() && !state.stopped.load(Ordering::Acquire)).map_err(|e| refused(409, &e))?;
            state.kits_changed()?;
            Ok(reply(200, "application/octet-stream", store.packed(&kit.id).map_err(|e| refused(409, &e))?))
        });
    }

    pub(super) fn remove_kit(self: &Arc<Self>, browser: Arc<Browser>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&READING, READERS), req, move |state, _| {
            let _saving = browser.allowed().ok_or_else(|| error(403))?;
            let store = state.kits();
            // Another page may have removed it first.
            if id == sheet_kits::DEFAULT || store.ids().contains(&id) { store.remove(&id).map_err(|e| refused(409, &e))?; }
            state.kits_changed()?;
            Ok(reply(200, "application/json", b"{}".as_slice()))
        });
    }

    fn kits_changed(&self) -> Result<(), Reply> {
        let db = Db::open_worker(&self.path).map_err(|_| edit::busy())?;
        self.refresh_library(&db).map_err(error)
    }
}
