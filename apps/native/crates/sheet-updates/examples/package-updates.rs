#![forbid(unsafe_code)]

//! Packs one platform's build into the archive in-app updates download, and signs its manifest.
//!
//! `package-updates <build> <directory>`, where the directory holds `Sheet.app` or the `Sheet` folder.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    package::run()
}

#[cfg(all(target_os = "macos", target_arch = "aarch64", test))]
#[path = "package-updates/macos.rs"]
mod tests;

#[cfg(all(any(windows, target_os = "linux"), target_arch = "x86_64", test))]
#[path = "package-updates/folder.rs"]
mod tests;

mod package {
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    use base64::{Engine, engine::general_purpose::STANDARD};
    use minisign::{PublicKey, SecretKey, SecretKeyBox};
    use rune_update::packaging::{ManifestBuildInput, TargetArtifactInput, build_and_sign_manifest, sha256_checksum};
    use rune_update::tar_zst::{PackOptions, pack_dir};
    use sheet_updates::{BANNER, BUILDS, BUNDLE_ID, Build, LINUX_X64, MACOS_ARM64, PUBLIC_KEY, RELEASES, VERSION, ed25519_key};
    use zeroize::Zeroizing;

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
    pub(super) const LEGACY: &str = "Sheet_aarch64.app.tar.gz";
    const KEY: &str = "TAURI_SIGNING_PRIVATE_KEY";
    const KEY_PASSWORD: &str = "TAURI_SIGNING_PRIVATE_KEY_PASSWORD";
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

    pub(super) fn write_updates(build: &Build, dir: &Path, key: &SecretKey, sequence: u64) -> Result<()> {
        let url = |file: &str| format!("{RELEASES}/download/v{VERSION}/{file}");
        let archive = dir.join(build.archive);
        // Rune wants the bundle itself on macOS, and what is inside the folder elsewhere.
        let root_prefix = (!build.folder).then_some("Sheet.app");
        pack_dir(&dir.join(root_prefix.unwrap_or("Sheet")), &archive, &PackOptions { root_prefix, zstd_level: 6, ..Default::default() })?;
        let target = |key: &str, file: &str| -> Result<TargetArtifactInput> {
            let bytes = fs::read(dir.join(file))?;
            Ok(TargetArtifactInput {
                target_key: key.into(),
                url: url(file),
                size: bytes.len() as u64,
                checksum: sha256_checksum(&bytes),
                patches: Vec::new(),
            })
        };
        // Existing folder installs pin the manifest identity to the archive name.
        // Rune selects the signed payload by install kind, so both can share the feed.
        let mut targets = vec![target(build.key, build.archive)?];
        if *build == LINUX_X64 {
            targets.push(target("linux-x64-appimage", build.download)?);
        }
        let release = ManifestBuildInput {
            app: BUNDLE_ID.into(),
            artifact: build.archive.into(),
            channel: "stable".into(),
            sequence,
            version: VERSION.into(),
            rollout_percent: 100,
            required: false,
            notes: None,
            targets,
        };
        let bytes = Zeroizing::new(key.to_bytes());
        let seed: &[u8; 32] = bytes.get(MINISIGN_ED25519_SEED).ok_or("Invalid Minisign Ed25519 secret")?.try_into()?;
        let public = PublicKey::from_secret_key(key)?;
        if ed25519_key(&public.to_bytes()) != Some(rune_update::trust::public_key_from_secret(seed)) {
            return Err("Invalid Ed25519 seed for Sheet".into());
        }
        let manifest = build_and_sign_manifest(&release, Some(seed))?;
        fs::write(dir.join(build.manifest), manifest)?;
        if *build != MACOS_ARM64 {
            return Ok(());
        }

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

    /// Refuses a build the updater would refuse later, on people's computers.
    fn check(build: &Build, dir: &Path) -> Result<()> {
        if !build.folder {
            #[cfg(target_os = "macos")]
            {
                let (id, version) = rune_update::macos::bundle::read_plist_identity(&dir.join("Sheet.app"))?;
                if id != BUNDLE_ID || version != VERSION {
                    return Err("Sheet.app bundle identity or version does not match this build".into());
                }
                return Ok(());
            }
            #[cfg(not(target_os = "macos"))]
            return Err("Build the macOS updates on a Mac".into());
        }
        let root = dir.join("Sheet");
        if !build.owns(&root) {
            return Err("The Sheet folder does not match its files.txt. Run scripts/list-files.sh after adding files to it".into());
        }
        let app = root.join(if cfg!(windows) { "Sheet.exe" } else { "bin/sheet" });
        // The app has no business with the key this process signs with.
        let output = std::process::Command::new(app)
            .arg("--version")
            .env_remove(KEY)
            .env_remove(KEY_PASSWORD)
            .output()?;
        if String::from_utf8_lossy(&output.stdout).trim() != BANNER {
            return Err("The packaged app's version does not match this build".into());
        }
        Ok(())
    }

    pub fn run() -> Result<()> {
        let mut args = std::env::args().skip(1);
        let name = args.next().unwrap_or_default();
        let build = BUILDS.into_iter().find(|build| build.name == name).ok_or("Expected a build, such as linux-x64")?;
        let dir = args.next().ok_or("Expected the directory containing the packaged app")?;
        let dir = Path::new(&dir);
        check(build, dir)?;
        let encoded = Zeroizing::new(std::env::var(KEY).map_err(|_| "Missing release signing key")?);
        let password = std::env::var(KEY_PASSWORD).unwrap_or_default();
        let key = signing_key(&encoded, password, &PublicKey::from_base64(PUBLIC_KEY)?)?;
        write_updates(build, dir, &key, SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
    }
}
