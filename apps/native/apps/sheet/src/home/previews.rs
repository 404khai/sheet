//! One cancellable batch for the visible grid. It first reads every thumbnail kept on
//! disk at once, older ones too, so the grid fills in one step. Then it draws those that
//! are missing or old, one at a time. The worker, SQLite connection and GPU go away after.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use rune::time::Instant;

use sheet_db::Db;
use sheet_render::Images;

use super::{Home, Preview, THUMB, THUMB_PAD, Thumb, kept_thumbs, read_thumb, thumb_path, write_thumb};

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub(super) struct Loader {
    wake: Option<Wake>,
    batch: Option<Batch>,
    /// Counts designs pointed at, so only the one the pointer rests on is read.
    pointed: Arc<AtomicU64>,
}

struct Batch {
    cancel: Arc<AtomicBool>,
    results: mpsc::Receiver<Result<Finished, String>>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct Job {
    id: String,
    revision: i64,
    resume: Option<Images>,
    /// The grid already shows something for it.
    shown: bool,
}

pub(crate) struct Finished {
    id: String,
    revision: i64,
    awaiting: Option<(u64, Images)>,
    stale: bool,
    /// The library's asset stamp when it was drawn, if known.
    stamp: Option<i64>,
    preview: Option<Preview>,
}

/// The thumbnails on disk for `jobs`, read together. Returns what is still to be drawn.
fn read_kept(db: &Db, dir: &Path, jobs: Vec<Job>) -> (Vec<Finished>, Vec<Job>) {
    let Ok(stamp) = db.asset_stamp() else { return (Vec::new(), jobs) };
    let kept = kept_thumbs(dir);
    let found = sheet_render::workers::each(&jobs, |job| {
        let (revision, seen, path) = kept.get(&job.id).filter(|_| job.resume.is_none())?;
        let current = (*revision, *seen) == (job.revision, stamp);
        if !current && job.shown { return None; }
        Some((current, read_thumb(path)?))
    });
    let (mut finished, mut left, mut previous) = (Vec::new(), Vec::new(), None);
    for (mut job, found) in jobs.into_iter().zip(found) {
        let current = matches!(found, Some((true, _)));
        if let Some((_, preview)) = found {
            job.shown = true;
            let mut preview = Some(preview);
            share_cover(&mut previous, &mut preview);
            finished.push(Finished { id: job.id.clone(), revision: job.revision, awaiting: None, stale: !current, stamp: Some(stamp), preview });
        }
        if !current { left.push(job); }
    }
    (finished, left)
}

/// Thumbnails for the first screen, read while the window is still opening.
pub(crate) fn first_screen(db: &Db, dir: &Path) -> Vec<Finished> {
    const TILES: usize = 32;
    let Ok(designs) = db.project_heads() else { return Vec::new() };
    let jobs = designs.into_iter().take(TILES)
        .map(|d| Job { id: d.id, revision: d.revision, resume: None, shown: false }).collect();
    read_kept(db, dir, jobs).0
}

/// `first_screen`, given up after `wait`: a slow disk must not hold the window back, and
/// the grid's own batch reads whatever is missing.
pub(crate) fn first_screen_within(path: &Path, dir: &Path, wait: Duration) -> Vec<Finished> {
    let (path, dir) = (path.to_owned(), dir.to_owned());
    within(wait, move || Db::open_worker(&path).map(|db| first_screen(&db, &dir)).unwrap_or_default())
}

/// What `read` returns on a thread of its own, or nothing when it takes longer than `wait`.
pub(super) fn within<T: Default + Send + 'static>(wait: Duration, read: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, kept) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new().name("sheet-first-thumbnails".into()).spawn(move || {
        sheet_render::workers::interactive_thread();
        let _ = send.send(read());
    });
    if reader.is_err() { return T::default(); }
    kept.recv_timeout(wait).unwrap_or_default()
}

/// Static covers from duplicated designs can use the same texture. Keep
/// the comparison off the UI thread in live windows and retain at most one
/// previous handle for the duration of a batch. No revision or loading
/// state is shared. A replacement always arrives in a new Pixels handle.
fn share_cover(previous: &mut Option<rune::Pixels>, preview: &mut Option<Preview>) {
    let Some(Preview::Image(pixels)) = preview else { return };
    if let Some(last) = previous.as_ref()
        && last.gamut() == pixels.gamut()
        && last.with_rgba(|w, h, bytes| {
            pixels.with_rgba(|x, y, other| (x, y) == (w, h) && bytes == other)
        }) == Some(Some(true))
    {
        *pixels = last.clone();
    } else {
        *previous = Some(pixels.clone());
    }
}

impl Job {
    fn draw(self, db: &Db, batch: &Images, dir: Option<&Path>) -> Finished {
        let Self {
            id,
            revision,
            resume,
            ..
        } = self;
        let stamp = db.asset_stamp().ok();
        let kept = dir.zip(stamp);
        if resume.is_none()
            && let Some(preview) = kept.and_then(|(dir, stamp)| {
                let path = thumb_path(dir, &id, revision, stamp)?;
                // Assets changed somewhere in the library, but this design shows none.
                if !path.exists()
                    && let Some((drawn, _, old)) = kept_thumbs(dir).remove(&id)
                    && drawn == revision
                    && !db.mentions_assets(&id).unwrap_or(true)
                {
                    std::fs::rename(old, &path).ok()?;
                }
                read_thumb(&path)
            })
        {
            return Finished {
                id,
                revision,
                awaiting: None,
                stale: false,
                stamp,
                preview: Some(preview),
            };
        }
        // Keep downloaded pixels only until this batch's last tile settles.
        // Local images are private to one tile and drop after its draw.
        let remote = resume.as_ref().unwrap_or(batch);
        let generation = remote.generation();
        let images = &remote.for_thumbnail();
        let (((preview, external), failed), awaiting) = Images::awaiting(|| {
            Images::failing(|| {
                Images::external(|| {
                    let rec = db.get(&id).ok()?;
                    // An agent may have changed the design since this row was scheduled.
                    if rec.summary.revision != revision {
                        return None;
                    }
                    let prepared = sheet_render::lay_out_recorded(&rec.document, &None, images);
                    match sheet_render::capture::thumbnail_prepared(
                        Arc::new(rec.document),
                        prepared,
                        THUMB,
                        THUMB_PAD,
                        2.0,
                        images,
                    ) {
                        Ok(Some(px)) => Some(Preview::Image(px)),
                        Ok(None) => Some(Preview::Empty),
                        Err(e) => {
                            eprintln!(
                                "[sheet] the thumbnail of design {id} could not be drawn ({e})"
                            );
                            None
                        }
                    }
                })
            })
        });
        if !awaiting
            && !failed
            && !external
            && let (Some((dir, stamp)), Some(preview)) = (kept, &preview)
            && db.asset_stamp().ok() == Some(stamp)
            && db.revision(&id).ok() == Some(Some(revision))
        {
            write_thumb(dir, &id, revision, stamp, preview);
        }
        Finished {
            id,
            revision,
            awaiting: awaiting.then(|| (generation, remote.clone())),
            stale: false,
            stamp,
            preview,
        }
    }
}

impl Batch {
    fn start(
        path: PathBuf,
        dir: Option<PathBuf>,
        images: Images,
        jobs: Vec<Job>,
        wake: Wake,
    ) -> std::io::Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (send, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("sheet-thumbnails".into())
            .spawn(move || {
                sheet_render::workers::interactive_thread();
                match Db::open_worker(&path) {
                    Ok(db) => {
                        let jobs = match &dir {
                            Some(dir) => {
                                let (kept, left) = read_kept(&db, dir, jobs);
                                let any = !kept.is_empty();
                                for thumb in kept {
                                    let _ = send.send(Ok(thumb));
                                }
                                if any { wake(); }
                                left
                            }
                            None => jobs,
                        };
                        sheet_render::workers::background_thread();
                        let batch = images.thumbnail_batch();
                        let mut previous = None;
                        for job in jobs {
                            if stop.load(Ordering::Acquire) {
                                break;
                            }
                            let mut result = job.draw(&db, &batch, dir.as_deref());
                            share_cover(&mut previous, &mut result.preview);
                            if stop.load(Ordering::Acquire) || send.send(Ok(result)).is_err() {
                                break;
                            }
                            wake();
                        }
                    }
                    Err(e) => {
                        let _ = send.send(Err(e.to_string()));
                    }
                }
                drop(send);
                wake();
            })?;
        Ok(Self { cancel, results })
    }
}

impl Home {
    pub fn on_previews_ready(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.loader.wake = Some(Arc::new(wake));
    }

    /// Visible designs without a current thumbnail, which a page has its desktop draw.
    #[cfg(target_arch = "wasm32")]
    pub fn wanted(&self) -> Vec<(String, i64)> {
        self.preview_designs()
            .filter(|d| self.previews.get(&d.id).is_none_or(|t| t.revision != d.revision))
            .map(|d| (d.id.clone(), d.revision))
            .collect()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn preview(&self, id: &str) -> Option<&Preview> { self.previews.get(id)?.preview.as_deref() }

    /// The designs on screen, which are the likely ones to be opened next.
    #[cfg(target_arch = "wasm32")]
    pub fn on_screen(&self) -> Vec<(String, i64)> {
        self.preview_designs().map(|d| (d.id.clone(), d.revision)).collect()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn supply(&mut self, id: String, revision: i64, preview: Option<Preview>) {
        self.install(Finished { id, revision, awaiting: None, stale: false, stamp: None, preview });
        self.redraw_rows();
    }

    pub fn needs_preview_step(&self) -> bool {
        !crate::LINKED && self.loader.wake.is_none() && self.previews_pending()
    }

    pub(super) fn viewport_changed(&mut self) {
        if let Some(batch) = &self.loader.batch {
            batch.cancel.store(true, Ordering::Release);
        }
        if let Some(wake) = &self.loader.wake {
            wake();
        }
    }

    pub fn park(&mut self) {
        self.loader.batch = None;
        // Keep a screenful ready for the return to Home, about 30 MiB. The other
        // previews can be decoded from disk without holding up the editor.
        let keep: Vec<_> = self
            .preview_designs()
            .take(24)
            .map(|d| d.id.clone())
            .collect();
        self.previews
            .retain(|id, t| t.awaiting.is_none() && keep.contains(id));
    }

    fn jobs(&self) -> Vec<Job> {
        let mut jobs: Vec<_> = self
            .preview_designs()
            .filter_map(|d| {
                let shown = self.previews.get(&d.id);
                let existing = shown.filter(|t| t.revision == d.revision);
                if existing.is_some_and(|t| !t.needs_redraw()) {
                    return None;
                }
                Some(Job {
                    resume: existing
                        .and_then(|t| t.awaiting.as_ref().map(|(_, batch)| batch.clone())),
                    id: d.id.clone(),
                    revision: d.revision,
                    shown: shown.is_some(),
                })
            })
            .collect();
        jobs.sort_by_key(|job| job.resume.is_some());
        jobs
    }

    pub(crate) fn show_kept(&mut self, thumbs: Vec<Finished>) {
        for thumb in thumbs {
            self.install(thumb);
        }
    }

    /// Reads the design the pointer rests on, so that opening it skips the database.
    pub(super) fn read_ahead(&mut self, db: &Db, id: &str) {
        const REST: Duration = Duration::from_millis(60);
        let Some(path) = db.database_path().map(Path::to_owned).filter(|_| self.loader.wake.is_some()) else { return };
        let turn = self.loader.pointed.fetch_add(1, Ordering::Relaxed) + 1;
        let (pointed, id) = (self.loader.pointed.clone(), id.to_owned());
        // Opening still works without it, only slower.
        let _ = std::thread::Builder::new().name("sheet-read-ahead".into()).spawn(move || {
            std::thread::sleep(REST);
            if pointed.load(Ordering::Relaxed) == turn && let Ok(db) = Db::open_worker(&path) {
                let _ = db.current_design(&id);
            }
        });
    }

    fn install(&mut self, thumb: Finished) {
        // A drawing that failed leaves the one already on its tile until it is tried again.
        let failed = thumb.preview.is_none() && thumb.awaiting.is_none();
        let preview = thumb.preview.map(Rc::new).or_else(|| self.previews.get(&thumb.id)?.preview.clone());
        self.previews.insert(
            thumb.id,
            Thumb {
                revision: thumb.revision,
                awaiting: thumb.awaiting,
                // Drawn while assets were changing.
                stale: thumb.stale || thumb.stamp.zip(self.asset_stamp).is_some_and(|(drawn, now)| drawn < now),
                stamp: thumb.stamp,
                failed,
                preview,
            },
        );
    }

    #[cfg(test)]
    pub(super) fn show_failed(&mut self, id: &str, revision: i64) {
        self.install(Finished { id: id.to_owned(), revision, awaiting: None, stale: false, stamp: None, preview: None });
    }

    fn receive_previews(&mut self) -> bool {
        let mut changed = false;
        while let Some(batch) = &self.loader.batch {
            match batch.results.try_recv() {
                Ok(Ok(thumb)) => {
                    if self
                        .preview_designs()
                        .any(|d| d.id == thumb.id && d.revision == thumb.revision)
                    {
                        self.install(thumb);
                        changed = true;
                    }
                }
                Ok(Err(e)) => {
                    eprintln!("[sheet] thumbnails could not open the library ({e})");
                    self.loader.wake = None;
                    self.loader.batch = None;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => self.loader.batch = None,
            }
        }
        changed
    }

    /// Snapshots get no wakeup after the frame they capture. With virtual
    /// rows the visible range first becomes known during that frame.
    pub fn settle_previews(&mut self, db: &Db) -> bool {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut changed = self.build_previews(db, Duration::MAX);
        while (self.previews_pending() || self.previews_awaiting()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            changed |= self.build_previews(db, Duration::MAX);
        }
        changed
    }

    /// Live windows wake on completion. Headless snapshots and in-memory
    /// databases can finish synchronously before the requested frame.
    pub fn build_previews(&mut self, db: &Db, budget: Duration) -> bool {
        if crate::LINKED { return false; }
        let changed = self.receive_previews();
        if self.loader.batch.is_some() {
            return changed;
        }
        let jobs = self.jobs();
        if jobs.is_empty() {
            return changed;
        }
        if let Some(wake) = self.loader.wake.clone()
            && let Some(path) = db.database_path()
        {
            match Batch::start(
                path.to_owned(),
                self.thumbs.clone(),
                self.images.clone(),
                jobs,
                wake,
            ) {
                Ok(batch) => self.loader.batch = Some(batch),
                Err(e) => {
                    eprintln!("[sheet] could not start the thumbnail worker ({e})");
                    self.loader.wake = None;
                }
            }
            return changed;
        }
        let start = Instant::now();
        let batch = self.images.thumbnail_batch();
        let mut previous = None;
        for job in jobs {
            let mut result = job.draw(db, &batch, self.thumbs.as_deref());
            share_cover(&mut previous, &mut result.preview);
            self.install(result);
            if start.elapsed() >= budget {
                break;
            }
        }
        true
    }
}

#[test]
fn repeated_covers_share_only_matching_static_pixels() {
    let mut previous = None;
    let mut draw = |width, height, last| {
        let mut bytes = vec![255; 8];
        bytes[7] = last;
        let mut preview = Some(Preview::Image(rune::Pixels::from_rgba(width, height, bytes)));
        share_cover(&mut previous, &mut preview);
        let Some(Preview::Image(pixels)) = preview else { panic!("image") };
        pixels
    };
    let storage = |p: &rune::Pixels| p.with_rgba(|_, _, data| data.as_ptr()).expect("pixels");
    let first = draw(2, 1, 200);
    let same = draw(2, 1, 200);
    let different_shape = draw(1, 2, 200);
    let different_alpha = draw(1, 2, 201);
    assert_eq!(storage(&first), storage(&same));
    assert_ne!(storage(&same), storage(&different_shape));
    assert_ne!(storage(&different_shape), storage(&different_alpha));
}
