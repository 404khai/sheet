use std::collections::HashMap;
use std::sync::{Arc, mpsc};

use sheet_db::{Db, DbError, VersionSummary};
use sheet_model::{Document, NodeId, PageId};

use super::{Editor, TextEdit};

type Completion<T> = mpsc::Receiver<Result<T, DbError>>;

fn worker_stopped() -> DbError {
    DbError::Invalid("The save worker stopped. Check the saved state and retry.".into())
}

fn completed<T>(job: &Completion<T>, wait: bool) -> Option<Result<T, DbError>> {
    if wait {
        if let Ok(result) = job.recv() {
            return Some(result);
        }
    } else {
        match job.try_recv() {
            Ok(result) => return Some(result),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
    }
    Some(Err(worker_stopped()))
}

struct Version {
    design: String,
    draft: Option<String>,
    target: String,
    message: String,
    document: Arc<Document>,
}

impl Version {
    fn write(&self, db: &Db) -> Result<Option<VersionSummary>, DbError> {
        let draft = self.draft.as_deref();
        let name = self.message.trim();
        let default;
        let name = if name.is_empty() {
            default = format!("Version {}", db.commits(&self.design, draft)?.len() + 1);
            &default
        } else { name };
        db.commit(&self.design, draft, name, &self.document, true)
    }
}

#[derive(Default)]
struct ViewState {
    cameras: Option<HashMap<PageId, ([f32; 2], f32)>>,
    folded: Option<Vec<NodeId>>,
}

impl ViewState {
    fn is_empty(&self) -> bool {
        self.cameras.is_none() && self.folded.is_none()
    }

    fn write(&self, db: &Db, id: &str) -> Result<(), DbError> {
        if let Some(ids) = &self.folded {
            db.set_collapsed_layers(id, ids)?;
        }
        if let Some(cameras) = &self.cameras {
            db.set_page_cameras(id, cameras)?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Saves {
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    writing: Option<Completion<()>>,
    version: Option<(Arc<Version>, Completion<Option<VersionSummary>>)>,
    version_error: Option<String>,
    view_error: Option<String>,
    next: ViewState,
}

impl Saves {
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

    pub fn save_version(&mut self, db: &Db) {
        if self.saves.version.is_some() {
            self.status = Some("A version is still being saved. Wait for it to finish before saving another.".into());
            return;
        }
        let version = Arc::new(Version {
            design: self.design.id.clone(),
            draft: self.branch.as_ref().map(|b| b.id.clone()),
            target: self.target_name(),
            message: self.version_name.text.clone(),
            document: self.doc.clone(),
        });
        let task = version.clone();
        if let Some(done) = self.saves.start(db, move |db| task.write(db)) {
            self.saves.version = Some((version, done));
            self.status = Some("Saving version…".into());
            self.committing = false;
        } else {
            self.version_result(db, &version, version.write(db));
        }
    }

    fn version_result(&mut self, db: &Db, version: &Version, result: Result<Option<VersionSummary>, DbError>) {
        self.status_seen = None;
        let target = &version.target;
        self.status = Some(match result {
            Ok(saved) => {
                self.saves.version_error = None;
                let mut message = match &saved {
                    Some(v) => format!("Saved \u{201c}{}\u{201d} as a version of {target} (+{} \u{2212}{} ~{}).", v.message, v.added, v.removed, v.changed),
                    None => format!("Nothing changed on {target} since its last saved version, so no version was saved."),
                };
                if self.design.id == version.design && self.branch.as_ref().map(|b| &b.id) == version.draft.as_ref() {
                    let snapshot = saved.as_ref().map(|v| (v.id.as_str(), &version.document));
                    if let Err(error) = self.load_versions(db, snapshot) {
                        message.push_str(&format!(" Could not refresh version history: {error}"));
                    }
                    if saved.is_some() && self.version_name.text == version.message {
                        self.version_name = TextEdit::new("");
                        self.committing = false;
                    }
                }
                message
            }
            Err(e) => {
                let message = format!("Could not save a version of {target}: {e}");
                eprintln!("Sheet: {message}");
                self.saves.version_error = Some(message.clone());
                message
            }
        });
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

    fn take_completed_saves(&mut self, db: &Db, wait: bool) -> bool {
        let mut changed = false;
        if let Some((version, done)) = &self.saves.version && let Some(result) = completed(done, wait) {
            let version = version.clone();
            self.saves.version = None;
            self.version_result(db, &version, result);
            changed = true;
        }
        if let Some(writing) = &self.saves.writing && let Some(result) = completed(writing, wait) {
            self.saves.writing = None;
            changed |= self.save_result(result);
        }
        changed
    }

    pub fn poll_saves(&mut self, db: &Db) -> bool {
        let changed = self.take_completed_saves(db, false);
        if self.saves.writing.is_some() || self.saves.next.is_empty() {
            return changed;
        }
        let next = Arc::new(std::mem::take(&mut self.saves.next));
        let id = self.design.id.clone();
        let state = next.clone();
        self.saves.writing = self.saves.start(db, move |db| state.write(db, &id));
        if self.saves.writing.is_some() {
            return changed;
        }
        changed | self.save_result(next.write(db, &self.design.id))
    }

    pub fn finish_saves(&mut self, db: &Db) -> Option<String> {
        self.take_completed_saves(db, true);
        let next = std::mem::take(&mut self.saves.next);
        if !next.is_empty() {
            self.save_result(next.write(db, &self.design.id));
        }
        match (self.saves.version_error.take(), self.saves.view_error.take()) {
            (Some(version), Some(view)) => Some(format!("{version} {view}")),
            (version, view) => version.or(view),
        }
    }

    fn save_result(&mut self, result: Result<(), DbError>) -> bool {
        if let Err(error) = result {
            let message = format!("The camera or folded layers could not be remembered ({error}). The design itself is unchanged.");
            eprintln!("Sheet: {message}");
            self.saves.view_error = Some(message.clone());
            self.status = Some(message);
            return true;
        }
        self.saves.view_error = None;
        false
    }
}
