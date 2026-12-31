//! In-app updates: what each platform downloads, how it is verified, and when Sheet may replace itself.

#![forbid(unsafe_code)]

mod consent;
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(any(target_os = "macos", windows)), path = "linux.rs")]
mod platform;
mod transport;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::feed::StaticJsonFeed;
use rune_update::service::{QuitRequester, UpdaterService};
use rune_update::store::FileUpdateStore;
use rune_update::transport::Transport;
use rune_update::trust::{SignatureMode, TrustPolicy};

pub use consent::{AskFirst, Consent, Offer};
pub use platform::run_if_asked;
use transport::ReleaseTransport;

pub const BUNDLE_ID: &str = "design.sheet.desktop";
pub const PUBLIC_KEY: &str = "RWSK/r2755JEvaveAHJPm8K3ECoResM0oiF+iKz+sSzdJH+/7d50UAwZ";
pub const RELEASES: &str = "https://github.com/DeepanshuMishraa/sheet/releases";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// What `sheet --version` prints. The updater runs a downloaded build and compares this.
pub const BANNER: &str = concat!("Sheet ", env!("CARGO_PKG_VERSION"), " (stable)");

/// The list of a release folder's files, one path a line, that `scripts/list-files.sh` writes into it.
pub const FILES: &str = "files.txt";

/// One platform's release: its signed manifest, the archive that names, and the file people download by hand.
#[derive(Debug, PartialEq, Eq)]
pub struct Build {
    pub name: &'static str,
    /// Rune's key for the platform in the manifest.
    pub key: &'static str,
    pub manifest: &'static str,
    pub archive: &'static str,
    pub download: &'static str,
    /// Whether the update archive contains a plain folder. On macOS it is an app bundle.
    pub folder: bool,
}

pub const MACOS_ARM64: Build = Build {
    name: "macos-arm64",
    key: "darwin-aarch64",
    manifest: "sheet-macos.json",
    archive: "Sheet-macos-arm64.tar.zst",
    download: "Sheet.dmg",
    folder: false,
};
pub const MACOS_X64: Build = Build {
    name: "macos-x64",
    key: "darwin-x86_64",
    manifest: "sheet-macos-x64.json",
    archive: "Sheet-macos-x64.tar.zst",
    download: "Sheet-macos-x64.dmg",
    folder: false,
};
pub const LINUX_X64: Build = Build {
    name: "linux-x64",
    key: "linux-x64-zst",
    manifest: "sheet-linux-x64.json",
    archive: "Sheet-linux-x64.tar.zst",
    download: "Sheet-linux-x64.AppImage",
    folder: true,
};
pub const WINDOWS_X64: Build = Build {
    name: "windows-x64",
    key: "windows-x64-zst",
    manifest: "sheet-windows-x64.json",
    archive: "Sheet-windows-x64.tar.zst",
    download: "Sheet-windows-x64.zip",
    folder: true,
};
pub const BUILDS: [&Build; 4] = [&MACOS_ARM64, &MACOS_X64, &LINUX_X64, &WINDOWS_X64];

/// The release this build updates from, where one is published.
pub const BUILD: Option<&Build> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some(&MACOS_ARM64)
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    Some(&MACOS_X64)
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some(&LINUX_X64)
} else if cfg!(all(windows, target_arch = "x86_64")) {
    Some(&WINDOWS_X64)
} else {
    None
};

impl Build {
    pub fn feed(&self) -> StaticJsonFeed {
        StaticJsonFeed::new(format!("{RELEASES}/latest/download/{}", self.manifest)).with_expected_identity(BUNDLE_ID, self.archive, "stable")
    }

    /// Whether `root` holds only files its release came with, listed in its [`FILES`]. An update
    /// replaces the whole folder, so anything a person keeps there would go with it.
    pub fn owns(&self, root: &Path) -> bool {
        let Ok(list) = std::fs::read_to_string(root.join(FILES)) else { return false };
        holds_only(root, "", &list.lines().collect())
    }
}

fn holds_only(dir: &Path, prefix: &str, files: &HashSet<&str>) -> bool {
    const FILE_MANAGERS: [&str; 4] = [".DS_Store", ".directory", "desktop.ini", "Thumbs.db"];
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.into_iter().all(|entry| {
            let Ok(entry) = entry else { return false };
            // A link to a folder is listed as itself, and never followed.
            let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else { return false };
            let path = format!("{prefix}{name}");
            if kind.is_dir() {
                let inside = format!("{path}/");
                files.iter().any(|file| file.starts_with(&inside)) && holds_only(&entry.path(), &inside, files)
            } else {
                files.contains(path.as_str()) || FILE_MANAGERS.contains(&name.as_str())
            }
        })
    })
}

/// Where people get the latest release when Sheet cannot install it.
pub fn download_page() -> String {
    BUILD.map_or_else(|| format!("{RELEASES}/latest"), |build| format!("{RELEASES}/latest/download/{}", build.download))
}

pub fn ed25519_key(minisign: &[u8]) -> Option<[u8; 32]> {
    let key_id_len = 8;
    minisign.strip_prefix(b"Ed")?.get(key_id_len..)?.try_into().ok()
}

pub fn config(automatic: bool) -> Option<UpdaterConfig> {
    let minisign = STANDARD.decode(PUBLIC_KEY).ok()?;
    let public_key = ed25519_key(&minisign)?;
    let mut config = UpdaterConfig::new("Sheet", VERSION);
    config.bundle_id = BUNDLE_ID.into();
    config.gui_exe_names = vec![platform::APP.into()];
    config.excluded_sibling_binaries = vec![platform::MCP.into()];
    config.auto_check = automatic;
    // Only a download the person asked for is ever staged, so quitting may finish it.
    config.install_on_quit = true;
    // Rune schedules the first check on the updater worker as soon as it starts.
    config.initial_delay = Duration::ZERO;
    config.manifest_timeout = Some(Duration::from_secs(12));
    config.trust = TrustPolicy {
        ed25519_public_keys: vec![public_key],
        signature_mode: SignatureMode::Required,
        enforce_monotonic_sequence: true,
        ..Default::default()
    };
    Some(config)
}

/// Where Sheet is installed and keeps its downloads.
struct Place {
    /// Only folder installs need the files.txt ownership check.
    root: Option<PathBuf>,
    updates: PathBuf,
}

/// One installed Sheet and where its updates come from.
pub struct Installed {
    exe: PathBuf,
    build: &'static Build,
    root: Option<PathBuf>,
    engine: Arc<UpdateEngine>,
}

impl Installed {
    /// The Sheet that `exe` runs from, or none where Sheet cannot replace itself.
    pub fn find(exe: PathBuf, mut config: UpdaterConfig, transport: Arc<dyn Transport>) -> Option<Self> {
        let build = BUILD?;
        let Place { root, updates: dir } = platform::place(&exe)?;
        if root.as_ref().is_some_and(|root| !build.owns(root)) {
            return None;
        }
        config.updates_dir = Some(dir.clone());
        let store = Arc::new(FileUpdateStore::new(dir.join("updater-store.json")));
        let engine = Arc::new(UpdateEngine::new(config, Arc::new(build.feed()), transport, store));
        Some(Self { exe, build, root, engine })
    }

    /// The updater, which downloads only what `consent` covers.
    pub fn updater(self, consent: Consent) -> Option<AskFirst> {
        let Self { exe, build, root, engine } = self;
        let updater = AskFirst::new(platform::updater(&exe, engine)?, consent);
        Some(match root {
            // Someone may put a file in the folder at any time while Sheet runs.
            Some(root) => updater.only_if(move || build.owns(&root)),
            None => updater,
        })
    }
}

/// Starts the updater: `automatic` checks at launch and every ten minutes. A release
/// it finds waits in [`Consent`] until accepted.
pub fn start(automatic: bool, quit: QuitRequester, wake: impl Fn() + Send + Sync + 'static) -> Option<(UpdaterService, Consent)> {
    if cfg!(debug_assertions) || std::env::var_os("RUNE_DIRS_ROOT").is_some() {
        return None;
    }
    let config = config(automatic)?;
    let installed = Installed::find(std::env::current_exe().ok()?, config.clone(), Arc::new(ReleaseTransport::new()))?;
    let store = installed.engine.store().clone();
    let consent = Consent::default();
    let gate = consent.clone();
    let service = UpdaterService::start(
        &config,
        Box::new(move || Some(Arc::new(installed.updater(gate)?))),
        Some(store),
        None,
        Some(quit),
        Some(Arc::new(wake)),
    );
    Some((service, consent))
}

#[cfg(test)]
mod tests;
