use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune_update::engine::UpdateEngine;
use rune_update::platform::Platform;
use rune_update::windows::{self, WindowsOptions, WindowsPlatform};

use crate::Build;

pub(crate) const APP: &str = "Sheet.exe";
pub(crate) const MCP: &str = "sheet-mcp.exe";

pub(crate) fn updates_dir(exe: &Path, build: &Build) -> Option<PathBuf> {
    let root = exe.parent()?;
    if !build.owns(root) {
        return None;
    }
    let data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|path| path.is_absolute())?;
    // Rune keeps this outside the folder it replaces, even when Sheet runs from here.
    Some(windows::default_updates_dir(root, Some(&data.join("Sheet").join("updates"))))
}

pub(crate) fn updater(exe: &Path, engine: Arc<UpdateEngine>) -> Option<Arc<dyn Platform>> {
    // Sheet has no Authenticode certificate. The signed manifest vouches for the archive.
    let options = WindowsOptions { external_installer_url: Some(crate::download_page()), ..Default::default() };
    let updater: Arc<dyn Platform> = WindowsPlatform::with_engine(exe, engine, None, options)?;
    Some(updater)
}

/// Finishes an update when the updater started this process for that, and never returns then.
pub fn run_if_asked() {
    windows::run_if_asked(|| None);
}
