//! Agents and paired browsers stay connected after the window closes: the app leaves
//! `sheet mcp --background` on its address, which gives it back at the next launch.

use std::net::ToSocketAddrs;
use std::path::Path;

use rune::QuitReason;
use sheet_server::{background, web::Web};
use sheet_setup::{Agent, Configuration, background as process};

use crate::App;
use crate::settings::{home, mcp_url};

/// Someone who uses neither agents nor the web version is left with nothing running.
fn wanted(app: &App, path: &Path) -> bool {
    app.prefs.background_agents && (background::used(path)
        || app.db.as_ref().is_ok_and(Web::needed)
        || mcp_url(&app.server).is_some_and(|url| Agent::ALL.into_iter().any(|agent| {
            matches!(sheet_setup::configuration(agent, &url, &home()), Configuration::Current | Configuration::NeedsUpdate)
        })))
}

fn ephemeral_addr() -> bool {
    std::env::var("SHEET_MCP_ADDR").ok()
        .and_then(|addr| addr.to_socket_addrs().ok())
        .is_some_and(|mut addrs| addrs.any(|addr| addr.port() == 0))
}

/// Logins start only the installed app on the library it opens by itself.
/// Disabling still removes an earlier login entry when only `SHEET_MCP_ADDR` is overridden,
/// because this session is still editing the default library.
fn at_login(on: bool) -> Result<(), String> {
    let custom_library = ["SHEET_DATA_DIR", "SHEET_SQLITE_PATH"].iter().any(|key| std::env::var_os(key).is_some());
    let custom_addr = std::env::var_os("SHEET_MCP_ADDR").is_some();
    if cfg!(debug_assertions) || custom_library || (on && custom_addr) { return Ok(()); }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    process::at_login(&exe, &home(), on).map_err(|e| e.to_string())
}

pub fn choose(app: &mut App, on: bool) {
    app.set_prefs(|p| p.background_agents = on);
    if !on && app.server.is_err()
        && let Ok(db) = &app.db
        && let Some(path) = db.database_path()
    {
        let addr = std::env::var("SHEET_MCP_ADDR").unwrap_or_else(|_| sheet_server::DEFAULT_ADDR.into());
        let _ = background::stop_existing(&addr, path);
    }
    if let Err(e) = at_login(on) {
        app.show_error(format!("Sheet could not change what starts when you log in ({e})."));
    }
}

/// Runs last as the app quits. `updating` is whether this copy of Sheet is being replaced.
pub fn leave_running(app: &App, updating: bool) {
    let (Ok(_), Ok(db)) = (&app.server, &app.db) else { return };
    let Some(path) = db.database_path() else { return };
    if let Err(e) = background::shutdown_and_save(path, &app.presence) {
        eprintln!("sheet: agents will have to reconnect ({e})");
    }
    let on = wanted(app, path);
    if let Err(e) = at_login(on) {
        eprintln!("sheet: could not change what starts at login ({e})");
    }
    if !on || updating || ephemeral_addr() || matches!(rune::quit_reason(), Some(QuitReason::Update | QuitReason::SessionEnd)) { return; }
    let started = std::env::current_exe().and_then(|exe| process::start(&exe, &path.with_file_name("background.log")));
    if let Err(e) = started {
        eprintln!("sheet: agents are disconnected until Sheet opens again ({e})");
    }
}
