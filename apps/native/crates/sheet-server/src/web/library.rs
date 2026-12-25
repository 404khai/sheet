//! The list of designs, their thumbnails, and making and deleting them.
use super::export::DRAWING;
use super::*;

const THUMB: (f32, f32) = (384.0, 216.0);
const THUMB_PAD: f32 = 16.0;
const MAKERS: usize = 4;
const MAX_CREATE: usize = 32 * 1024;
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

enum Write<'a> {
    Create(Named),
    Visibility(&'a str, bool),
    Delete(&'a str),
}

fn parse_create(bytes: &[u8]) -> Result<Write<'static>, Reply> {
    if bytes.len() > MAX_CREATE { return Err(error(413)); }
    let named: Named = serde_json::from_slice(bytes).map_err(|_| error(400))?;
    if !valid_id(&named.id) || !named.id.starts_with("design_") || named.id.len() > 80
        || named.name.trim().is_empty() || named.name.chars().count() > 200 || named.name.chars().any(char::is_control)
    { return Err(error(400)); }
    Ok(Write::Create(named))
}

fn parse_visibility<'a>(id: &'a str, bytes: &[u8]) -> Result<Write<'a>, Reply> {
    if bytes.len() > 16 { return Err(error(413)); }
    Ok(Write::Visibility(id, serde_json::from_slice(bytes).map_err(|_| error(400))?))
}

fn write_error(e: sheet_db::DbError) -> Reply {
    if e.is_busy() { edit::busy() }
    else if matches!(e, sheet_db::DbError::NotFound { .. }) { error(410) }
    else { refused(409, &e.to_string()) }
}

impl State {
    pub(super) fn refresh_library(&self, db: &Db) -> Result<(), u16> {
        let designs = db.design_heads(sheet_db::Listing::Active).map_err(|_| 503u16)?;
        let public = db.public_designs().map_err(|_| 503u16)?;
        let kits = self.kit_heads();
        let mut listed = lock(&self.library.0);
        if listed.turn > 0 && listed.library.designs == designs && listed.library.public == public && listed.library.kits == kits { return Ok(()); }
        listed.library.kits = kits;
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
            state.write_library(&browser, None, parse_visibility(&id, &body(req, 16)?)?)
        });
    }

    pub(super) fn create(self: &Arc<Self>, browser: Arc<Browser>, req: Request) {
        self.apart(Slot::take(&MAKING, MAKERS), req, move |state, req| {
            state.write_library(&browser, None, parse_create(&body(req, MAX_CREATE)?)?)
        });
    }

    pub(super) fn delete(self: &Arc<Self>, browser: Arc<Browser>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&MAKING, MAKERS), req, move |state, _| {
            state.write_library(&browser, None, Write::Delete(&id))
        });
    }

    pub(super) fn replay_library(&self, browser: &Browser, replay: &relay::Replay, design: Option<(&str, &str)>, bytes: &[u8]) -> Result<Reply, Reply> {
        let _slot = Slot::take(&MAKING, MAKERS).ok_or_else(edit::busy)?;
        let write = match design {
            None => parse_create(bytes)?,
            Some((id, "visibility")) => parse_visibility(id, bytes)?,
            Some((id, "delete")) if bytes.is_empty() => Write::Delete(id),
            _ => return Err(error(400)),
        };
        self.write_library(browser, Some(replay), write)
    }

    fn write_library(&self, browser: &Browser, replay: Option<&relay::Replay>, write: Write<'_>) -> Result<Reply, Reply> {
        let db = Db::open_worker(&self.path).map_err(|_| edit::busy())?;
        let _saving = match replay {
            Some(replay) => browser.allowed_at(Some(replay.accepted_at)),
            None => browser.allowed(),
        }.ok_or_else(|| error(403))?;
        match write {
            Write::Create(Named { id, name }) => {
                if let Some(replay) = replay {
                    db.replay_create(&browser.id, replay.seq, &id, &name).map_err(write_error)?;
                } else if db.live_design_revision(&id).map_err(|_| edit::busy())?.is_none() {
                    db.current_project().and_then(|p| db.create_in_project_as(id, &name, p.as_ref().map(|p| p.root.as_path())))
                        .map_err(write_error)?;
                }
            }
            Write::Visibility(id, public) => {
                match replay {
                    Some(replay) => db.replay_visibility(&browser.id, replay.seq, id, public),
                    None => db.set_public(id, public),
                }.map_err(write_error)?;
            }
            Write::Delete(id) => {
                let deleted = match replay {
                    Some(replay) => db.replay_archive(&browser.id, replay.seq, id),
                    None => db.delete_with_files(id),
                };
                match deleted {
                    Ok(()) | Err(sheet_db::DbError::NotFound { .. }) => {}
                    Err(e) => return Err(write_error(e)),
                }
                if db.live_design_revision(id).map_err(write_error)?.is_none() {
                    lock(&self.thumbnails).remove(id);
                    let gone = lock(&self.designs).remove(id);
                    if let Some(design) = gone { let _ = design.refresh(&db); }
                }
            }
        }
        self.refresh_library(&db).map_err(error)?;
        Ok(reply(200, "application/json", b"{}".as_slice()))
    }

    pub(super) fn thumbnail(self: &Arc<Self>, browser: Arc<Browser>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&PAINTING, PAINTERS), req, move |state, _| {
            let db = Db::open_worker(&state.path).map_err(|_| edit::busy())?;
            let png = state.drawn(&db, &id).map_err(error)?;
            if browser.ended() { return Err(error(403)); }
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
