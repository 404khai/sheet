use std::path::Path;
use std::sync::Arc;

use rune_update::engine::UpdateEngine;
use rune_update::hooks::DefaultHooks;
use rune_update::macos::{self, MacPlatform, MacUpdateConfig};
use rune_update::platform::Platform;

use crate::{BUNDLE_ID, Place};

pub(crate) const APP: &str = "Sheet";
pub(crate) const MCP: &str = "sheet-mcp";

pub(crate) fn place(exe: &Path) -> Option<Place> {
    macos::bundle_root_from_exe(exe)?;
    Some(Place { root: None, updates: macos::receipt::default_updates_dir(BUNDLE_ID) })
}

pub(crate) fn updater(exe: &Path, engine: Arc<UpdateEngine>) -> Option<Arc<dyn Platform>> {
    let config = engine.config().clone();
    Some(Arc::new(MacPlatform::with_engine(exe, config, MacUpdateConfig::default(), engine, Arc::new(DefaultHooks))?))
}

/// Finishes an update when the updater started this process for that, and never returns then.
pub fn run_if_asked() {
    macos::run_if_asked(|| None);
}
