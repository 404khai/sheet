//! A browser page has one thread, so nothing is split across cores.

pub(crate) fn frames<R: Sync, T: Send>(_: &[R], _: impl Fn(&[R]) -> T + Sync) -> Option<Vec<T>> {
    None
}
