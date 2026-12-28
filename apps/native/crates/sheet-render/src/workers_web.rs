//! A browser page has one thread, so nothing is split across cores.

pub(crate) fn can_split_frames() -> bool { false }

pub(crate) fn layout_frames<T: Send>(_: &sheet_model::Document, _: &[String], _: impl Fn(&[String]) -> T + Sync) -> Option<Vec<T>> {
    None
}

pub(crate) fn record_frames<T: Send>(_: &sheet_layout::Layout, _: &[usize], _: impl Fn(&[usize]) -> T + Sync) -> Option<Vec<T>> {
    None
}

pub fn each<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    items.iter().map(work).collect()
}

pub fn background_thread() {}

pub fn interactive_thread() {}

pub fn background<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    work()
}

/// Runs once the handler that asked has returned, so a page can say it is busy first.
pub fn spawn_background(work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    wasm_bindgen_futures::spawn_local(async move { work() });
    Ok(())
}
