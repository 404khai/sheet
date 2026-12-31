//! Keeping agents and paired browsers connected while Sheet's window is closed: starting
//! `sheet mcp --background` when the app quits, and again when the person logs in.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ARGS: [&str; 2] = ["mcp", "--background"];
const LABEL: &str = "design.sheet.desktop.background";

/// Starts the server on its own, so it outlives the app. What it reports goes to `log`.
pub fn start(exe: &Path, log: &Path) -> io::Result<()> {
    let mut command = Command::new(crate::appimage(exe).as_deref().unwrap_or(exe));
    command.args(ARGS).stdin(Stdio::null()).stdout(Stdio::null()).stderr(std::fs::File::create(log)?);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x8;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
        std::os::windows::process::CommandExt::creation_flags(&mut command, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    command.spawn().map(drop)
}

/// Whether `exe` will still be there at the next login. macOS runs a quarantined app from a
/// random folder, and a disk image goes away when it is ejected.
pub(crate) fn stays(exe: &Path) -> bool {
    !cfg!(target_os = "macos") || !(exe.starts_with("/Volumes") || exe.components().any(|c| c.as_os_str() == "AppTranslocation"))
}

/// Starts the server at login from now on, or no longer does.
pub fn at_login(exe: &Path, home: &Path, on: bool) -> io::Result<()> {
    if cfg!(windows) {
        return registry(exe, on);
    }
    at_login_file(exe, &login_path(home), on)
}

fn at_login_file(exe: &Path, path: &Path, on: bool) -> io::Result<()> {
    if !on {
        return login_file(path, "", false);
    }
    if !stays(exe) {
        return Ok(());
    }
    login_file(path, &login_text(crate::appimage(exe).as_deref().unwrap_or(exe))?, true)
}

fn login_path(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        return home.join("Library/LaunchAgents").join(format!("{LABEL}.plist"));
    }
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"))
        .join("autostart").join(format!("{LABEL}.desktop"))
}

fn login_text(exe: &Path) -> io::Result<String> {
    let exe = exe.to_str().filter(|p| !p.contains(char::is_control))
        .ok_or_else(|| io::Error::other("Sheet's folder has a name that login items cannot use"))?;
    Ok(if cfg!(target_os = "macos") { launch_agent(exe) } else { autostart(exe) })
}

fn launch_agent(exe: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let args: String = std::iter::once(exe.as_str()).chain(ARGS).map(|a| format!("    <string>{a}</string>\n")).collect();
    format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{args}  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#)
}

fn autostart(exe: &str) -> String {
    // Exec is unescaped twice: once as a string value, then as a quoted argument.
    let mut quoted = String::new();
    for c in exe.chars() {
        match c {
            '"' | '`' | '$' => { quoted.push_str("\\\\"); quoted.push(c); }
            '\\' => quoted.push_str(r"\\\\"),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    format!("[Desktop Entry]\nType=Application\nName=Sheet background connection\nExec=\"{quoted}\" {}\nNoDisplay=true\nTerminal=false\n", ARGS.join(" "))
}

fn login_file(path: &Path, text: &str, on: bool) -> io::Result<()> {
    if on {
        if std::fs::read_to_string(path).is_ok_and(|current| current == text) {
            return Ok(());
        }
        return crate::write_atomic(path, text);
    }
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn reg_command(args: &[&str]) -> io::Result<std::process::ExitStatus> {
    let mut command = Command::new("reg");
    command.args(args);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()
}

fn registry(exe: &Path, on: bool) -> io::Result<()> {
    const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    if on {
        let run = format!("\"{}\" {}", exe.display(), ARGS.join(" "));
        let status = reg_command(&["add", RUN, "/v", LABEL, "/t", "REG_SZ", "/d", &run, "/f"])?;
        if !status.success() {
            return Err(io::Error::other("Windows refused the change"));
        }
        return Ok(());
    }
    let status = reg_command(&["delete", RUN, "/v", LABEL, "/f"])?;
    if !status.success() {
        // Deleting an absent value fails too; report an error only if it is still there.
        if reg_command(&["query", RUN, "/v", LABEL])?.success() {
            return Err(io::Error::other("Windows refused the change"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_entries_quote_the_app_path() {
        assert!(launch_agent("/Apps/A & B/Sheet").contains("<string>/Apps/A &amp; B/Sheet</string>\n    <string>mcp</string>\n    <string>--background</string>"));
        assert!(autostart("/opt/my apps/sheet").contains("Exec=\"/opt/my apps/sheet\" mcp --background\n"));
        assert!(autostart("/opt/100%/$a").contains(r#"Exec="/opt/100%%/\\$a" mcp"#));
    }

    #[test]
    fn a_login_file_follows_the_setting_and_a_moved_app() {
        let dir = tempfile::tempdir().expect("home");
        let path = dir.path().join("autostart/sheet.desktop");
        login_file(&path, "", false).expect("nothing to remove");
        for exe in ["/old/sheet", "/new/sheet"] {
            login_file(&path, &autostart(exe), true).expect("written");
            assert!(std::fs::read_to_string(&path).expect("entry").contains(exe));
        }
        login_file(&path, "", false).expect("removed");
        assert!(!path.exists());
    }

    #[cfg(not(windows))]
    #[test]
    fn disabling_login_entry_does_not_require_a_valid_executable_path() {
        let dir = tempfile::tempdir().expect("home");
        let path = dir.path().join("autostart/sheet.desktop");
        login_file(&path, "entry", true).expect("written");
        at_login_file(Path::new("/bad\npath/sheet"), &path, false).expect("removed");
        assert!(!path.exists());
    }
}
