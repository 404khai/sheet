//! Writes from an edit link. The library applies each one to the design as it is now, through the
//! same checked transactions as the owner's editor, and nothing outside that design can be named.
use std::io::Read;
use std::sync::atomic::AtomicUsize;

use sheet_db::comments::{ImageSize, agent_author};
use sheet_db::remote::{Edit, Outgoing};

use super::*;

/// Room for a few large pictures. Cloudflare stops at 100 MB.
pub const MAX_EDIT: usize = 64 * 1024 * 1024;
const WRITERS: usize = 6;
static WRITING: AtomicUsize = AtomicUsize::new(0);

struct Writing;

impl Writing {
    fn begin() -> Option<Self> {
        let claim = |n: usize| (n < WRITERS).then_some(n + 1);
        WRITING.try_update(Ordering::AcqRel, Ordering::Acquire, claim).ok().map(|_| Self)
    }
}

impl Drop for Writing {
    fn drop(&mut self) { WRITING.fetch_sub(1, Ordering::AcqRel); }
}

fn failed(status: u16) -> Reply {
    if status == 503 { busy() } else { error(status) }
}

fn busy() -> Reply {
    let mut reply = refused(503, "The desktop is saving other edits.");
    if let Some(h) = crate::header("Retry-After", "1") { reply.add_header(h); }
    reply
}

impl State {
    /// A slow upload has its own thread, so it never holds up the guests who are only looking.
    pub(super) fn edit(self: &Arc<Self>, design: Arc<Design>, mut req: Request) {
        let Some(writing) = Writing::begin() else { let _ = req.respond(busy()); return };
        let state = self.clone();
        let _ = std::thread::Builder::new().name("sheet-viewer-edit".into()).stack_size(8 * 1024 * 1024).spawn(move || {
            let _writing = writing;
            let reply = state.save(&design, &mut req).unwrap_or_else(|reply| reply);
            if !state.stopped.load(Ordering::Acquire) { let _ = req.respond(reply); }
        });
    }

    fn save(&self, design: &Design, req: &mut Request) -> Result<Reply, Reply> {
        let key = header(req, "X-Sheet-Guest").filter(|k| valid_guest(k)).ok_or_else(|| error(400))?.to_owned();
        let guest = lock(&design.room).visit(&key, Instant::now()).ok_or_else(|| error(429))?;
        let too_big = || refused(413, "This edit is larger than 64 MB. Add smaller pictures, or fewer at a time.");
        if req.body_length().is_some_and(|len| len > MAX_EDIT) { return Err(too_big()); }
        let mut body = Vec::new();
        req.as_reader().take(MAX_EDIT as u64 + 1).read_to_end(&mut body).map_err(|_| error(400))?;
        if body.len() > MAX_EDIT { return Err(too_big()); }
        let out = Outgoing::decode(&body).map_err(|e| refused(400, &e.to_string()))?;
        drop(body);
        let db = Db::open_worker(&self.path).map_err(|_| busy())?;
        design.refresh(&db).map_err(failed)?;
        // Stopping the link while an edit arrived stops the edit too.
        let saving = lock(&design.saving);
        if design.revoked.load(Ordering::Acquire) || self.stopped.load(Ordering::Acquire) { return Err(error(403)); }
        let author = if matches!(out.edit, Edit::Comment { .. } | Edit::Reply { .. }) { agent_author(&guest.name, &key) } else { format!("guest:{}", guest.name) };
        let granted = |id: &str| lock(&design.scene).readable(id);
        match db.apply_outgoing(&design.target.design, &out, &author, granted) {
            Ok(()) => {}
            Err(e) if e.is_busy() => return Err(busy()),
            Err(sheet_db::DbError::NotFound { .. }) => return Err(error(410)),
            Err(e) => return Err(refused(409, &e.to_string())),
        }
        drop(saving);
        // The edit is saved. If its state can't be read yet, the page sends it again and hears so.
        design.refresh(&db).map_err(failed)?;
        let turn = lock(&design.scene).turn;
        Ok(reply(200, "application/json", format!("{{\"turn\":{turn}}}").into_bytes()))
    }
}

impl Design {
    /// Reads everything an editor shows. Renames, comments and grids don't move the revision.
    pub(super) fn refresh_whole(&self, db: &Db, assets: i64) -> Result<(), u16> {
        let id = &self.target.design;
        let mut scene = lock(&self.scene);
        let (revision, document) = db.live_document(id).map_err(|e| unread(&e))?;
        let beside = db.beside(id).map_err(|_| 503u16)?;
        let same = scene.saved.as_ref().is_some_and(|(r, doc)| *r == revision && doc.name == document.name)
            && scene.assets == assets && *scene.beside == beside;
        if same { return Ok(()); }
        scene.granted.extend(sheet_model::assets::references(&document).into_iter().map(std::borrow::Cow::into_owned));
        scene.saved = Some((revision, document));
        scene.assets = assets;
        if *scene.beside != beside { scene.beside = Arc::new(beside); }
        scene.turn += 1;
        drop(scene);
        self.changed.notify_all();
        Ok(())
    }

    /// A picture in a comment, named "thread/picture" or "thread/picture/thumb".
    pub(super) fn picture(&self, db: &Db, req: &Request) -> Reply {
        let mut parts = header(req, "X-Sheet-Image").unwrap_or_default().split('/');
        let (Some(thread), Some(picture)) = (parts.next(), parts.next()) else { return error(400) };
        let size = if parts.next() == Some("thumb") { ImageSize::Thumbnail } else { ImageSize::Full };
        match db.comment_image(&self.target.design, thread, picture, size) {
            Ok(png) => reply(200, "image/png", png),
            Err(_) => error(404),
        }
    }
}
