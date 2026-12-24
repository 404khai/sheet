//! The list of designs, their thumbnails, and making and deleting them.
use super::export::DRAWING;
use super::*;

const THUMB: (f32, f32) = (384.0, 216.0);
const THUMB_PAD: f32 = 16.0;
const MAKERS: usize = 4;
static MAKING: AtomicUsize = AtomicUsize::new(0);
const PAINTERS: usize = 6;
static PAINTING: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
pub(super) struct Listed {
    pub library: Library,
    pub turn: u64,
}

/// A drawn design, by the revision and asset stamp it was drawn at. Empty when it shows nothing.
pub(super) struct Thumbnail {
    of: (i64, i64),
    png: Arc<[u8]>,
}

#[cfg(test)]
impl Thumbnail {
    pub fn png(&self) -> Arc<[u8]> { self.png.clone() }
}

#[derive(serde::Deserialize)]
struct Named {
    /// Chosen by the page, so asking again after a lost answer makes nothing new.
    id: String,
    name: String,
}

impl State {
    pub(super) fn refresh_library(&self, db: &Db) -> Result<(), u16> {
        let designs = db.design_heads(sheet_db::Listing::Active).map_err(|_| 503u16)?;
        let public = db.public_designs().map_err(|_| 503u16)?;
        let mut listed = lock(&self.library.0);
        if listed.turn > 0 && listed.library.designs == designs && listed.library.public == public { return Ok(()); }
        listed.library.designs = designs;
        listed.library.public = public;
        listed.turn += 1;
        drop(listed);
        self.library.1.notify_all();
        Ok(())
    }

    pub(super) fn visibility(self: &Arc<Self>, browser: Arc<Browser>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&MAKING, MAKERS), req, move |state, req| {
            let public: bool = serde_json::from_slice(&body(req, 16)?).map_err(|_| error(400))?;
            let _saving = browser.allowed().ok_or_else(|| error(403))?;
            let db = Db::open_worker(&state.path).map_err(|_| edit::busy())?;
            db.set_public(&id, public).map_err(|e| error(unread(&e)))?;
            state.refresh_library(&db).map_err(error)?;
            Ok(reply(200, "application/json", b"{}".as_slice()))
        });
    }

    pub(super) fn create(self: &Arc<Self>, browser: Arc<Browser>, req: Request) {
        self.apart(Slot::take(&MAKING, MAKERS), req, move |state, req| {
            let Named { id, name } = serde_json::from_slice(&body(req, 1024)?).map_err(|_| error(400))?;
            if !valid_id(&id) || !id.starts_with("design_") || id.len() > 80 { return Err(error(400)); }
            let _saving = browser.allowed().ok_or_else(|| error(403))?;
            let db = Db::open_worker(&state.path).map_err(|_| edit::busy())?;
            if db.live_design_revision(&id).map_err(|_| edit::busy())?.is_none() {
                db.current_project().and_then(|p| db.create_in_project_as(id, &name, p.as_ref().map(|p| p.root.as_path())))
                    .map_err(|e| refused(409, &e.to_string()))?;
            }
            let _ = state.refresh_library(&db);
            Ok(reply(200, "application/json", b"{}".as_slice()))
        });
    }

    pub(super) fn delete(self: &Arc<Self>, browser: Arc<Browser>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&MAKING, MAKERS), req, move |state, _| {
            let _saving = browser.allowed().ok_or_else(|| error(403))?;
            let db = Db::open_worker(&state.path).map_err(|_| edit::busy())?;
            match db.delete_with_files(&id) {
                Ok(()) | Err(sheet_db::DbError::NotFound { .. }) => {}
                Err(e) => return Err(refused(409, &e.to_string())),
            }
            lock(&state.thumbnails).remove(&id);
            let gone = lock(&state.designs).remove(&id);
            if let Some(design) = gone { let _ = design.refresh(&db); }
            let _ = state.refresh_library(&db);
            Ok(reply(200, "application/json", b"{}".as_slice()))
        });
    }

    pub(super) fn thumbnail(self: &Arc<Self>, browser: Arc<Browser>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&PAINTING, PAINTERS), req, move |state, _| {
            let db = Db::open_worker(&state.path).map_err(|_| edit::busy())?;
            let png = state.drawn(&db, &id).map_err(error)?;
            if browser.removed() { return Err(error(403)); }
            Ok(reply(if png.is_empty() { 204 } else { 200 }, "image/png", png))
        });
    }

    fn drawn(&self, db: &Db, id: &str) -> Result<Arc<[u8]>, u16> {
        let _drawing = lock(&DRAWING);
        let stamp = db.asset_stamp().map_err(|_| 503u16)?;
        let (revision, doc) = db.live_document(id).map_err(|e| unread(&e))?;
        if let Some(kept) = lock(&self.thumbnails).get(id).filter(|t| t.of == (revision, stamp)) { return Ok(kept.png.clone()); }
        let images = self.images();
        let prepared = sheet_render::lay_out_recorded(&doc, &None, &images);
        let drawn = sheet_render::capture::thumbnail_prepared(doc, prepared, THUMB, THUMB_PAD, 2.0, &images).map_err(|_| 500u16)?;
        let png: Arc<[u8]> = match drawn {
            Some(pixels) => sheet_render::capture::encode_png(&pixels).map_err(|_| 500u16)?.into(),
            None => Arc::from([]),
        };
        lock(&self.thumbnails).insert(id.to_owned(), Thumbnail { of: (revision, stamp), png: png.clone() });
        Ok(png)
    }
}
