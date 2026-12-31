use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::hooks::DefaultHooks;
use rune_update::linux::{self, InstallKind, Linux, LinuxUpdateConfig};
use rune_update::platform::Platform;

use crate::Place;

pub(crate) const APP: &str = "sheet";
pub(crate) const MCP: &str = "sheet-mcp";

fn options(config: &UpdaterConfig) -> LinuxUpdateConfig {
    LinuxUpdateConfig::from_updater(config).with_package_name(APP).with_version_banner_prefix("Sheet").with_wm_class("design.sheet")
}

pub(crate) fn place(exe: &Path) -> Option<Place> {
    let absolute = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let root = match linux::detect_install(exe, &options(&crate::config(false)?))? {
        InstallKind::UnpackedInPlace { root, .. } => Some(root),
        // A terminal or editor can pass down its own APPIMAGE. Only update our own image.
        InstallKind::AppImageInPlace { .. } | InstallKind::AppImageExternal
            if absolute("APPDIR")?.join("usr/bin/sheet") == exe => None,
        _ => return None,
    };
    let cache = absolute("XDG_CACHE_HOME").or_else(|| Some(absolute("HOME")?.join(".cache")))?;
    Some(Place { root, updates: cache.join("sheet/updates") })
}

pub(crate) fn updater(exe: &Path, engine: Arc<UpdateEngine>) -> Option<Arc<dyn Platform>> {
    Some(Arc::new(Linux::with_engine(exe, options(engine.config()), engine, Arc::new(DefaultHooks))?))
}

/// Finishes an update when the updater started this process for that, and never returns then.
pub fn run_if_asked() {
    // Rune also answers `--install-linux` here, which Sheet does not offer.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--apply-update")
        && let Some(config) = crate::config(false)
    {
        linux::run_if_asked_with_config(|| None, &options(&config));
    }
}
