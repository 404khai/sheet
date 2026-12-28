use std::cell::Cell;
use std::io;
use std::sync::OnceLock;

use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};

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
        let available = std::thread::available_parallelism().map_or(1, usize::from);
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
    Lane::Background.pool().map_or(1, ThreadPool::current_num_threads)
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

/// Runs `work` on each of `items` across this thread's cores, keeping their order.
pub fn each<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    match LANE.get().pool() {
        Ok(pool) if items.len() > 1 => pool.install(|| items.par_iter().map(&work).collect()),
        _ => items.iter().map(work).collect(),
    }
}

pub(crate) fn frames<R: Sync, T: Send>(
    roots: &[R],
    work: impl Fn(&[R]) -> T + Sync,
) -> Option<Vec<T>> {
    let pool = LANE.get().pool().ok()?;
    let width = pool.current_num_threads();
    if width < 2 || roots.len() < 2 {
        return None;
    }
    let batch = roots.len().div_ceil(width * 4);
    let run = &work;
    Some(pool.install(|| roots.par_chunks(batch).map(run).collect()))
}
