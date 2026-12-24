use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD};
use minisign::{KeyAlgorithm, KeyPair, PublicKey};
use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::hooks::DefaultHooks;
use rune_update::machine::Target;
use rune_update::macos::{MacPlatform, MacUpdateConfig, bundle_info};
use rune_update::platform::Platform;
use rune_update::store::MemoryUpdateStore;
use rune_update::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use sheet_updates::{BUNDLE_ID, MACOS_ARM64, PUBLIC_KEY, RELEASES, VERSION};

use super::package::{LEGACY, signing_key, write_updates};

const MANIFEST: &str = MACOS_ARM64.manifest;
const ARTIFACT: &str = MACOS_ARM64.archive;

struct Release(PathBuf);

impl Transport for Release {
    fn get(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let file = if request.url == format!("{RELEASES}/latest/download/{MANIFEST}") {
            MANIFEST
        } else {
            assert_eq!(request.url, format!("{RELEASES}/download/v{VERSION}/{ARTIFACT}"));
            ARTIFACT
        };
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: Box::new(fs::File::open(self.0.join(file)).expect("release asset")),
        })
    }
}

fn bundle(root: &Path, version: &str) -> PathBuf {
    let app = root.join("Sheet.app");
    let bin = app.join("Contents/MacOS");
    fs::create_dir_all(&bin).expect("bundle");
    fs::copy("/usr/bin/true", bin.join("Sheet")).expect("test executable");
    fs::write(
        app.join("Contents/Info.plist"),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleExecutable</key><string>Sheet</string>
</dict></plist>"#
        ),
    )
    .expect("plist");
    assert!(Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).status().expect("codesign").success());
    app
}

#[test]
fn signs_for_both_clients_and_replaces_only_the_verified_bundle() {
    let temp = tempfile::tempdir().expect("temp directory");
    let dir = temp.path();
    let old = bundle(&dir.join("Applications"), "0.0.1");
    bundle(dir, VERSION);
    fs::write(dir.join(LEGACY), b"legacy update").expect("legacy asset");
    let pair = KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, Some(String::new())).expect("test key");
    let encoded = STANDARD.encode(pair.sk.to_box(None).expect("box").to_bytes());
    let production = PublicKey::from_base64(PUBLIC_KEY).expect("Sheet key");
    assert!(signing_key(&encoded, String::new(), &production).is_err());
    let key = signing_key(&encoded, String::new(), &pair.pk).expect("load test key");
    write_updates(&MACOS_ARM64, dir, &key, 42).expect("package");

    let legacy: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("latest.json")).expect("manifest")).expect("JSON");
    let target = &legacy["platforms"]["darwin-aarch64"];
    assert_eq!(target["url"], format!("{RELEASES}/download/v{VERSION}/{LEGACY}"));
    let sig = STANDARD.decode(target["signature"].as_str().expect("signature")).expect("base64");
    let sig = minisign_verify::Signature::decode(std::str::from_utf8(&sig).expect("signature text")).expect("signature");
    let public = minisign_verify::PublicKey::from_base64(&pair.pk.to_base64()).expect("public key");
    public.verify(b"legacy update", &sig, true).expect("Tauri verification");
    assert!(sig.trusted_comment().ends_with(&format!("\tversion:{VERSION}")));

    let mut cfg = UpdaterConfig::new("Sheet", "0.0.1").with_updates_dir(dir.join("updates"));
    cfg.bundle_id = BUNDLE_ID.into();
    cfg.prewarm = false;
    cfg.trust.ed25519_public_keys = vec![sheet_updates::ed25519_key(&pair.pk.to_bytes()).expect("public key")];
    cfg.trust.enforce_monotonic_sequence = true;
    let engine = Arc::new(UpdateEngine::new(
        cfg.clone(),
        Arc::new(MACOS_ARM64.feed()),
        Arc::new(Release(dir.into())),
        Arc::new(MemoryUpdateStore::default()),
    ));
    let platform = MacPlatform::with_engine(
        &old.join("Contents/MacOS/Sheet"),
        cfg,
        MacUpdateConfig::default(),
        engine,
        Arc::new(DefaultHooks),
    )
    .expect("installed bundle");
    let manifest = dir.join(MANIFEST);
    let signed = fs::read_to_string(&manifest).expect("native manifest");
    let mut tampered: serde_json::Value = serde_json::from_str(&signed).expect("manifest JSON");
    tampered["sequence"] = 43.into();
    fs::write(&manifest, tampered.to_string()).expect("tamper with sequence");
    assert!(platform.check().is_err());
    fs::write(&manifest, signed).expect("restore manifest");
    assert_eq!(platform.check().expect("check"), Some(Target::Restart(VERSION.into())));
    let archive = dir.join(ARTIFACT);
    let payload = fs::read(&archive).expect("archive");
    fs::write(&archive, b"not the signed payload").expect("truncate archive");
    assert!(platform.stage(&|_, _, _| {}).is_err());
    assert!(!platform.has_staged());
    assert_eq!(bundle_info(&old).expect("unchanged bundle").version, "0.0.1");
    fs::write(&archive, payload).expect("restore archive");
    platform.stage(&|_, _, _| {}).expect("verify and stage");
    assert!(platform.build_handoff_args(true, 1).expect("restart").relaunch);
    assert!(!platform.build_handoff_args(false, 1).expect("on quit").relaunch);
    platform.apply_sync().expect("swap temporary bundles");
    assert_eq!(bundle_info(&old).expect("updated bundle").version, VERSION);
}
