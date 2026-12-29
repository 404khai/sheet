//! Images a design shows (`<img src>`, `background-image: url()`), decoded once and shared.
//!
//! Sources: `/api/asset/<id>` (and `asset:<id>`) from the design's own asset table, `data:` URLs,
//! `http(s)://` URLs, and local paths or `file:` URLs. A store that is asynchronous (the editor)
//! decodes off the UI thread. Separate bounded pools for remote and local sources take
//! the newest request first, so the screen just opened loads before one left behind.
//! `generation` moves when one arrives so the view lays out again. A synchronous store
//! (captures, the MCP server) decodes inline.

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use rune::{ImageError, ImageLimits, Pixels, RasterFormat};

/// Remote images larger than this are refused, as a browser tab would struggle with them too.
#[cfg(not(target_arch = "wasm32"))]
pub const MAX_REMOTE_BYTES: u64 = 25 * 1024 * 1024;
/// Decoded images are scaled down to this many pixels a side.
const MAX_SIDE: u32 = 4096;
const MAX_SOURCE_BYTES: u64 = 512 * 1024 * 1024;
const IMAGE_LIMITS: ImageLimits = ImageLimits::new()
    .with_max_source_side(65_535)
    .with_max_source_pixels(MAX_SOURCE_BYTES / 4)
    .with_max_source_alloc(MAX_SOURCE_BYTES);

/// Asset bytes by id, from whichever database the caller has open.
pub type AssetSource = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

type Job = Box<dyn FnOnce(bool) + Send>;

/// Decodes waiting for a decoder, run newest first.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Decoders {
    queue: Mutex<DecodeQueue>,
    ready: Condvar,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct DecodeQueue {
    jobs: Vec<Job>,
    active: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl Decoders {
    fn queue(remote: bool, job: Job) {
        // Network waits cannot starve local assets, and a page full of URLs
        // cannot create a new OS thread for every image.
        static LOCAL: OnceLock<Decoders> = OnceLock::new();
        static REMOTE: OnceLock<Decoders> = OnceLock::new();
        let (pool, width) = if remote {
            (&REMOTE, std::thread::available_parallelism().map_or(2, usize::from))
        } else {
            (&LOCAL, crate::workers::background_width())
        };
        pool.get_or_init(Decoders::default).run(job, remote, width.saturating_sub(1).clamp(1, 4));
    }

    /// A job passed false must settle without fetching or decoding on the caller.
    fn run(&'static self, job: Job, remote: bool, limit: usize) {
        let Ok(mut queue) = self.queue.lock() else { return job(false) };
        queue.jobs.push(job);
        if queue.active < limit {
            queue.active += 1;
            let started = if remote {
                std::thread::Builder::new().name("sheet-image".into()).spawn(move || {
                    crate::workers::background_thread();
                    self.work(true);
                }).map(|_| ())
            } else {
                crate::workers::spawn_background(move || self.work(false))
            };
            if started.is_err() {
                queue.active -= 1;
                if queue.active == 0 {
                    let jobs = std::mem::take(&mut queue.jobs);
                    drop(queue);
                    jobs.into_iter().rev().for_each(|job| job(false));
                    return;
                }
            }
        }
        drop(queue);
        if remote { self.ready.notify_one(); }
    }

    fn work(&self, remote: bool) {
        loop {
            let Ok(mut queue) = self.queue.lock() else { return };
            let job = loop {
                if let Some(job) = queue.jobs.pop() {
                    break job;
                }
                if !remote {
                    queue.active -= 1;
                    return;
                }
                let Ok(next) = self.ready.wait(queue) else { return };
                queue = next;
            };
            drop(queue);
            // Jobs settle their own slot even when decoding panics; this keeps the decoder.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(true)));
        }
    }
}

/// A browser page has no decoder threads: its images come from [`Images::supplied`].
#[cfg(target_arch = "wasm32")]
struct Decoders;

#[cfg(target_arch = "wasm32")]
impl Decoders {
    fn queue(_: bool, job: Job) {
        job(false);
    }
}

thread_local! {
    /// Set when a [`Images::get`] on this thread asked for an image still loading.
    static AWAITED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Set when a [`Images::get`] on this thread asked for an image that failed to load.
    static FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Set when a [`Images::get`] on this thread read a source outside the database (a file,
    /// a URL), which can change without the design or its assets changing.
    static EXTERNAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// While [`Images::painted`] runs: each source asked for on this thread, and why it was left out.
    static PAINTED: std::cell::RefCell<Option<Painted>> = const { std::cell::RefCell::new(None) };
}

/// Generated layers have no image URL. Keep their IDs separate from the
/// arbitrary image sources in the same frame.
#[derive(Default)]
pub(crate) struct Painted {
    pub sources: HashMap<String, Option<&'static str>>,
    pub rejected_layers: std::collections::BTreeMap<String, &'static str>,
}

/// Numbers each background load, so one that finishes after its slot was forgotten (or
/// loaded again) is dropped instead of bringing back what was there.
static LOADS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
enum Slot {
    Loading(u64),
    /// `svg` is the file the pixels were drawn from, if that is an SVG.
    Ready { pixels: Pixels, size: (f32, f32), svg: Option<Arc<[u8]>> },
    Failed(Failure),
}

#[derive(Clone)]
struct Failure {
    reason: &'static str,
    detail: String,
}

#[derive(Clone, Copy)]
enum Sources {
    All,
    Web,
    Embedded,
}

/// A slot and the sweep epoch it was last used in.
struct Entry {
    slot: Slot,
    used: u64,
}

// Group by decode side so even thumbnail lookups can borrow a long data URL.
type Slots = HashMap<u32, HashMap<Arc<str>, Entry>>;

#[derive(Default)]
struct SlotStore(Mutex<Slots>);

impl std::ops::Deref for SlotStore {
    type Target = Mutex<Slots>;
    fn deref(&self) -> &Self::Target { &self.0 }
}

#[cfg(target_os = "macos")]
impl Drop for SlotStore {
    fn drop(&mut self) {
        let had_decoded = self.0.get_mut().is_ok_and(|slots| {
            let had = slots.values().any(|m| m.values().any(|e| matches!(e.slot, Slot::Ready { .. })));
            slots.clear();
            slots.shrink_to_fit();
            had
        });
        if had_decoded {
            sheet_appkit::reclaim_memory();
        }
    }
}

/// Sizes read from headers for layout, or `None` when the source could not be measured.
type Measured = HashMap<Arc<str>, Arc<OnceLock<Option<(f32, f32)>>>>;

fn fit_supplied(pixels: &Pixels, side: u32) -> Option<Pixels> {
    let (w, h) = pixels.size();
    let longest = w.max(h);
    if longest <= side { return Some(pixels.clone()); }
    let scale = |n: u32| ((n as f64 * side as f64 / longest as f64).round() as u32).max(1);
    let (width, height) = (scale(w), scale(h));
    let (_, _, rgba) = pixels.to_rgba()?;
    let bytes = rune::downsample_rgba(w, h, &rgba, width, height).ok()?;
    Some(Pixels::from_rgba(width, height, bytes))
}

/// Says which addresses and paths someone else put in a design.
type Untrusted = Arc<dyn Fn(&str) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct Images {
    pub(crate) three: Arc<OnceLock<crate::three::Stills>>,
    slots: Arc<SlotStore>,
    measured: Arc<Mutex<Measured>>,
    sync_done: Arc<Condvar>,
    wake: Arc<OnceLock<Box<dyn Fn() + Send + Sync>>>,
    assets: AssetSource,
    generation: Arc<AtomicU64>,
    /// Moves at each [`Images::sweep`]; a slot not used since is dropped.
    epoch: Arc<AtomicU64>,
    background: bool,
    decode_side: u32,
    sources: Sources,
    /// Where a remote image this store lacks is asked for instead of fetched inline: the
    /// shared store, which fetches it in the background. Set on [`Images::preview`] stores.
    remote_via: Option<Box<Images>>,
    /// Asks the owner for an image, which arrives through [`Images::supply`].
    ask: Option<Arc<dyn Fn(&str) + Send + Sync>>,
    /// Fetches web images in place of this process's own client.
    download: Option<AssetSource>,
    untrusted: Option<Untrusted>,
    /// Reads how large an image is without decoding it. See [`Images::measuring`].
    measures: bool,
}

impl Default for Images {
    fn default() -> Self {
        Images::new(Arc::new(|_| None), false)
    }
}

impl Images {
    /// `background`: load remote images on a thread instead of inline.
    pub fn new(assets: AssetSource, background: bool) -> Images {
        Images { three: Arc::default(), slots: Arc::default(), measured: Arc::default(), sync_done: Arc::default(), wake: Arc::default(), assets, generation: Arc::default(), epoch: Arc::default(), background, decode_side: MAX_SIDE, sources: Sources::All, remote_via: None, ask: None, download: None, untrusted: None, measures: false }
    }

    /// A store that decodes nothing itself: `ask` is told each source once, and the owner
    /// answers with [`Images::supply`].
    pub fn supplied(ask: impl Fn(&str) + Send + Sync + 'static) -> Images {
        Images { ask: Some(Arc::new(ask)), ..Images::new(Arc::new(|_| None), true) }
    }

    /// Answers an `ask` with the image and its natural size, or `None` when it can't be shown.
    pub fn supply(&self, src: &str, image: Option<(Pixels, (f32, f32))>) {
        let Ok(mut slots) = self.slots.lock() else { return };
        let mut settled = false;
        for (&side, entries) in slots.iter_mut() {
            let Some(entry) = entries.get_mut(src).filter(|e| matches!(e.slot, Slot::Loading(_))) else { continue };
            entry.slot = match image.as_ref().and_then(|(px, size)| Some((fit_supplied(px, side)?, *size))) {
                Some((pixels, size)) => Slot::Ready { pixels, size, svg: None },
                None => Slot::Failed(Failure { reason: "unavailable", detail: format!("could not load {}", short(src)) }),
            };
            settled = true;
        }
        if !settled { return; }
        drop(slots);
        self.sync_done.notify_all();
        self.generation.fetch_add(1, Ordering::Relaxed);
        if let Some(wake) = self.wake.get() { wake(); }
    }

    /// Wake the UI when an asynchronous result is ready. Rune coalesces wakes.
    pub fn on_ready(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.wake.set(Box::new(wake));
    }

    /// Browser preview captures can read embedded and stored assets through their resolver.
    pub fn embedded(assets: AssetSource) -> Images {
        Images { sources: Sources::Embedded, ..Images::new(assets, false) }
    }

    /// Agent screenshots may resolve web images, but not paths on the host filesystem.
    pub fn web(assets: AssetSource) -> Images {
        Images { sources: Sources::Web, ..Images::new(assets, false) }
    }

    /// [`Images::web`] with web images fetched by `download`, which decides the addresses it reaches.
    pub fn web_through(assets: AssetSource, download: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> Images {
        Images { download: Some(Arc::new(download)), ..Images::web(assets) }
    }

    /// Loads the sources `untrusted` names only from public addresses, never from this computer.
    pub fn guarded(self, untrusted: impl Fn(&str) -> bool + Send + Sync + 'static) -> Images {
        Images { untrusted: Some(Arc::new(untrusted)), ..self }
    }

    /// Resolve only this revision's assets inline. Remote images use the
    /// shared background queue so a slow URL cannot hold up the first view.
    pub fn web_preview(&self, assets: AssetSource) -> Images {
        Images { assets, sources: Sources::Web, ..self.for_thumbnail() }
    }

    pub fn asset_source(&self) -> AssetSource {
        self.assets.clone()
    }

    /// Runs `f` (laying out what the screen now shows) and then drops every decoded image
    /// `f` did not ask for, so images of a design that was closed don't stay in memory for
    /// the session. Loads still in flight are kept. A dropped image decodes again if it is
    /// asked for later.
    pub fn sweep<R>(&self, f: impl FnOnce() -> R) -> R {
        if let Some(cache) = self.three.get() { cache.clear(); }
        self.forget_measured(|_| false);
        let epoch = self.epoch.fetch_add(1, Ordering::Relaxed) + 1;
        let out = f();
        if let Ok(mut slots) = self.slots.lock() {
            slots.retain(|_, entries| {
                entries.retain(|_, e| e.used >= epoch || matches!(e.slot, Slot::Loading(_)));
                if entries.capacity() > entries.len().saturating_mul(4) { entries.shrink_to_fit(); }
                !entries.is_empty()
            });
        }
        out
    }

    /// Forgets every image that failed to load, so the next ask loads it again (in the
    /// background for this store). Decoded and loading ones stay.
    pub fn retry_failed(&self) -> bool {
        let mut cleared = false;
        if let Ok(mut slots) = self.slots.lock() {
            slots.retain(|_, entries| {
                let before = entries.len();
                entries.retain(|_, e| !matches!(e.slot, Slot::Failed(_)));
                cleared |= before != entries.len();
                !entries.is_empty()
            });
        }
        cleared
    }

    /// How many images are held, decoded or not.
    pub fn len(&self) -> usize {
        self.slots.lock().map(|s| s.values().map(HashMap::len).sum()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Moves each time an image finishes loading (or fails), so a view can lay out again.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    /// Runs `f` and says whether it asked for an image that is still loading: what `f` drew
    /// then changes when that image arrives. Images that failed count as settled.
    pub fn awaiting<R>(f: impl FnOnce() -> R) -> (R, bool) {
        let before = AWAITED.replace(false);
        let out = f();
        (out, AWAITED.replace(before))
    }

    pub(crate) fn observe<R>(f: impl FnOnce() -> R) -> (R, (bool, bool, bool)) {
        let a = AWAITED.replace(false);
        let fa = FAILED.replace(false);
        let e = EXTERNAL.replace(false);
        let out = f();
        (out, (AWAITED.replace(a), FAILED.replace(fa), EXTERNAL.replace(e)))
    }

    pub(crate) fn note_observations((awaited, failed, external): (bool, bool, bool)) {
        if awaited { AWAITED.set(true); }
        if failed { FAILED.set(true); }
        if external { EXTERNAL.set(true); }
    }

    /// Runs `f` and says whether it asked for an image that failed to load (a fetch that timed
    /// out, a deleted asset): what `f` drew may change once that source is back.
    pub fn failing<R>(f: impl FnOnce() -> R) -> (R, bool) {
        let before = FAILED.replace(false);
        let out = f();
        (out, FAILED.replace(before))
    }

    /// Runs `f` and says whether it read an image from outside the database (a file path or
    /// a URL): what `f` drew may change with no new revision or asset stamp.
    pub fn external<R>(f: impl FnOnce() -> R) -> (R, bool) {
        let before = EXTERNAL.replace(false);
        let out = f();
        (out, EXTERNAL.replace(before))
    }

    /// A store reading the same assets that decodes inline, for exports: they need every
    /// image now, not on a later frame. It starts with the images this one has decoded.
    pub fn synchronous(&self) -> Images {
        let warm = Images { sources: self.sources, download: self.download.clone(), untrusted: self.untrusted.clone(), ..Images::new(self.assets.clone(), false) };
        if let (Ok(mine), Ok(mut theirs)) = (self.slots.lock(), warm.slots.lock()) {
            for (&side, entries) in mine.iter() {
                let ready = entries.iter().filter(|(_, e)| matches!(e.slot, Slot::Ready { .. }));
                theirs.entry(side).or_default().extend(ready.map(|(k, e)| (k.clone(), Entry { slot: e.slot.clone(), used: 0 })));
            }
        }
        warm
    }

    /// Like [`Images::synchronous`], for previews drawn on the UI thread: stored images decode
    /// inline, but a remote one not yet here is fetched in the background by this store, and
    /// left out (reported by [`Images::awaiting`] or [`Images::failing`]) rather than waited for.
    pub fn preview(&self) -> Images {
        Images { remote_via: Some(Box::new(self.clone())), ..self.synchronous() }
    }

    /// For laying out a page nobody looks at yet: stored images give their size from the file's
    /// header, with no pixels, and remote ones not here yet are reported by [`Images::awaiting`]
    /// instead of fetched.
    pub fn measuring(&self) -> Images {
        Images { measures: true, ..self.synchronous() }
    }

    pub fn inline_local(&self) -> Images {
        Images { background: false, remote_via: Some(Box::new(self.clone())), ..self.clone() }
    }

    /// One visible batch can share background downloads without keeping remote
    /// originals in the editor. Its last waiting tile releases the entire cache.
    pub fn thumbnail_batch(&self) -> Images {
        Images {
            wake: self.wake.clone(),
            sources: self.sources,
            download: self.download.clone(), untrusted: self.untrusted.clone(), ..Images::new(self.assets.clone(), self.background)
        }
    }

    /// A background thumbnail only needs local originals for this one tile.
    /// Keep the full natural dimensions and decode once per tile. Remote fetches
    /// still share the window's bounded decoder pool and wake it on completion.
    pub fn for_thumbnail(&self) -> Images {
        Images {
            sources: self.sources,
            remote_via: Some(Box::new(self.clone())),
            // A tile waiting on an HTTP image observes the batch's generation.
            generation: self.generation.clone(),
            download: self.download.clone(), untrusted: self.untrusted.clone(), ..Images::new(self.assets.clone(), false)
        }
    }

    /// Runs `f` and returns what each image it asked for drew as, fixed when it was asked for.
    /// A load that finishes later does not change what this frame recorded.
    pub(crate) fn painted<R>(f: impl FnOnce() -> R) -> (R, Painted) {
        let before = PAINTED.replace(Some(Painted::default()));
        let out = f();
        let painted = PAINTED.replace(before).unwrap_or_default();
        if !painted.rejected_layers.is_empty() { FAILED.set(true); }
        (out, painted)
    }

    pub(crate) fn rejected_layer(id: &str, reason: &'static str) {
        PAINTED.with_borrow_mut(|painted| {
            if let Some(painted) = painted {
                painted.rejected_layers.insert(id.to_owned(), reason);
            } else {
                FAILED.set(true);
            }
        });
    }

    /// The image `src` names and its natural size in px, starting a load when it is new.
    pub fn get(&self, src: &str) -> Option<(Pixels, (f32, f32))> {
        let src = src.trim();
        self.observed(src, self.side_of(src))
    }

    /// The natural size [`Self::get`] gives `src`. A store that loads inline reads it from the
    /// file's header, so laying out a page decodes none of the pictures it does not paint.
    pub fn natural_size(&self, src: &str) -> Option<(f32, f32)> {
        let src = src.trim();
        let full = || self.get(src).map(|(_, size)| size);
        let remote = src.starts_with("https://") || src.starts_with("http://");
        let held = || self.slots.lock().is_ok_and(|slots| slots.get(&self.side_of(src)).is_some_and(|entries| entries.contains_key(src)));
        if remote || self.background || self.measures || self.ask.is_some() || cfg!(target_arch = "wasm32") || self.denied(src).is_some() || held() {
            return full();
        }
        let cell = {
            let mut measured = self.measured.lock().ok()?;
            match measured.get(src) {
                Some(cell) => cell.clone(),
                None => measured.entry(Arc::from(src)).or_default().clone(),
            }
        };
        let size = *cell.get_or_init(|| {
            let read = std::panic::AssertUnwindSafe(|| measure(src, &self.assets, self.download.as_ref(), self.untrusted.as_ref(), MAX_SIDE));
            let failed = match std::panic::catch_unwind(read) {
                Ok(Slot::Ready { size, .. }) => return Some(size),
                Ok(Slot::Failed(failure)) => failure,
                _ => return None,
            };
            // Keep the failure, so a missing or slow source is not read a second time.
            if let Ok(mut slots) = self.slots.lock() {
                let used = self.epoch.load(Ordering::Relaxed);
                slots.entry(self.side_of(src)).or_default().entry(Arc::from(src)).or_insert(Entry { slot: Slot::Failed(failed), used });
            }
            None
        });
        if size.is_none() { return full(); }
        if asset_id(src).is_none() && !src.starts_with("data:") {
            EXTERNAL.set(true);
        }
        size
    }

    fn forget_measured(&self, keep: impl Fn(&str) -> bool) {
        if let Ok(mut measured) = self.measured.lock() { measured.retain(|key, _| keep(key)); }
    }

    /// The size [`Self::get`] loads `src` at. Only stored and local images are scaled down for a store
    /// that draws small.
    fn side_of(&self, src: &str) -> u32 {
        if src.starts_with("https://") || src.starts_with("http://") { MAX_SIDE } else { self.decode_side }
    }

    pub(crate) fn fetches_inline(&self, src: &str) -> bool {
        let src = src.trim();
        if self.background || self.measures || matches!(self.sources, Sources::Embedded) || !(src.starts_with("https://") || src.starts_with("http://")) {
            return false;
        }
        if let Some(via) = &self.remote_via {
            return via.fetches_inline(src);
        }
        !self.slots.lock().is_ok_and(|slots| {
            slots.get(&MAX_SIDE).and_then(|entries| entries.get(src)).is_some_and(|e| !matches!(e.slot, Slot::Loading(_)))
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn at_most(&self, side: u32) -> Self {
        Images { decode_side: side.clamp(1, MAX_SIDE), ..self.clone() }
    }

    /// `src` scaled to fit `side` px a side, for a preview tile: small to hold and to draw.
    pub fn thumb(&self, src: &str, side: u32) -> Option<Pixels> {
        self.observed(src.trim(), side.clamp(1, MAX_SIDE)).map(|(px, _)| px)
    }

    fn observed(&self, src: &str, side: u32) -> Option<(Pixels, (f32, f32))> {
        let out = self.fetch(src, side);
        if PAINTED.with_borrow(Option::is_some) {
            let reason = out.is_none().then(|| self.skipped_at(src, side).unwrap_or("pending"));
            PAINTED.with_borrow_mut(|painted| {
                if let Some(painted) = painted {
                    let slot = painted.sources.entry(src.to_owned()).or_insert(reason);
                    if reason.is_some() { *slot = reason; }
                }
            });
        }
        out
    }

    /// The SVG file a picture [`Self::get`] returned was drawn from, as it was read then. `None` for
    /// any other picture. This never reads a source, which may be slow or have changed since. Other
    /// sizes of it were loaded on their own, maybe from another file.
    pub(crate) fn svg_file(&self, src: &str) -> Option<Arc<[u8]>> {
        let src = src.trim();
        self.svg_file_at(src, self.side_of(src))
    }

    /// The file behind what [`Self::fetch`] has for `src` at `side`, from the store it has that from.
    fn svg_file_at(&self, src: &str, side: u32) -> Option<Arc<[u8]>> {
        if let Some(own) = self.slots.lock().ok()?.get(&side).and_then(|entries| entries.get(src)) {
            return match &own.slot {
                Slot::Ready { svg, .. } => svg.clone(),
                Slot::Loading(_) | Slot::Failed(_) => None,
            };
        }
        let remote = src.starts_with("http://") || src.starts_with("https://");
        self.remote_via.as_ref().filter(|_| remote)?.svg_file_at(src, side)
    }

    fn denied(&self, src: &str) -> Option<&'static str> {
        if src.is_empty() {
            return Some("missing");
        }
        match self.sources {
            Sources::All => None,
            _ if asset_id(src).is_some() || src.starts_with("data:") => None,
            Sources::Web if src.starts_with("http://") || src.starts_with("https://") => None,
            _ => Some("blocked"),
        }
    }

    fn fetch(&self, src: &str, side: u32) -> Option<(Pixels, (f32, f32))> {
        if self.denied(src).is_some() {
            FAILED.set(true);
            return None;
        }
        let remote = src.starts_with("http://") || src.starts_with("https://");
        if asset_id(src).is_none() && !src.starts_with("data:") {
            EXTERNAL.set(true);
        }
        let mut slots = self.slots.lock().ok()?;
        let used = self.epoch.load(Ordering::Relaxed);
        let mut deadline: Option<std::time::Instant> = None;
        loop {
            let entries = slots.entry(side).or_default();
            if let Some(e) = entries.get_mut(src) {
                e.used = used;
                match &e.slot {
                    Slot::Ready { pixels, size, .. } => return Some((pixels.clone(), *size)),
                    Slot::Loading(_) if !self.background && !(remote && self.remote_via.is_some()) => {
                        let end = *deadline.get_or_insert_with(|| std::time::Instant::now() + Duration::from_secs(5));
                        let Some(remaining) = end.checked_duration_since(std::time::Instant::now()) else {
                            AWAITED.set(true);
                            return None;
                        };
                        let (guard, timeout) = self.sync_done.wait_timeout(slots, remaining).ok()?;
                        slots = guard;
                        if timeout.timed_out() {
                            AWAITED.set(true);
                            return None;
                        }
                        continue;
                    }
                    Slot::Loading(_) => {
                        AWAITED.set(true);
                        return None;
                    }
                    Slot::Failed(_) => {
                        FAILED.set(true);
                        return None;
                    }
                }
            }
            break;
        }
        if remote && let Some(via) = &self.remote_via {
            drop(slots);
            return via.fetch(src, side);
        }
        if remote && self.measures {
            AWAITED.set(true);
            return None;
        }
        if let Some(ask) = &self.ask {
            let ready = slots.iter().filter(|(limit, _)| **limit > side).filter_map(|(&limit, entries)| {
                let Slot::Ready { pixels, size, .. } = &entries.get(src)?.slot else { return None };
                Some((limit, pixels, *size))
            }).max_by_key(|(limit, ..)| *limit);
            if let Some((_, pixels, size)) = ready && let Some(pixels) = fit_supplied(pixels, side) {
                let slot = Slot::Ready { pixels: pixels.clone(), size, svg: None };
                slots.entry(side).or_default().insert(Arc::from(src), Entry { slot, used });
                return Some((pixels, size));
            }
            let pending = slots.values().any(|m| m.get(src).is_some_and(|e| matches!(e.slot, Slot::Loading(_))));
            slots.entry(side).or_default().insert(Arc::from(src), Entry { slot: Slot::Loading(LOADS.fetch_add(1, Ordering::Relaxed)), used });
            drop(slots);
            if !pending { ask(src); }
            AWAITED.set(true);
            return None;
        }
        let entries = slots.entry(side).or_default();
        if self.background {
            // Reserve under the lookup lock so concurrent first reads queue one decode.
            let token = LOADS.fetch_add(1, Ordering::Relaxed);
            let key: Arc<str> = Arc::from(src);
            entries.insert(key.clone(), Entry { slot: Slot::Loading(token), used });
            drop(slots);
            let store = Arc::downgrade(&self.slots);
            let sync_done = self.sync_done.clone();
            let assets = Arc::downgrade(&self.assets);
            let download = self.download.clone();
            let untrusted = self.untrusted.clone();
            let generation = self.generation.clone();
            let wake = self.wake.clone();
            Decoders::queue(remote, Box::new(move |started| {
                let (Some(store), Some(assets)) = (store.upgrade(), assets.upgrade()) else { return };
                let pending = |e: &Entry| matches!(e.slot, Slot::Loading(t) if t == token);
                if !store.lock().is_ok_and(|slots| slots.get(&side).and_then(|m| m.get(&key)).is_some_and(pending)) {
                    return;
                }
                let slot = if started {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load(&key, &assets, download.as_ref(), untrusted.as_ref(), side)))
                        .unwrap_or_else(|_| Slot::Failed(Failure { reason: "decoding", detail: format!("decoding {} stopped unexpectedly", short(&key)) }))
                } else {
                    Slot::Failed(Failure { reason: "unavailable", detail: format!("could not start an image worker for {}", short(&key)) })
                };
                // A forgotten (or replaced) image must not return or wake a view.
                let Ok(mut slots) = store.lock() else { return };
                let Some(e) = slots.get_mut(&side).and_then(|m| m.get_mut(&key)) else { return };
                if !pending(e) { return; }
                e.slot = slot;
                drop(slots);
                sync_done.notify_all();
                generation.fetch_add(1, Ordering::Relaxed);
                if let Some(wake) = wake.get() { wake(); }
            }));
            AWAITED.set(true);
            return None;
        }
        let token = LOADS.fetch_add(1, Ordering::Relaxed);
        let key: Arc<str> = Arc::from(src);
        entries.insert(key.clone(), Entry { slot: Slot::Loading(token), used });
        drop(slots);
        let read = if self.measures { measure } else { load };
        let slot = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(src, &self.assets, self.download.as_ref(), self.untrusted.as_ref(), side)))
            .unwrap_or_else(|_| Slot::Failed(Failure { reason: "decoding", detail: format!("decoding {} stopped unexpectedly", short(src)) }));
        let out = match &slot {
            Slot::Ready { pixels, size, .. } => Some((pixels.clone(), *size)),
            Slot::Failed(_) => {
                FAILED.set(true);
                None
            }
            Slot::Loading(_) => None,
        };
        let mut stored = false;
        if let Ok(mut slots) = self.slots.lock() {
            let entries = slots.entry(side).or_default();
            if matches!(entries.get(&key).map(|e| &e.slot), Some(Slot::Loading(t)) if *t == token) {
                entries.insert(key, Entry { slot, used });
                stored = true;
            }
            self.sync_done.notify_all();
        }
        // Only signal shared background consumers when this synchronous view shares its
        // slot map with them (inline_local); private preview/thumbnail caches must not
        // bump the remote generation or invalidate share versions.
        let shares_background_slots = self.remote_via.as_ref().is_some_and(|via| Arc::ptr_eq(&self.slots, &via.slots));
        if stored && shares_background_slots {
            self.generation.fetch_add(1, Ordering::Relaxed);
            if let Some(wake) = self.wake.get() { wake(); }
        }
        out
    }

    /// Why `src` did not load, when it failed.
    pub fn error(&self, src: &str) -> Option<String> {
        match self.slots.lock().ok()?.get(&MAX_SIDE)?.get(src.trim()).map(|e| &e.slot) {
            Some(Slot::Failed(e)) => Some(e.detail.clone()),
            _ => None,
        }
    }

    /// A source-free reason for an omitted image. Never initiate a read while inspecting a frame.
    pub(crate) fn skipped(&self, src: &str) -> Option<&'static str> {
        let src = src.trim();
        self.skipped_at(src, self.side_of(src))
    }

    fn skipped_at(&self, src: &str, side: u32) -> Option<&'static str> {
        if let Some(reason) = self.denied(src) { return Some(reason); }
        let slots = self.slots.lock().ok()?;
        match slots.get(&side).and_then(|m| m.get(src)).map(|e| &e.slot) {
            Some(Slot::Failed(failure)) => Some(failure.reason),
            Some(Slot::Loading(_)) => Some("pending"),
            Some(Slot::Ready { .. }) => None,
            None if src.starts_with("http://") || src.starts_with("https://") => {
                drop(slots);
                self.remote_via.as_ref()?.skipped(src)
            }
            None => None,
        }
    }

    /// The last editor closed. Retire full-size originals and pending loads.
    /// Token checks discard a late decoder's result.
    pub fn release_originals(&self) {
        self.forget_measured(|_| false);
        let Ok(mut slots) = self.slots.lock() else { return };
        if !slots.is_empty() {
            let retired = std::mem::take(&mut *slots);
            self.generation.fetch_add(1, Ordering::Relaxed);
            self.sync_done.notify_all();
            drop(slots);
            drop(retired);
        }
    }

    /// Forgets `src` and its previews so the next use loads it again (an asset replaced or deleted).
    pub fn forget(&self, src: &str) {
        let src = src.trim();
        self.forget_where(|key| key == src);
    }

    /// Forgets the asset `id` under every source that names it.
    pub fn forget_asset(&self, id: &str) {
        self.forget_where(|key| asset_id(key) == Some(id));
    }

    fn forget_where(&self, matches: impl Fn(&str) -> bool) {
        self.forget_measured(|key| !matches(key));
        if let Ok(mut slots) = self.slots.lock() {
            let mut removed = false;
            slots.retain(|_, entries| {
                let before = entries.len();
                entries.retain(|key, _| !matches(key));
                removed |= entries.len() != before;
                !entries.is_empty()
            });
            if removed {
                self.sync_done.notify_all();
            }
        }
    }
}

/// The asset id a source names, if it is one of the design's assets.
pub fn asset_id(src: &str) -> Option<&str> {
    let src = src.trim();
    src.strip_prefix("/api/asset/").or_else(|| src.strip_prefix("asset:")).map(|id| id.split(['?', '#']).next().unwrap_or(id)).filter(|id| !id.is_empty())
}

#[cfg(not(target_arch = "wasm32"))]
/// The bytes at a web address, unless it can't be reached or holds more than a picture should.
pub fn download(src: &str) -> Option<Vec<u8>> {
    fetch_remote(src).ok().filter(|bytes| (bytes.len() as u64) < MAX_REMOTE_BYTES)
}

/// Only the owner's desktop can read pictures from other sites, so a page asks it for them.
#[cfg(target_arch = "wasm32")]
pub fn download(_: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
/// Whether an address is on the open internet, not this computer or a network it is on.
pub fn public_address(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => !ip.is_private() && !ip.is_loopback() && !ip.is_link_local() && !ip.is_documentation()
            && !matches!(ip.octets(), [0 | 224.., ..] | [100, 64..=127, ..] | [192, 0, 0, _] | [192, 88, 99, _]
                | [198, 18..=19, ..] | [168, 63, 129, 16]),
        std::net::IpAddr::V6(ip) => matches!(ip.segments()[0], 0x2000..=0x3fff)
            && !matches!(ip.segments(), [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..]),
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// A client that reaches only public addresses, also when it is redirected.
pub fn public_agent() -> ureq::Agent {
    ureq::AgentBuilder::new().try_proxy_from_env(false).timeout(Duration::from_secs(15))
        .resolver(|netloc: &str| {
            use std::{io, net::ToSocketAddrs};
            let addresses: Vec<_> = netloc.to_socket_addrs()?.collect();
            if addresses.is_empty() || addresses.iter().any(|addr| !public_address(addr.ip())) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            Ok(addresses)
        }).build()
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_remote(src: &str) -> Result<Vec<u8>, Failure> {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    fetch_with(AGENT.get_or_init(|| ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).max_idle_connections_per_host(8).build()), src)
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_with(agent: &ureq::Agent, src: &str) -> Result<Vec<u8>, Failure> {
    let response = agent.get(src).call().map_err(|e| Failure {
        reason: match &e {
            ureq::Error::Status(401 | 403, _) => "blocked",
            ureq::Error::Status(404 | 410, _) => "missing",
            _ => "unavailable",
        },
        detail: format!("could not fetch {src}: {e}"),
    })?;
    let mut buf = Vec::new();
    response.into_reader().take(MAX_REMOTE_BYTES).read_to_end(&mut buf)
        .map_err(|e| Failure { reason: "unavailable", detail: format!("could not read {src}: {e}") })?;
    Ok(buf)
}

#[cfg(not(target_arch = "wasm32"))]
fn inline_bytes(rest: &str) -> Result<Vec<u8>, Failure> {
    let (meta, body) = rest.split_once(',').ok_or_else(|| Failure { reason: "decoding", detail: "a data URL without a comma".into() })?;
    if meta.ends_with(";base64") {
        sheet_db::b64::decode(body).ok_or_else(|| Failure { reason: "decoding", detail: "a data URL with broken base64".into() })
    } else {
        Ok(percent_decode(body))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn bytes_of(src: &str, assets: &AssetSource, download: Option<&AssetSource>, untrusted: Option<&Untrusted>) -> Result<Vec<u8>, Failure> {
    if let Some(id) = asset_id(src) {
        return assets(id).ok_or_else(|| Failure { reason: "missing", detail: format!("asset {id} is not in this database") });
    }
    if let Some(rest) = src.strip_prefix("data:") {
        return inline_bytes(rest);
    }
    let web = src.starts_with("http://") || src.starts_with("https://");
    if untrusted.is_some_and(|untrusted| untrusted(src)) {
        static PUBLIC: OnceLock<ureq::Agent> = OnceLock::new();
        if web { return fetch_with(PUBLIC.get_or_init(public_agent), src); }
        return Err(Failure { reason: "blocked", detail: format!("{} came from a shared page, which cannot show this computer's files", short(src)) });
    }
    if web {
        return match download {
            Some(download) => download(src).ok_or_else(|| Failure { reason: "unavailable", detail: format!("could not fetch {src}") }),
            None => fetch_remote(src),
        };
    }
    let path = src.strip_prefix("file://").unwrap_or(src);
    std::fs::read(path).map_err(|e| Failure {
        reason: if e.kind() == std::io::ErrorKind::NotFound { "missing" } else { "unavailable" },
        detail: format!("could not read {path}: {e}"),
    })
}

pub fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        // Hex digits read as bytes: a slice of the str could end inside a multibyte character.
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let (Some(hi), Some(lo)) = (b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex))
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Confirm that an uploaded raster can be drawn by the same decoder as `load`.
/// A header probe alone can succeed on a truncated file.
#[cfg(not(target_arch = "wasm32"))]
pub fn validate_raster(bytes: &[u8], max_side: u32, max_pixels: u64) -> Result<(u32, u32), ImageError> {
    let limits = IMAGE_LIMITS
        .with_max_source_side(max_side)
        .with_max_source_pixels(max_pixels)
        .with_max_source_alloc(128 * 1024 * 1024);
    let (w, h) = natural_size(bytes)?;
    if w == 0 || h == 0 || w > max_side || h > max_side || u64::from(w) * u64::from(h) > max_pixels {
        return Err(ImageError("Image dimensions exceed the upload limits.".into()));
    }
    rune::raster_rgba_contain(bytes, MAX_SIDE, MAX_SIDE, limits)?;
    Ok((w, h))
}

pub fn natural_size(bytes: &[u8]) -> Result<(u32, u32), ImageError> {
    let (info, format) = rune::probe_raster_with_format(bytes, IMAGE_LIMITS)?;
    if !matches!(format, RasterFormat::Png | RasterFormat::Jpeg | RasterFormat::Gif | RasterFormat::Webp) {
        return Err(ImageError("Choose a PNG, JPEG, GIF or WebP image.".into()));
    }
    let [w, h] = info.upright_size.unwrap_or(info.encoded_size);
    Ok((w, h))
}

#[cfg(not(target_arch = "wasm32"))]
/// Whether a file is an SVG document: its first tag, past any declarations and comments, is `svg`.
pub fn is_svg(bytes: &[u8]) -> bool {
    let mut rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes).trim_ascii_start();
    loop {
        let end: &[u8] = match rest {
            [b'<', b'?', ..] => b"?>",
            [b'<', b'!', b'-', b'-', ..] => b"-->",
            // A document type may hold declarations of its own in brackets.
            [b'<', b'!', ..] => {
                let bracket = rest.iter().position(|&b| b == b'[');
                let close = rest.iter().position(|&b| b == b'>');
                if bracket.is_some_and(|bracket| close.is_none_or(|close| bracket < close)) { b"]" } else { b">" }
            }
            [b'<', name @ ..] => {
                let name = &name[..name.iter().position(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/')).unwrap_or(name.len())];
                return name == b"svg" || name.ends_with(b":svg");
            }
            // What is left of a document type after its brackets.
            [b'>', after @ ..] => {
                rest = after.trim_ascii_start();
                continue;
            }
            _ => return false,
        };
        let Some(at) = rest.windows(end.len()).position(|w| w == end) else { return false };
        rest = rest[at + end.len()..].trim_ascii_start();
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn intrinsic_size(bytes: &[u8]) -> Result<(f32, f32), ImageError> {
    if is_svg(bytes) {
        let (_, _, [w, h], _) = rune_image::native_svg::svg_rgba_with_size_and_limits(bytes, 1, IMAGE_LIMITS)?;
        Ok((w, h))
    } else {
        natural_size(bytes).map(|(w, h)| (w as f32, h as f32))
    }
}

/// Rune's SVG decoder has its own font set. Give both imported artwork and
/// export previews the fonts Sheet resolves for the text in the file.
pub fn svg_pixels(bytes: &[u8], side: u32) -> Result<Pixels, ImageError> {
    let fonts = crate::fonts::for_svg(&String::from_utf8_lossy(bytes));
    let options = fonts.into_iter().fold(rune::SvgRasterOptions::new(side), rune::SvgRasterOptions::font_bytes);
    let (w, h, rgba) = rune::svg_rgba_with_options(bytes, &options)?;
    Ok(Pixels::from_rgba(w, h, rgba))
}

#[cfg(not(target_arch = "wasm32"))]
/// Draws an SVG picture with its own size. Its shapes stay sharp when zoomed in, up to four
/// times that size, without holding a full-size bitmap for a small drawing.
fn drawn_svg(bytes: &[u8], side: u32) -> Result<(Pixels, (f32, f32)), ImageError> {
    // One px is enough to read the size, before anything larger is drawn.
    let (w, h) = intrinsic_size(bytes)?;
    let pixels = svg_pixels(bytes, ((w.max(h) * 4.0).ceil() as u32).clamp(512, 2048).min(side))?;
    Ok((pixels, (w, h)))
}

#[cfg(not(target_arch = "wasm32"))]
/// Decodes `src`, scaled down to fit `side` px a side.
fn load(src: &str, assets: &AssetSource, download: Option<&AssetSource>, untrusted: Option<&Untrusted>, side: u32) -> Slot {
    let bytes = match bytes_of(src, assets, download, untrusted) {
        Ok(b) => b,
        Err(e) => return Slot::Failed(e),
    };
    let failed = |e| Slot::Failed(Failure { reason: "decoding", detail: format!("could not decode {}: {e}", short(src)) });
    if is_svg(&bytes) {
        return match drawn_svg(&bytes, side) {
            Ok((pixels, size)) => Slot::Ready { pixels, size, svg: Some(bytes.into()) },
            Err(e) => failed(e),
        };
    }
    let (w, h) = match natural_size(&bytes) {
        Ok(size) => size,
        Err(e) => return failed(e),
    };
    let pixels = match rune::raster_rgba_contain(&bytes, side, side, IMAGE_LIMITS) {
        Ok((width, height, rgba)) => Pixels::from_rgba(width, height, rgba),
        Err(e) => return failed(e),
    };
    Slot::Ready { pixels, size: (w as f32, h as f32), svg: None }
}

#[cfg(not(target_arch = "wasm32"))]
/// The size [`load`] gives `src`, behind a single blank pixel.
fn measure(src: &str, assets: &AssetSource, download: Option<&AssetSource>, untrusted: Option<&Untrusted>, _: u32) -> Slot {
    let bytes = match bytes_of(src, assets, download, untrusted) {
        Ok(b) => b,
        Err(e) => return Slot::Failed(e),
    };
    match intrinsic_size(&bytes) {
        Ok(size) => Slot::Ready { pixels: Pixels::from_rgba(1, 1, vec![0; 4]), size, svg: None },
        Err(e) => Slot::Failed(Failure { reason: "decoding", detail: format!("could not read {}: {e}", short(src)) }),
    }
}

#[cfg(target_arch = "wasm32")]
use load as measure;

#[cfg(target_arch = "wasm32")]
fn load(src: &str, _: &AssetSource, _: Option<&AssetSource>, _: Option<&Untrusted>, _: u32) -> Slot {
    Slot::Failed(Failure { reason: "unavailable", detail: format!("could not load {} in a browser", short(src)) })
}

fn short(src: &str) -> String {
    if src.len() > 60 { format!("{}…", &src[..src.char_indices().nth(57).map(|(i, _)| i).unwrap_or(src.len())]) } else { src.to_owned() }
}

/// Every local asset id `doc` refers to in attributes, styles and rules.
pub fn asset_ids_in(doc: &sheet_model::Document) -> Vec<String> {
    sheet_model::assets::references(doc).into_iter().map(std::borrow::Cow::into_owned).collect()
}
