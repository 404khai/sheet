#![cfg(target_os = "macos")]
#![forbid(unsafe_code)]

mod consent;
mod transport;

use std::sync::Arc;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::feed::StaticJsonFeed;
use rune_update::hooks::DefaultHooks;
use rune_update::macos::{self, MacPlatform, MacUpdateConfig};
use rune_update::service::{QuitRequester, UpdaterService};
use rune_update::store::FileUpdateStore;
use rune_update::trust::{SignatureMode, TrustPolicy};

pub use consent::{AskFirst, Consent, Offer};
use transport::ReleaseTransport;

pub const BUNDLE_ID: &str = "design.sheet.desktop";
pub const PUBLIC_KEY: &str = "RWSK/r2755JEvaveAHJPm8K3ECoResM0oiF+iKz+sSzdJH+/7d50UAwZ";
pub const RELEASES: &str = "https://github.com/DeepanshuMishraa/sheet/releases";
pub const MANIFEST: &str = "sheet-macos.json";
pub const ARTIFACT: &str = "Sheet-macos-arm64.tar.zst";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn ed25519_key(minisign: &[u8]) -> Option<[u8; 32]> {
    let key_id_len = 8;
    minisign.strip_prefix(b"Ed")?.get(key_id_len..)?.try_into().ok()
}

pub fn feed() -> StaticJsonFeed {
    StaticJsonFeed::new(format!("{RELEASES}/latest/download/{MANIFEST}")).with_expected_identity(BUNDLE_ID, ARTIFACT, "stable")
}

fn config(automatic: bool) -> Option<UpdaterConfig> {
    let minisign = STANDARD.decode(PUBLIC_KEY).ok()?;
    let public_key = ed25519_key(&minisign)?;
    let mut config = UpdaterConfig::new("Sheet", VERSION);
    config.bundle_id = BUNDLE_ID.into();
    config.gui_exe_names = vec!["Sheet".into()];
    config.excluded_sibling_binaries = vec!["sheet-mcp".into()];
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

/// Starts the updater: `automatic` checks at launch and every ten minutes. A release
/// it finds waits in [`Consent`] until accepted.
pub fn start(automatic: bool, quit: QuitRequester, wake: impl Fn() + Send + Sync + 'static) -> Option<(UpdaterService, Consent)> {
    if cfg!(debug_assertions) || !cfg!(target_arch = "aarch64") || std::env::var_os("RUNE_DIRS_ROOT").is_some() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    macos::bundle_root_from_exe(&exe)?;
    let config = config(automatic)?;
    let dir = macos::receipt::default_updates_dir(BUNDLE_ID);
    let store = Arc::new(FileUpdateStore::new(dir.join("updater-store.json")));
    let engine = Arc::new(UpdateEngine::new(config.clone(), Arc::new(feed()), Arc::new(ReleaseTransport::new()), store.clone()));
    let consent = Consent::default();
    let gate = consent.clone();
    let service = UpdaterService::start(
        &config,
        Box::new(move || {
            let platform = MacPlatform::with_engine(
                &exe,
                engine.config().clone(),
                MacUpdateConfig::default(),
                engine,
                Arc::new(DefaultHooks),
            )?;
            Some(Arc::new(AskFirst::new(Arc::new(platform), gate)))
        }),
        Some(store),
        None,
        Some(quit),
        Some(Arc::new(wake)),
    );
    Some((service, consent))
}

#[cfg(test)]
mod tests;
