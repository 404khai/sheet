#![forbid(unsafe_code)]

#[cfg(not(target_os = "macos"))]
fn main() -> Result<(), &'static str> {
    Err("Build the macOS updates on a Mac.")
}

#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    package::run()
}

#[cfg(all(target_os = "macos", target_arch = "aarch64", test))]
#[path = "package-macos/tests.rs"]
mod tests;

#[cfg(target_os = "macos")]
mod package {
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    use base64::{Engine, engine::general_purpose::STANDARD};
    use minisign::{PublicKey, SecretKey, SecretKeyBox};
    use rune_update::packaging::{ManifestBuildInput, TargetArtifactInput, build_and_sign_manifest, sha256_checksum};
    use rune_update::tar_zst::{PackOptions, pack_dir};
    use sheet_updates::{ARTIFACT, BUNDLE_ID, MANIFEST, PUBLIC_KEY, RELEASES, VERSION, ed25519_key};
    use zeroize::Zeroizing;

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
    pub(super) const LEGACY: &str = "Sheet_aarch64.app.tar.gz";
    const MINISIGN_ED25519_SEED: std::ops::Range<usize> = 62..94;

    pub(super) fn signing_key(encoded: &str, password: String, public: &PublicKey) -> Result<SecretKey> {
        let decoded = Zeroizing::new(STANDARD.decode(encoded.trim()).map_err(|_| "Invalid signing key encoding")?);
        let text = std::str::from_utf8(&decoded).map_err(|_| "Invalid signing key")?;
        let key = SecretKeyBox::from_string(text)?
            .into_secret_key(Some(password))
            .or_else(|_| SecretKeyBox::from_string(text)?.into_unencrypted_secret_key())
            .map_err(|_| "Check the release signing key and password")?;
        if PublicKey::from_secret_key(&key)? != *public {
            return Err("Signing key does not match the public key shipped in Sheet".into());
        }
        Ok(key)
    }

    pub(super) fn write_updates(dir: &Path, key: &SecretKey, sequence: u64) -> Result<()> {
        let url = |file| format!("{RELEASES}/download/v{VERSION}/{file}");
        let archive = dir.join(ARTIFACT);
        pack_dir(
            &dir.join("Sheet.app"),
            &archive,
            &PackOptions { root_prefix: Some("Sheet.app"), zstd_level: 6, ..Default::default() },
        )?;
        let release = ManifestBuildInput {
            app: BUNDLE_ID.into(),
            artifact: ARTIFACT.into(),
            channel: "stable".into(),
            sequence,
            version: VERSION.into(),
            rollout_percent: 100,
            required: false,
            notes: None,
            targets: vec![TargetArtifactInput {
                target_key: "darwin-aarch64".into(),
                url: url(ARTIFACT),
                size: archive.metadata()?.len(),
                checksum: sha256_checksum(&fs::read(archive)?),
                patches: Vec::new(),
            }],
        };
        let bytes = Zeroizing::new(key.to_bytes());
        let seed: &[u8; 32] = bytes.get(MINISIGN_ED25519_SEED).ok_or("Invalid Minisign Ed25519 secret")?.try_into()?;
        let public = PublicKey::from_secret_key(key)?;
        if ed25519_key(&public.to_bytes()) != Some(rune_update::trust::public_key_from_secret(seed)) {
            return Err("Invalid Ed25519 seed for Sheet".into());
        }
        let manifest = build_and_sign_manifest(&release, Some(seed))?;
        fs::write(dir.join(MANIFEST), manifest)?;

        let comment = format!("timestamp:{sequence}\tfile:{LEGACY}\tversion:{VERSION}");
        let signature = minisign::sign(Some(&public), key, fs::File::open(dir.join(LEGACY))?, Some(&comment), None)?;
        let legacy = serde_json::json!({
            "version": VERSION,
            "platforms": {
                "darwin-aarch64": {
                    "url": url(LEGACY),
                    "signature": STANDARD.encode(signature.to_string()),
                }
            }
        });
        fs::write(dir.join("latest.json"), serde_json::to_vec_pretty(&legacy)?)?;
        Ok(())
    }

    pub fn run() -> Result<()> {
        let dir = std::env::args_os().nth(1).ok_or("Expected the directory containing Sheet.app")?;
        let dir = Path::new(&dir);
        let (id, version) = rune_update::macos::bundle::read_plist_identity(&dir.join("Sheet.app"))?;
        if id != BUNDLE_ID || version != VERSION {
            return Err("Sheet.app bundle identity or version does not match this build".into());
        }
        let encoded = Zeroizing::new(std::env::var("TAURI_SIGNING_PRIVATE_KEY").map_err(|_| "Missing release signing key")?);
        let password = std::env::var("TAURI_SIGNING_PRIVATE_KEY_PASSWORD").unwrap_or_default();
        let key = signing_key(&encoded, password, &PublicKey::from_base64(PUBLIC_KEY)?)?;
        write_updates(dir, &key, SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
    }
}
