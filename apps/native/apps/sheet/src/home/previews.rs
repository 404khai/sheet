//! One cancellable batch for the visible grid. Only two finished images can
//! wait for the UI. The worker, SQLite connection and GPU go away after a batch.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use rune::time::Instant;

use sheet_db::Db;
use sheet_render::Images;

use super::{Home, Preview, THUMB, THUMB_PAD, Thumb, read_thumb, write_thumb};

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub(super) struct Loader {
    wake: Option<Wake>,
    batch: Option<Batch>,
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
}

struct Finished {
    id: String,
    revision: i64,
    awaiting: Option<(u64, Images)>,
    preview: Option<Preview>,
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
        } = self;
        let kept = dir.and_then(|dir| db.asset_stamp().ok().map(|s| (dir, s)));
        if resume.is_none()
            && let Some(preview) =
                kept.and_then(|(dir, stamp)| read_thumb(dir, &id, revision, stamp))
        {
            return Finished {
                id,
                revision,
                awaiting: None,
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
        let (send, results) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("sheet-thumbnails".into())
            .spawn(move || {
                sheet_render::workers::background_thread();
                match Db::open_worker(&path) {
                    Ok(db) => {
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
        self.install(Finished { id, revision, awaiting: None, preview });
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
        // Keep the first row ready for a quick return to Home. The other
        // previews can be decoded from disk without holding up the editor.
        // A page has no disk to read before its next frame, so it keeps a screenful.
        let keep: Vec<_> = self
            .preview_designs()
            .take(if crate::LINKED { 24 } else { 4 })
            .map(|d| d.id.clone())
            .collect();
        self.previews
            .retain(|id, t| t.awaiting.is_none() && keep.contains(id));
    }

    fn jobs(&self) -> Vec<Job> {
        let mut jobs: Vec<_> = self
            .preview_designs()
            .filter_map(|d| {
                let existing = self
                    .previews
                    .get(&d.id)
                    .filter(|t| t.revision == d.revision);
                if existing.is_some_and(|t| !t.needs_redraw()) {
                    return None;
                }
                Some(Job {
                    resume: existing
                        .and_then(|t| t.awaiting.as_ref().map(|(_, batch)| batch.clone())),
                    id: d.id.clone(),
                    revision: d.revision,
                })
            })
            .collect();
        jobs.sort_by_key(|job| job.resume.is_some());
        jobs
    }

    fn install(&mut self, thumb: Finished) {
        self.previews.insert(
            thumb.id,
            Thumb {
                revision: thumb.revision,
                awaiting: thumb.awaiting,
                preview: thumb.preview.map(Rc::new),
            },
        );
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
