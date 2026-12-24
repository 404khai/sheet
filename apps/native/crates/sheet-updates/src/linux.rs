use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::hooks::DefaultHooks;
use rune_update::linux::{self, InstallKind, Linux, LinuxUpdateConfig};
use rune_update::platform::Platform;

use crate::Build;

pub(crate) const APP: &str = "sheet";
pub(crate) const MCP: &str = "sheet-mcp";

fn options(config: &UpdaterConfig) -> LinuxUpdateConfig {
    LinuxUpdateConfig::from_updater(config).with_package_name(APP).with_version_banner_prefix("Sheet").with_wm_class("design.sheet")
}

pub(crate) fn updates_dir(exe: &Path, build: &Build) -> Option<PathBuf> {
    // The release archive's folder, in a place this person can write to. Distribution packages,
    // Flatpak and Nix update Sheet themselves.
    let InstallKind::UnpackedInPlace { root, .. } = linux::detect_install(exe, &options(&crate::config(false)?))? else { return None };
    if !build.owns(&root) {
        return None;
    }
    let absolute = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    Some(absolute("XDG_CACHE_HOME").or_else(|| Some(absolute("HOME")?.join(".cache")))?.join("sheet/updates"))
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
