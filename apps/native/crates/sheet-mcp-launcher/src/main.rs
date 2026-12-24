//! Packaged as `sheet-mcp` next to the app binary (`Sheet.app/Contents/MacOS/Sheet`, or
//! `sheet` in the Linux folder). It replaces itself with `<app> mcp <args…>`, so agents that
//! start `sheet-mcp --stdio` talk to the same engine the app ships instead of a second copy of
//! it, and nothing is left running when the client stops the process.

#![forbid(unsafe_code)]

use std::path::PathBuf;

/// The app binary beside this one.
fn app() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| format!("could not find this program's own path ({e})"))?;
    let dir = me.parent().ok_or("this program has no folder")?;
    ["Sheet", "sheet", "Sheet.exe", "sheet.exe"]
        .iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("no Sheet app binary next to {}; reinstall Sheet, or run `sheet mcp` from the app folder", me.display()))
}

fn main() {
    let app = match app() {
        Ok(app) => app,
        Err(e) => {
            eprintln!("[sheet-mcp] {e}");
            std::process::exit(1);
        }
    };
    let mut cmd = std::process::Command::new(&app);
    cmd.arg("mcp").args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // An update closes other running copies of Sheet, but leaves any named `sheet-mcp` alone.
        let e = cmd.arg0("sheet-mcp").exec();
        eprintln!("[sheet-mcp] could not start {} ({e})", app.display());
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    match cmd.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("[sheet-mcp] could not start {} ({e})", app.display());
            std::process::exit(1);
        }
    }
}
