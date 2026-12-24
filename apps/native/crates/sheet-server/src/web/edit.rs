//! Edits from a page. The library applies each one to the design as it is now, through the same
//! checked transactions as the desktop editor.
use sheet_db::comments::ImageSize;
use sheet_db::remote::{Edit, Outgoing};

use super::*;

/// Room for a few large pictures. Cloudflare stops at 100 MB.
pub const MAX_EDIT: usize = 64 * 1024 * 1024;
const WRITERS: usize = 6;
static WRITING: AtomicUsize = AtomicUsize::new(0);

fn failed(status: u16) -> Reply {
    if status == 503 { busy() } else { error(status) }
}

pub(super) fn busy() -> Reply {
    let mut reply = refused(503, "The desktop is busy with other requests.");
    if let Some(h) = crate::header("Retry-After", "1") { reply.add_header(h); }
    reply
}

impl State {
    /// Runs `work` on its own thread, so a slow upload or drawing never holds up other pages.
    pub(super) fn apart(self: &Arc<Self>, slot: Option<Slot>, mut req: Request, work: impl FnOnce(&Self, &mut Request) -> Result<Reply, Reply> + Send + 'static) {
        let Some(slot) = slot else { let _ = req.respond(busy()); return };
        let state = self.clone();
        let _ = std::thread::Builder::new().name("sheet-web-request".into()).stack_size(8 * 1024 * 1024).spawn(move || {
            let _slot = slot;
            let reply = work(&state, &mut req).unwrap_or_else(|reply| reply);
            if !state.stopped.load(Ordering::Acquire) { let _ = req.respond(reply); }
        });
    }

    pub(super) fn edit(self: &Arc<Self>, browser: Arc<Browser>, id: &str, req: Request) {
        let id = id.to_owned();
        self.apart(Slot::take(&WRITING, WRITERS), req, move |state, req| state.save(&browser, &id, req));
    }

    fn save(&self, browser: &Browser, id: &str, req: &mut Request) -> Result<Reply, Reply> {
        let too_big = || refused(413, "This edit is larger than 64 MB. Add smaller pictures, or fewer at a time.");
        let body = body(req, MAX_EDIT).map_err(|reply| if reply.status_code().0 == 413 { too_big() } else { reply })?;
        let out = Outgoing::decode(&body).map_err(|e| refused(400, &e.to_string()))?;
        drop(body);
        let db = Db::open_worker(&self.path).map_err(|_| busy())?;
        let design = self.design(&db, id).map_err(failed)?;
        // Removing the browser while an edit arrived stops the edit too.
        let saving = browser.allowed().ok_or_else(|| error(403))?;
        // Comments are the owner's own, here as on the desktop.
        let author = if matches!(out.edit, Edit::Comment { .. } | Edit::Reply { .. }) { "user".to_owned() } else { format!("guest:{}", browser.name) };
        match db.apply_outgoing(id, &out, &author) {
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

/// A picture in a comment, named "thread/picture" or "thread/picture/thumb".
pub(super) fn picture(db: &Db, id: &str, req: &Request) -> Reply {
    let mut parts = header(req, "X-Sheet-Image").unwrap_or_default().split('/');
    let (Some(thread), Some(picture)) = (parts.next(), parts.next()) else { return error(400) };
    let size = if parts.next() == Some("thumb") { ImageSize::Thumbnail } else { ImageSize::Full };
    db.comment_image(id, thread, picture, size).map_or_else(|_| error(404), |png| reply(200, "image/png", png))
}
