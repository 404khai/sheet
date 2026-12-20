//! One waiter for all conditional session requests. The image workers never
//! wait for an edit and a quiet library with no viewers does no polling.
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

use super::*;

const MAX_WAITING: usize = 256;
const HEARTBEAT: Duration = Duration::from_secs(4);
// Other processes, image decodes and link revocation do not signal local commits.
const RECHECK: Duration = Duration::from_millis(250);

pub(super) struct Pending {
    request: Request,
    design: Arc<Design>,
    until: Instant,
}

pub(super) fn start(state: Arc<State>, path: &Path) -> Result<SyncSender<Pending>, String> {
    let (sender, receiver) = mpsc::sync_channel(MAX_WAITING);
    let db = Db::open_worker(path).map_err(|_| "Could not watch the design library. Reopen this file and try again.")?;
    std::thread::Builder::new().name("sheet-viewer-updates".into()).spawn(move || {
        state.wait_for_updates(&db, receiver);
    }).map_err(|_| "Could not start live updates. Close unused tabs and try again.")?;
    Ok(sender)
}

impl State {
    /// Only authenticated viewers with a previous version can wait. The first
    /// heartbeat (and a request arriving when the queue is full) returns at once.
    pub(super) fn dispatch(&self, db: &Db, mut request: Request, updates: &SyncSender<Pending>) {
        if let Some(id) = request.url().strip_prefix("/design/").and_then(|s| s.strip_suffix("/session"))
            && self.accepts(&request)
            && header(&request, "X-Sheet-Version").is_some_and(|v| !v.is_empty() && v.len() <= 64)
            && header(&request, "X-Sheet-Guest").is_some_and(valid_guest)
            && let Some(design) = self.authorized(&request, id)
        {
            let pending = Pending { design, request, until: Instant::now() + HEARTBEAT };
            request = match updates.try_send(pending) {
                Ok(()) => return,
                Err(TrySendError::Full(p) | TrySendError::Disconnected(p)) => p.request,
            };
        }
        self.respond(db, request);
    }

    fn respond(&self, db: &Db, request: Request) {
        // Recheck authorization and liveness after waiting, even on timeout.
        let reply = self.handle(db, &request);
        if !self.stopped.load(Ordering::Acquire) {
            let _ = request.respond(reply);
        }
    }

    fn wait_for_updates(&self, db: &Db, inbox: Receiver<Pending>) {
        let mut pending = Vec::new();
        let mut versions = HashMap::new();
        while !self.stopped.load(Ordering::Acquire) {
            if pending.is_empty() {
                let Ok(first) = inbox.recv() else { return };
                pending.push(first);
            }
            pending.extend(inbox.try_iter().take(MAX_WAITING - pending.len()));
            let seen = db.edit_generation();
            let now = Instant::now();
            versions.clear();
            let mut i = 0;
            while i < pending.len() {
                let wait = &pending[i];
                let design = &wait.design;
                // One indexed revision check per link, regardless of guest count.
                let version = versions.entry(Arc::as_ptr(design)).or_insert_with(|| {
                    let target = &design.target;
                    db.live_design_revision(&target.design, target.branch.as_deref()).ok().flatten()
                        .and_then(|rev| design.version(db, rev).ok())
                });
                if now >= wait.until || design.revoked.load(Ordering::Acquire)
                    || version.as_deref() != header(&wait.request, "X-Sheet-Version")
                {
                    self.respond(db, pending.swap_remove(i).request);
                } else {
                    i += 1;
                }
            }
            if !pending.is_empty() {
                db.wait_for_edit(seen, RECHECK);
            }
        }
    }
}
