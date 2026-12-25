//! Agents and paired browsers stay connected after the window closes: the app leaves
//! `sheet mcp --background` on its address, which gives it back at the next launch.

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

/// Logins start only the installed app on the library it opens by itself.
fn at_login(on: bool) -> Result<(), String> {
    let elsewhere = ["SHEET_DATA_DIR", "SHEET_SQLITE_PATH", "SHEET_MCP_ADDR"].iter().any(|key| std::env::var_os(key).is_some());
    if cfg!(debug_assertions) || elsewhere { return Ok(()); }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    process::at_login(&exe, &home(), on).map_err(|e| e.to_string())
}

pub fn choose(app: &mut App, on: bool) {
    app.set_prefs(|p| p.background_agents = on);
    if let Err(e) = at_login(on) {
        app.show_error(format!("Sheet could not change what starts when you log in ({e})."));
    }
}

/// Runs last as the app quits. `updating` is whether this copy of Sheet is being replaced.
pub fn leave_running(app: &App, updating: bool) {
    let (Ok(_), Ok(db)) = (&app.server, &app.db) else { return };
    let Some(path) = db.database_path() else { return };
    if let Err(e) = background::save_sessions(path, &app.presence) {
        eprintln!("sheet: agents will have to reconnect ({e})");
    }
    let on = wanted(app, path);
    if let Err(e) = at_login(on) {
        eprintln!("sheet: could not change what starts at login ({e})");
    }
    if !on || updating || matches!(rune::quit_reason(), Some(QuitReason::Update | QuitReason::SessionEnd)) { return; }
    let started = std::env::current_exe().and_then(|exe| process::start(&exe, &path.with_file_name("background.log")));
    if let Err(e) = started {
        eprintln!("sheet: agents are disconnected until Sheet opens again ({e})");
    }
}
