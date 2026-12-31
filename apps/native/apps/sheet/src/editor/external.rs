//! The editor can keep presenting its current page while an MCP revision is laid out.
//! Only the visible editor requests work. Changes during a layout share the next read.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Weak, mpsc};

use sheet_css::StyledTree;
use sheet_db::{Db, DbError, DesignSummary};
use sheet_layout::Layout;
use sheet_model::{Document, NodeId, PageId, Transaction};
use sheet_render::{DisplayLists, Images, lay_out_visible};

use super::{Editor, Gesture, say};
use crate::history::{self, Step};

struct Revision {
    head: DesignSummary,
    doc: Arc<Document>,
    arrivals: Vec<Arrival>,
}

impl Revision {
    /// Reads the design as it is now, and what led there from the revision in `seen`.
    fn read(db: &Db, design: &str, seen: (i64, &Arc<Document>)) -> Result<Self, DbError> {
        let (head, doc) = db.current_design(design)?;
        let arrivals = arrivals(db, design, seen, (head.revision, &doc));
        Ok(Self { head, doc, arrivals })
    }
}

/// What outside edits mean for Undo.
enum Arrival {
    /// An agent's edit, as the transaction that takes it back.
    Agent(Transaction),
    /// Anything else. Undo leaves it alone, and steps it conflicts with are superseded.
    Other(Arc<Document>, Arc<Document>),
}

/// More edits than this arrive as one, so coming back to a tab never waits on a long replay.
const MAX_REPLAY: i64 = 1000;

/// The edits from `before` to `after`, oldest first. The log holds what each writer sent, so
/// replaying it gives every agent edit an exact inverse. Changes that aren't in the log
/// (project files, restores, the web editor) or don't replay to `after` count as one.
fn arrivals(db: &Db, design: &str, before: (i64, &Arc<Document>), after: (i64, &Arc<Document>)) -> Vec<Arrival> {
    if before.0 == after.0 { return Vec::new(); }
    replayed(db, design, before, after).unwrap_or_else(|| vec![Arrival::Other(before.1.clone(), after.1.clone())])
}

fn replayed(db: &Db, design: &str, before: (i64, &Arc<Document>), after: (i64, &Arc<Document>)) -> Option<Vec<Arrival>> {
    if !(1..=MAX_REPLAY).contains(&(after.0 - before.0)) { return None; }
    let edits = db.edits_between(design, before.0, after.0).ok()??;
    if !edits.iter().any(|edit| edit.agent) { return None; }
    // Copied once: each agent edit then applies in place, whatever the size of the design.
    let mut doc = Document::clone(before.1);
    let mut changed = HashSet::new();
    let mut arrivals = Vec::with_capacity(edits.len());
    for edit in edits {
        let shown = (!edit.agent).then(|| Arc::new(doc.clone()));
        let mut result = doc.apply_owned(&edit.transaction).ok()?;
        // Record the source for exact chat undo matching. Replay always
        // allocates a fresh transaction ID before writing.
        result.inverse.id = edit.transaction.id;
        changed.extend(result.changed);
        doc = result.document;
        match (shown, arrivals.last_mut()) {
            (None, _) => arrivals.push(Arrival::Agent(result.inverse)),
            (Some(_), Some(Arrival::Other(_, last))) => *last = Arc::new(doc.clone()),
            (Some(shown), _) => arrivals.push(Arrival::Other(shown, Arc::new(doc.clone()))),
        }
    }
    same(&doc, after.1, &changed).then_some(arrivals)
}

/// Whether a replay that touched `changed` ended at the saved document. Renames and the
/// time of the save are not edits.
fn same(replayed: &Document, saved: &Document, changed: &HashSet<NodeId>) -> bool {
    let metadata = |doc: &Document| sheet_model::Metadata { updated_at: 0., ..doc.metadata.clone() };
    replayed.nodes.len() == saved.nodes.len()
        && changed.iter().all(|id| replayed.nodes.get(id) == saved.nodes.get(id))
        && replayed.roots == saved.roots
        && replayed.stylesheets == saved.stylesheets
        && replayed.stylesheet_order == saved.stylesheet_order
        && replayed.components == saved.components
        && replayed.instances == saved.instances
        && metadata(replayed) == metadata(saved)
}

impl Editor {
    /// Local retries and reopening a tab need the current document synchronously.
    pub fn reload(&mut self, db: &Db) -> bool {
        let read = self.read_newer(db);
        self.trim_undo();
        read
    }

    /// `reload` for a commit, which may be replaying a step. Every step keeps its place.
    pub(super) fn read_newer(&mut self, db: &Db) -> bool {
        match Revision::read(db, &self.design.id, self.seen()) {
            Ok(next) => self.accept_revision(next, None),
            Err(e) => {
                self.status = Some(say(&e));
                false
            }
        }
    }

    /// The saved revision this editor last read, without a gesture's preview.
    fn seen(&self) -> (i64, &Arc<Document>) {
        let doc = match &self.gesture {
            Gesture::Resizing { base, .. } | Gesture::Styling { base, .. } | Gesture::Variable { base, .. } => base,
            _ => &self.doc,
        };
        (self.revision(), doc)
    }

    /// Brings Undo and Redo up to `next`, which holds outside edits and nothing of the editor's own.
    pub(super) fn catch_up(&mut self, db: &Db, next: (i64, &Arc<Document>)) {
        let arrivals = arrivals(db, &self.design.id, self.seen(), next);
        self.accept_arrivals(arrivals, next.1);
    }

    /// An agent's edit is the newest step, and taking it back makes the ones below it safe
    /// again. What was undone earlier can't be redone over it.
    fn accept_arrivals(&mut self, arrivals: Vec<Arrival>, next: &Document) {
        let seen = self.seen().1.clone();
        history::rebase(&mut self.redo, &seen, next);
        for arrival in arrivals {
            match arrival {
                Arrival::Agent(inverse) => self.undo.push(Step::Agent(inverse)),
                Arrival::Other(before, after) => history::rebase(&mut self.undo, &before, &after),
            }
        }
    }

    fn accept_revision(&mut self, next: Revision, page: Option<PageLayout>) -> bool {
        if next.head.revision != self.revision() {
            self.accept_arrivals(next.arrivals, &next.doc);
        } else if next.doc.name == self.doc.name {
            return false;
        }
        self.design = next.head;
        self.withdraw_stale_restore();
        if let Some(page) = page {
            self.agent_motion.clear();
            self.stop_motion();
            self.doc = next.doc;
            if self
                .page
                .as_ref()
                .is_some_and(|id| !self.doc.is_page_node(id))
            {
                self.reset_page(None);
            }
            self.install_layout(page);
        } else {
            self.accept_document(next.doc);
        }
        true
    }
}

pub(super) struct PageLayout {
    pub(super) styled: StyledTree,
    pub(super) layout: Layout,
    pub(super) lists: DisplayLists,
    pub(super) awaits: bool,
    pub(super) frames: Vec<NodeId>,
}

impl PageLayout {
    pub(super) fn full(doc: &Document, page: &PageId, images: &Images, bounds: Option<[f32; 4]>) -> Self {
        // Display lists are recorded per layout root. On an added page that
        // would record the entire page, but the canvas paints its children.
        let record_lists = page.is_none() && doc.roots.iter().filter(|id| !doc.is_page_node(id)).nth(32).is_none();
        let ((styled, layout, lists), awaits) = Images::awaiting(|| {
            if record_lists {
                lay_out_visible(doc, page, images, bounds)
            } else {
                let (styled, layout) = sheet_render::lay_out(doc, page, images);
                (styled, layout, DisplayLists::default())
            }
        });
        Self {
            styled,
            layout,
            lists,
            awaits,
            frames: Vec::new(),
        }
    }

    pub(super) fn restyle(doc: &Document, page: &PageId, styled: &StyledTree, layout: &Layout) -> Option<Self> {
        let (styled, layout) = sheet_render::restyle_paint_only(doc, page, styled, layout)?;
        Some(Self { styled, layout, lists: Default::default(), awaits: false, frames: Vec::new() })
    }

    pub(super) fn splice(
        before: &Document,
        doc: &Document,
        page: &PageId,
        images: &Images,
        styled: &StyledTree,
        layout: &Layout,
    ) -> Option<Self> {
        let frames = sheet_render::changed_frames(before, doc, page, layout)?;
        let (result, awaits) = Images::awaiting(|| {
            let (first, rest) = frames.split_first()?;
            let (styled, layout) = sheet_render::relayout_root(doc, page, images, styled, layout, first)?;
            let (mut styled, mut layout) = (Arc::new(styled), Arc::new(layout));
            for frame in rest {
                if !sheet_render::relayout_root_mut(doc, page, images, &mut styled, &mut layout, frame) {
                    return None;
                }
            }
            Some((Arc::unwrap_or_clone(styled), Arc::unwrap_or_clone(layout)))
        });
        let (styled, layout) = result?;
        Some(Self {
            styled,
            layout,
            lists: Default::default(),
            awaits,
            frames,
        })
    }
}

type Snapshot = (Arc<Document>, Arc<StyledTree>, Arc<Layout>);

struct Request {
    design: String,
    seen: (i64, Arc<Document>),
    page: PageId,
    bounds: Option<[f32; 4]>,
    images: Images,
    layout_awaits: bool,
    base: Option<Snapshot>,
}

impl Request {
    fn new(ed: &Editor) -> Self {
        let base = ed
            .laid
            .as_ref()
            .filter(|(_, layout)| {
                Arc::ptr_eq(layout, &ed.layout) && ed.playing.is_none() && ed.motion_frame.is_none()
            })
            .map(|(doc, layout)| (doc.clone(), ed.styled.clone(), layout.clone()));
        let (revision, seen) = ed.seen();
        Self {
            design: ed.design.id.clone(),
            seen: (revision, seen.clone()),
            page: ed.page.clone(),
            bounds: ed.padded_view(),
            images: ed.images.clone(),
            layout_awaits: ed.layout_awaits,
            base,
        }
    }

    fn prepare(self, db: &Db) -> Result<(Revision, PageLayout), DbError> {
        let next = Revision::read(db, &self.design, (self.seen.0, &self.seen.1))?;
        let page = self.page.filter(|id| next.doc.is_page_node(id));
        let layout = self
            .base
            .and_then(|(before, styled, layout)| {
                PageLayout::splice(&before, &next.doc, &page, &self.images, &styled, &layout)
                    .or_else(|| (!self.layout_awaits).then(|| PageLayout::restyle(&next.doc, &page, &styled, &layout)).flatten())
            })
            .unwrap_or_else(|| PageLayout::full(&next.doc, &page, &self.images, self.bounds));
        Ok((next, layout))
    }
}

type Wake = Arc<dyn Fn() + Send + Sync>;

enum Job {
    Prepare(Request),
    Release(Snapshot),
}

struct Worker {
    requests: mpsc::Sender<Job>,
    results: mpsc::Receiver<Result<(Revision, PageLayout), DbError>>,
}

impl Worker {
    fn start(path: PathBuf, wake: Option<Wake>) -> std::io::Result<Self> {
        let (requests, jobs) = mpsc::channel();
        let (send, results) = mpsc::channel();
        std::thread::Builder::new().name("sheet-layout".into()).spawn(move || {
            sheet_render::workers::interactive_thread();
            let db = match Db::open_worker(&path) {
                Ok(db) => db,
                Err(e) => {
                    eprintln!("Sheet could not open the canvas layout worker ({e}). Reloading in the editor.");
                    drop(send);
                    if let Some(wake) = &wake { wake(); }
                    return;
                }
            };
            for job in jobs {
                match job {
                    Job::Release(old) => drop(old),
                    Job::Prepare(request) => {
                        if send.send(request.prepare(&db)).is_err() { return; }
                        if let Some(wake) = &wake { wake(); }
                    }
                }
            }
        })?;
        Ok(Self { requests, results })
    }
}

struct Pending {
    doc: Weak<Document>,
    layout: Weak<Layout>,
    images: u64,
}

#[derive(Default)]
pub(crate) struct ExternalEdits {
    last_poll: Option<(u64, f64)>,
    retry_at: Option<f64>,
    worker: Option<Worker>,
    pending: Option<Pending>,
    wake: Option<Wake>,
}

impl ExternalEdits {
    pub fn on_ready(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.wake = Some(Arc::new(wake));
    }

    pub fn park(&mut self) {
        self.worker = None;
        self.pending = None;
        self.invalidate();
    }

    pub fn invalidate(&mut self) {
        self.last_poll = None;
        self.retry_at = None;
    }

    fn retry_at(&mut self, due: f64, tx: &mut rune::Tx) {
        self.last_poll = None;
        self.retry_at = Some(due);
        tx.wake_at(due);
    }

    fn retry(&mut self, ed: &mut Editor, error: DbError, clock: f64, tx: &mut rune::Tx) -> bool {
        let busy = error.is_busy();
        self.retry_at(clock + if busy { 0.1 } else { 0.4 }, tx);
        if busy {
            return false;
        }
        let message = say(&error);
        let changed = ed.status.as_ref() != Some(&message);
        ed.status = Some(message);
        changed
    }

    fn reload(&mut self, ed: &mut Editor, db: &Db, clock: f64, tx: &mut rune::Tx) -> bool {
        let previous = ed.status.clone();
        if ed.reload_external(db) {
            return true;
        }
        self.retry_at(clock + 0.4, tx);
        ed.status != previous
    }

    pub fn poll(&mut self, ed: &mut Editor, db: &Db, clock: f64, watching: bool, tx: &mut rune::Tx) -> bool {
        if !ed.gesture.is_idle() {
            return false;
        }
        if let Some(due) = self.retry_at && clock < due {
            tx.wake_at(due);
            return false;
        }
        self.retry_at = None;
        let mut changed = false;
        if let (Some(worker), Some(pending)) = (&self.worker, &self.pending) {
            // Camera and selection changes are fine. A tab, page, local commit,
            // or replacement layout invalidates the base of the prepared page.
            let current = std::ptr::eq(pending.doc.as_ptr(), Arc::as_ptr(&ed.doc))
                && std::ptr::eq(pending.layout.as_ptr(), Arc::as_ptr(&ed.layout));
            match worker.results.try_recv() {
                Ok(Ok((next, page))) => {
                    // Destroying thousands of old styles and boxes can itself cost
                    // a frame. Release them before the worker takes its next job.
                    let retired = if current
                        && (!page.awaits || pending.images == ed.images.generation())
                    {
                        let old = (ed.doc.clone(), ed.styled.clone(), ed.layout.clone());
                        changed = ed.show_external(db, |ed| ed.accept_revision(next, Some(page)));
                        ed.trim_undo();
                        old
                    } else {
                        self.last_poll = None;
                        (next.doc, Arc::new(page.styled), Arc::new(page.layout))
                    };
                    let _ = worker.requests.send(Job::Release(retired));
                }
                Ok(Err(e)) if current => {
                    self.pending = None;
                    return self.retry(ed, e, clock, tx);
                }
                Ok(Err(_)) => self.last_poll = None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.park();
                    return self.reload(ed, db, clock, tx);
                }
                Err(mpsc::TryRecvError::Empty) => return false,
            }
            self.pending = None;
        }

        // Read the generation before the query. While the worker is busy we leave it
        // untouched, so the next job always starts with the latest committed snapshot.
        let generation = db.edit_generation();
        if self
            .last_poll
            .is_some_and(|(seen, at)| seen == generation && (watching || clock - at < 0.4))
        {
            return changed;
        }
        self.last_poll = Some((generation, clock));
        let revision = db.revision(&ed.design.id);
        match revision {
            Ok(Some(rev)) if rev != ed.revision() => {}
            Err(e) => return self.retry(ed, e, clock, tx) || changed,
            _ => return changed,
        }
        let Some(path) = db.file() else {
            return self.reload(ed, db, clock, tx) || changed;
        };
        if self.worker.is_none() {
            match Worker::start(path.into(), self.wake.clone()) {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => eprintln!(
                    "Sheet could not start the canvas layout worker ({e}). Reloading in the editor."
                ),
            }
        }
        let images = ed.images.generation();
        if let Some(worker) = &self.worker
            && worker.requests.send(Job::Prepare(Request::new(ed))).is_ok()
        {
            self.pending = Some(Pending {
                doc: Arc::downgrade(&ed.doc),
                layout: Arc::downgrade(&ed.layout),
                images,
            });
            changed
        } else {
            self.worker = None;
            self.reload(ed, db, clock, tx) || changed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_failed_synchronous_fallback_retries_without_another_wal_event() {
        let dir = tempfile::tempdir().expect("catalog");
        let path = dir.path().join("fallback.db");
        let mut app = crate::App::init_at(path.clone(), true);
        app.create();
        let writer = rusqlite::Connection::open(path).expect("writer");
        app.with_editor(|ed, db| {
            let generation = db.edit_generation();
            let (requests, jobs) = mpsc::channel();
            drop(jobs);
            let (_send, results) = mpsc::channel();
            let mut edits = ExternalEdits { worker: Some(Worker { requests, results }), ..Default::default() };
            writer.execute("UPDATE design SET revision = 1, canvas_document = 'broken'", []).expect("bad snapshot");
            let mut tx = rune::Tx::default();
            assert!(edits.poll(ed, db, 0., true, &mut tx));
            assert!(edits.last_poll.is_none() && ed.status.is_some());
            assert_eq!(tx.wakes, [Duration::from_millis(400)]);
            writer.execute("UPDATE design SET canvas_document = ?1", [ed.doc.to_json()]).expect("repair");
            assert_eq!(db.edit_generation(), generation);
            let (send, ready) = mpsc::channel();
            edits.on_ready(move || { let _ = send.send(()); });
            let mut tx = rune::Tx { clock: 0.4, ..Default::default() };
            assert!(!edits.poll(ed, db, 0.4, true, &mut tx));
            ready.recv_timeout(Duration::from_secs(5)).expect("retried worker");
            assert!(edits.poll(ed, db, 0.5, true, &mut tx));
            assert_eq!(ed.revision(), 1);
            assert!(tx.wakes.is_empty());
        });
    }

    #[test]
    fn watched_revision_and_worker_failures_retry_without_another_edit() {
        let dir = tempfile::tempdir().expect("catalog");
        let path = dir.path().join("retry.db");
        std::fs::File::create(&path).expect("file");
        let db = Db::open_worker(&path).expect("connection without schema");
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let ed = app.editor_mut().expect("editor");
        let mut edits = ExternalEdits::default();
        let mut tx = rune::Tx::default();
        assert!(edits.poll(ed, &db, 0., true, &mut tx));
        assert!(ed.status.is_some());
        assert_eq!(tx.wakes, [Duration::from_millis(400)]);
        let generation = db.edit_generation();
        let _initialized = Db::open(&path).expect("install schema");
        assert_eq!(db.edit_generation(), generation);
        let mut tx = rune::Tx { clock: 0.5, ..Default::default() };
        assert!(!edits.poll(ed, &db, 0.5, true, &mut tx));
        assert_eq!(edits.last_poll, Some((generation, 0.5)));
        assert!(tx.wakes.is_empty());

        let (requests, _jobs) = mpsc::channel();
        let (send, results) = mpsc::channel();
        edits.worker = Some(Worker { requests, results });
        edits.pending = Some(Pending {
            doc: Arc::downgrade(&ed.doc), layout: Arc::downgrade(&ed.layout), images: ed.images.generation(),
        });
        send.send(Err(DbError::Invalid("Worker read failed".into()))).expect("worker error");
        assert!(edits.poll(ed, &db, 0.5, true, &mut tx));
        assert_eq!(ed.status.as_deref(), Some("Worker read failed"));
        assert_eq!(tx.wakes, [Duration::from_millis(400)]);
        assert!(edits.pending.is_none());
        let mut tx = rune::Tx { clock: 1., ..Default::default() };
        assert!(!edits.poll(ed, &db, 1., true, &mut tx));
        assert_eq!(edits.last_poll, Some((generation, 1.)));
        assert!(!edits.poll(ed, &db, 20., true, &mut tx));
        assert_eq!(edits.last_poll, Some((generation, 1.)));
        assert!(tx.wakes.is_empty());
    }
}
