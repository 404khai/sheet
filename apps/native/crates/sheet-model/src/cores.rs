//! Splits a walk over a large document between cores.

/// Threads for `items` pieces of work: one when starting more would cost more than it saves.
pub(crate) fn threads(items: usize, each: usize) -> usize {
    if cfg!(target_arch = "wasm32") || items < 2 * each {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, usize::from).min(12).min(items / each)
}

/// Runs `work` on `threads` runs of `items`, and returns what each gave, in order.
pub(crate) fn split<T: Sync, R: Send>(items: &[T], threads: usize, work: impl Fn(&[T]) -> R + Sync) -> Vec<R> {
    if threads < 2 || items.len() < 2 {
        return vec![work(items)];
    }
    let work = &work;
    std::thread::scope(|scope| {
        let running: Vec<_> = items.chunks(items.len().div_ceil(threads)).map(|run| scope.spawn(move || work(run))).collect();
        running.into_iter().map(|run| run.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}
