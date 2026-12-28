use std::collections::HashMap;
use std::sync::{Arc, mpsc};

use sheet_db::{Db, DbError};
use sheet_model::{NodeId, PageId};

use super::Editor;

type Completion<T> = mpsc::Receiver<Result<T, DbError>>;
type Pending<S, T> = Option<(Arc<S>, Completion<T>)>;

fn worker_stopped() -> DbError {
    DbError::Invalid("The save worker stopped. Check the saved state and retry.".into())
}

fn completed<S, T>(pending: &mut Pending<S, T>, wait: bool) -> Option<(Arc<S>, Result<T, DbError>)> {
    let (_, job) = pending.as_ref()?;
    let result = if wait {
        job.recv().ok()
    } else {
        match job.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => None,
        }
    };
    let (state, _) = pending.take()?;
    Some((state, result.unwrap_or_else(|| Err(worker_stopped()))))
}

#[derive(Clone, Default)]
struct ViewState {
    cameras: Option<HashMap<PageId, ([f32; 2], f32)>>,
    folded: Option<Vec<NodeId>>,
}

struct ViewErrors {
    folded: Option<DbError>,
    cameras: Option<DbError>,
}

impl ViewState {
    fn is_empty(&self) -> bool {
        self.cameras.is_none() && self.folded.is_none()
    }

    fn write(&self, db: &Db, id: &str) -> ViewErrors {
        ViewErrors {
            folded: self.folded.as_ref().and_then(|ids| db.set_collapsed_layers(id, ids).err()),
            cameras: self.cameras.as_ref().and_then(|cameras| db.set_page_cameras(id, cameras).err()),
        }
    }
}

#[derive(Default)]
pub(super) struct Saves {
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    writing: Pending<ViewState, ViewErrors>,
    retry: ViewState,
    next: ViewState,
}

impl Saves {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn idle(&self) -> bool {
        self.writing.is_none() && self.next.is_empty() && self.retry.is_empty()
    }

    fn take_view(&mut self) -> ViewState {
        ViewState {
            folded: self.next.folded.take().or(self.retry.folded.take()),
            cameras: self.next.cameras.take().or(self.retry.cameras.take()),
        }
    }

    fn start<T: Send + 'static>(&self, db: &Db, work: impl FnOnce(&Db) -> Result<T, DbError> + Send + 'static) -> Option<Completion<T>> {
        let wake = self.wake.clone()?;
        let path = db.database_path()?.to_owned();
        let (send, done) = mpsc::channel();
        sheet_render::workers::spawn_background(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Db::open_worker(&path).and_then(|db| work(&db))
            })).unwrap_or_else(|_| Err(worker_stopped()));
            let _ = send.send(result);
            wake();
        }).ok()?;
        Some(done)
    }
}

impl Editor {
    pub fn on_save_finished(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.saves.wake = Some(wake);
    }

    pub(super) fn save_folded(&mut self, db: &Db, ids: Vec<NodeId>) {
        self.saves.next.folded = Some(ids);
        self.poll_saves(db);
    }

    pub fn save_cameras(&mut self, db: &Db) {
        if let Some((page, pan, zoom)) = self.editing_camera() {
            self.page_cameras.insert(page, (pan, zoom));
        }
        if !self.page_cameras.is_empty() {
            self.saves.next.cameras = Some(self.page_cameras.clone());
            self.poll_saves(db);
        }
    }

    fn take_view_result(&mut self, wait: bool) -> bool {
        let Some((state, result)) = completed(&mut self.saves.writing, wait) else { return false };
        self.save_result(&state, result).is_some()
    }

    pub fn poll_saves(&mut self, db: &Db) -> bool {
        let changed = self.take_view_result(false);
        if self.saves.writing.is_some() || self.saves.next.is_empty() {
            return changed;
        }
        let next = Arc::new(self.saves.take_view());
        let id = self.design.id.clone();
        let state = next.clone();
        if let Some(done) = self.saves.start(db, move |db| Ok(state.write(db, &id))) {
            self.saves.writing = Some((next, done));
            return changed;
        }
        changed | self.save_result(&next, Ok(next.write(db, &self.design.id))).is_some()
    }

    pub fn finish_saves(&mut self, db: &Db) -> Option<String> {
        self.take_view_result(true);
        let next = self.saves.take_view();
        self.save_result(&next, Ok(next.write(db, &self.design.id)))
    }

    fn save_result(&mut self, state: &ViewState, result: Result<ViewErrors, DbError>) -> Option<String> {
        let error = match result {
            Ok(ViewErrors { folded, cameras }) => {
                if folded.is_some() { self.saves.retry.folded.clone_from(&state.folded); }
                if cameras.is_some() { self.saves.retry.cameras.clone_from(&state.cameras); }
                folded.or(cameras)?
            }
            Err(error) => {
                self.saves.retry.clone_from(state);
                error
            }
        };
        let field = match (&self.saves.retry.folded, &self.saves.retry.cameras) {
            (Some(_), Some(_)) => "camera and folded layers",
            (Some(_), None) => "folded layers",
            _ => "camera",
        };
        let message = format!("The {field} could not be remembered ({error}). The design itself is unchanged.");
        eprintln!("Sheet: {message}");
        self.status = Some(message.clone());
        self.status_seen = None;
        Some(message)
    }
}
