//! Exercise the same database selection as a client starting the installed command.
use std::process::Command;

#[test]
fn stdio_only_creates_a_library_on_an_unconfigured_launch() {
    let dir = tempfile::tempdir().expect("home");
    let default = dir.path().join("profile").join("sheet.db");
    let mut launch = Command::new(env!("CARGO_BIN_EXE_sheet-mcp"));
    launch.arg("--stdio").env("SHEET_DATA_DIR", default.parent().expect("profile")).env_remove("SHEET_SQLITE_PATH");
    let first = launch.output().expect("first launch");
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    assert!(default.is_file());

    let other = dir.path().join("other");
    launch.arg(format!("--database={}", default.display()))
        .env("SHEET_DATA_DIR", &other)
        .env("SHEET_SQLITE_PATH", dir.path().join("override.db"));
    let pinned = launch.output().expect("configured launch");
    assert!(pinned.status.success(), "{}", String::from_utf8_lossy(&pinned.stderr));
    assert!(!other.exists() && !dir.path().join("override.db").exists());

    std::fs::rename(&default, dir.path().join("moved.db")).expect("move library");
    let missing = launch.output().expect("stale configuration");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("repair"));
    assert!(!default.exists() && !other.exists() && !dir.path().join("override.db").exists());
}
