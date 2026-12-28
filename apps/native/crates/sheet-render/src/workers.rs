use std::cell::Cell;
use std::io;
use std::sync::OnceLock;

use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};

mod balance;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Frame,
    Background,
}

thread_local! {
    static LANE: Cell<Lane> = const { Cell::new(Lane::Frame) };
}

impl Lane {
    fn width(self) -> usize {
        // Pool sizes are fixed for the lifetime of the app. Avoid repeated
        // sysctls and creating a pool just to size the local image queue.
        static FRAMES: OnceLock<usize> = OnceLock::new();
        static BACKGROUND: OnceLock<usize> = OnceLock::new();
        let width = match self {
            Self::Frame => &FRAMES,
            Self::Background => &BACKGROUND,
        };
        *width.get_or_init(|| self.choose_width())
    }

    fn choose_width(self) -> usize {
        let available = std::thread::available_parallelism().map_or(1, usize::from);
        #[cfg(test)]
        if let Some(width) = std::env::var("SHEET_BENCH_FRAME_THREADS").ok().and_then(|v| v.parse::<usize>().ok()) {
            return width.clamp(1, available);
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(count) = sheet_appkit::core_count(self == Self::Frame) {
            return count.min(available);
        }
        match self {
            Self::Frame => available.min(16),
            Self::Background => available.saturating_sub(1).clamp(1, 4),
        }
    }

    fn enter(self) {
        LANE.set(self);
        #[cfg(target_os = "macos")]
        sheet_appkit::set_worker_qos(self == Self::Frame);
    }

    fn pool(self) -> io::Result<&'static ThreadPool> {
        static FRAMES: OnceLock<Result<ThreadPool, String>> = OnceLock::new();
        static BACKGROUND: OnceLock<Result<ThreadPool, String>> = OnceLock::new();
        let (slot, name) = match self {
            Self::Frame => (&FRAMES, "sheet-frame"),
            Self::Background => (&BACKGROUND, "sheet-bg"),
        };
        slot.get_or_init(|| {
            ThreadPoolBuilder::new()
                .num_threads(self.width())
                .stack_size(8 * 1024 * 1024)
                .thread_name(move |i| format!("{name}-{i}"))
                .start_handler(move |_| self.enter())
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| io::Error::other(e.clone()))
    }
}

pub fn background_thread() {
    Lane::Background.enter();
}

pub fn interactive_thread() {
    Lane::Frame.enter();
}

pub(crate) fn background_width() -> usize {
    Lane::Background.width()
}

pub(crate) fn can_split_frames() -> bool { LANE.get().width() > 1 }

#[cfg(test)]
pub(crate) fn frame_width() -> usize {
    let lane = LANE.get();
    if lane.width() < 2 { return 1; }
    lane.pool().map_or(1, ThreadPool::current_num_threads)
}

pub fn background<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    match Lane::Background.pool() {
        Ok(pool) => pool.install(work),
        Err(_) => work(),
    }
}

pub fn spawn_background(work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    Lane::Background.pool()?.spawn_fifo(move || {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
            eprintln!("A Sheet background job stopped unexpectedly.");
        }
    });
    Ok(())
}

/// Runs `work` on each of `items` across a few threads, keeping their order. It may wait
/// for the disk, so the threads are its own: a slow file never takes a core from layout.
pub fn each<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let lane = LANE.get();
    let threads = lane.width().min(8).min(items.len());
    if threads < 2 { return items.iter().map(work).collect(); }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let run = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(item) = items.get(i) else { return done };
            done.push((i, work(item)));
        }
    };
    let mut done = std::thread::scope(|scope| {
        let helpers: Vec<_> = (1..threads).filter_map(|_| {
            std::thread::Builder::new().name("sheet-read".into()).spawn_scoped(scope, || { lane.enter(); run() }).ok()
        }).collect();
        let mut done = run();
        for helper in helpers {
            match helper.join() {
                Ok(part) => done.extend(part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        done
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
pub(crate) fn frames<R: Sync, T: Send>(
    roots: &[R],
    work: impl Fn(&[R]) -> T + Sync,
) -> Option<Vec<T>> {
    distribute(roots, || None, work)
}

pub(crate) fn layout_frames<T: Send>(
    doc: &sheet_model::Document, roots: &[String], work: impl Fn(&[String]) -> T + Sync,
) -> Option<Vec<T>> {
    distribute(roots, || balance::layers(doc, roots), work)
}

pub(crate) fn record_frames<T: Send>(
    layout: &sheet_layout::Layout, roots: &[usize], work: impl Fn(&[usize]) -> T + Sync,
) -> Option<Vec<T>> {
    distribute(roots, || balance::boxes(layout, roots), work)
}

fn distribute<R: Sync, T: Send>(
    roots: &[R], costs: impl FnOnce() -> Option<Vec<u16>>, work: impl Fn(&[R]) -> T + Sync,
) -> Option<Vec<T>> {
    let lane = LANE.get();
    if roots.len() < 2 || lane.width() < 2 { return None; }
    let pool = lane.pool().ok()?;
    let jobs = pool.current_num_threads() * 4;
    let run = &work;
    let balance = roots.len() > jobs;
    #[cfg(test)]
    let balance = balance && std::env::var_os("SHEET_BENCH_EQUAL_BATCHES").is_none();
    if balance && let Some(costs) = costs() {
        let batches = balance::batches(&costs, jobs);
        drop(costs);
        // Indexed collection keeps source order, even when a faster core
        // steals a later batch. Merge and paint depend on this order.
        return Some(pool.install(|| batches.into_par_iter().map(|range| run(&roots[range])).collect()));
    }
    let batch = roots.len().div_ceil(jobs);
    Some(pool.install(|| roots.par_chunks(batch).map(run).collect()))
}

/// Split large readbacks in place across the current lane. Keep thumbnails
/// and single-core work inline. Every chunk starts at a full NEON block.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn parallel_pixels(pixels: &mut [u8], work: fn(&mut [u8])) -> bool {
    let lane = LANE.get();
    if pixels.len() < 4 * 1024 * 1024 || lane.width() < 2 { return false; }
    let Ok(pool) = lane.pool() else { return false };
    pool.install(|| pixels.par_chunks_mut(256 * 1024).for_each(work));
    true
}
