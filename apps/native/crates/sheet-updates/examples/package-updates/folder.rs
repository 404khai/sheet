use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use minisign::{KeyAlgorithm, KeyPair};
use sheet_updates::{BUILD, Build, FILES, ed25519_key};

use super::package::write_updates;

const APP: &str = if cfg!(windows) { "Sheet.exe" } else { "bin/sheet" };

fn build() -> &'static Build {
    BUILD.expect("a published platform")
}

/// Cargo builds the examples before it runs their tests, next to this one.
fn probe() -> PathBuf {
    let tests = std::env::current_exe().expect("test binary");
    tests.with_file_name(if cfg!(windows) { "update-probe.exe" } else { "update-probe" })
}

fn install(parent: &Path, release: &str) -> PathBuf {
    let root = parent.join("Sheet");
    fs::create_dir_all(root.join(APP).parent().expect("folder")).expect("install");
    fs::copy(probe(), root.join(APP)).expect("probe");
    fs::write(root.join("LICENSE"), release).expect("release marker");
    // Rune tells Windows releases apart by the program itself. Bytes after its end change nothing else.
    let mut app = fs::OpenOptions::new().append(true).open(root.join(APP)).expect("app");
    app.write_all(release.as_bytes()).expect("release marker");
    if cfg!(target_os = "linux") {
        fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/linux-install.json"), root.join("install.json")).expect("receipt");
    }
    fs::write(root.join(FILES), format!("{FILES}\nLICENSE\ninstall.json\n{APP}\n")).expect("file list");
    root
}

struct Fixture {
    temp: tempfile::TempDir,
    root: PathBuf,
    key: String,
}

impl Fixture {
    fn new() -> Self {
        Self::package(|release| {
            if cfg!(target_os = "linux") {
                fs::write(release.join(build().download), b"AppImage payload").expect("AppImage");
            }
        })
    }

    fn package(prepare: impl FnOnce(&Path)) -> Self {
        let temp = tempfile::tempdir().expect("temp directory");
        let root = install(&temp.path().join("installed"), "old");
        let release = temp.path().join("release");
        install(&release, "new");
        prepare(&release);
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).expect("test key");
        write_updates(build(), &release, &pair.sk, 42).expect("package");
        let key = serde_json::to_string(&ed25519_key(&pair.pk.to_bytes()).expect("public key")).expect("key");
        Self { temp, root, key }
    }

    fn update(&self) -> Output {
        self.command().output().expect("run the installed app")
    }

    fn command(&self) -> Command {
        let home = self.temp.path().join("home");
        fs::create_dir_all(&home).expect("home");
        let mut command = Command::new(self.root.join(APP));
        command
            .arg(self.temp.path().join("release"))
            .arg(&self.key)
            .current_dir(&home)
            .env("HOME", &home)
            .env("LOCALAPPDATA", &home)
            .env_remove("XDG_CACHE_HOME");
        command
    }

    /// What Rune wrote while it swapped the folders.
    fn log(&self) -> String {
        let updates = if cfg!(windows) { "home/Sheet/updates/apply.log" } else { "home/.cache/sheet/updates/apply.log" };
        fs::read_to_string(self.temp.path().join(updates)).unwrap_or_else(|error| format!("no apply.log ({error})"))
    }

    fn installed(&self) -> String {
        // The folder is briefly missing while it is swapped.
        fs::read_to_string(self.root.join("LICENSE")).unwrap_or_default()
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "downloads the pinned AppImage runtime and needs squashfs-tools and desktop-file-utils"]
fn the_appimage_installs_its_own_signed_update() {
    let fixture = Fixture::package(|release| {
        let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts");
        let folder = release.join("Sheet");
        fs::copy(probe(), release.join("sheet")).expect("app");
        fs::copy(probe(), release.join("sheet-mcp-launcher")).expect("launcher");
        assert!(Command::new(scripts.join("package-linux.sh")).arg(release).arg(&folder).status().expect("folder").success());
        assert!(Command::new(scripts.join("bundle-appimage.sh")).arg(&folder).arg(release.join(build().download))
            .status().expect("AppImage").success());
    });
    let image = fixture.temp.path().join("release").join(build().download);
    let installed = fixture.root.join(APP);
    fs::copy(&image, &installed).expect("install image");
    // Trailing bytes distinguish the running copy without changing its SquashFS payload.
    fs::OpenOptions::new().append(true).open(&installed).expect("installed").write_all(b"old").expect("marker");
    let output = fixture.command().env("APPIMAGE_EXTRACT_AND_RUN", "1").output().expect("launch AppImage");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let expected = fs::read(image).expect("new image");
    let started = Instant::now();
    while fs::read(&installed).ok().as_ref() != Some(&expected) {
        assert!(started.elapsed() < Duration::from_secs(60), "the AppImage was not replaced\n{}", fixture.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(fixture.installed(), "old", "the surrounding folder was left alone");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_signs_the_appimage_alongside_the_folder_update() {
    let fixture = Fixture::new();
    let manifest = fs::read(fixture.temp.path().join("release").join(build().manifest)).expect("manifest");
    let signed: serde_json::Value = serde_json::from_slice(&manifest).expect("JSON");
    let image = &signed["release"]["targets"]["linux-x64-appimage"];
    assert_eq!(image["url"], format!("{}/download/v{}/Sheet-linux-x64.AppImage", sheet_updates::RELEASES, sheet_updates::VERSION));
    assert_eq!(image["sha256"], rune_update::packaging::sha256_checksum(b"AppImage payload").to_hex());
    assert!(image["signature"].is_string());
    assert!(sheet_updates::download_page().ends_with("/latest/download/Sheet-linux-x64.AppImage"));
}

#[test]
fn quitting_installs_the_signed_release() {
    let fixture = Fixture::new();
    let output = fixture.update();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let started = Instant::now();
    while fixture.installed() != "new" {
        assert!(started.elapsed() < Duration::from_secs(60), "the update was not installed\n{}{}", String::from_utf8_lossy(&output.stderr), fixture.log());
        std::thread::sleep(Duration::from_millis(50));
    }
    let version = Command::new(fixture.root.join(APP)).output().expect("run the new app");
    assert_eq!(String::from_utf8_lossy(&version.stdout).trim(), sheet_updates::BANNER);
    assert!(build().owns(&fixture.root), "the next update installs too");
}

#[test]
fn a_changed_archive_is_refused() {
    let fixture = Fixture::new();
    fs::write(fixture.temp.path().join("release").join(build().archive), "not the signed archive").expect("tamper");
    assert!(!fixture.update().status.success());
    assert_eq!(fixture.installed(), "old");
}

#[test]
fn a_folder_with_other_files_is_left_alone() {
    // Beside Sheet's files, and among them in a folder of Sheet's own.
    for path in ["holiday.jpg".into(), Path::new(APP).with_file_name("holiday.jpg"), "photos/holiday.jpg".into()] {
        let fixture = Fixture::new();
        let file = fixture.root.join(path);
        fs::create_dir_all(file.parent().expect("folder")).expect("folder");
        fs::write(&file, "mine").expect("someone's file");
        let output = fixture.update();
        assert!(String::from_utf8_lossy(&output.stderr).contains("not updatable"));
        assert_eq!(fixture.installed(), "old");
        assert!(file.exists());
    }
}

#[test]
fn a_file_added_after_the_download_stops_the_install() {
    let fixture = Fixture::new();
    let file = fixture.root.join("holiday.jpg");
    let output = fixture.command().env("ADD_BEFORE_QUIT", &file).output().expect("run the installed app");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && said.contains("the update was not installed"), "{said}");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(fixture.installed(), "old");
    assert!(file.exists());
}
