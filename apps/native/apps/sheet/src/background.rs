//! Agents and paired browsers stay connected after the window closes: the app leaves
//! `sheet mcp --background` on its address, which gives it back at the next launch.

use std::net::ToSocketAddrs;
use std::path::Path;

use rune::QuitReason;
use sheet_server::{MCP_SERVER_NAME, background, web::Web};
use sheet_setup::{Agent, Configuration, background as process};

use crate::App;
use crate::settings::{AgentTransport, home};

/// Someone who uses neither agents nor the web version is left with nothing running.
fn wanted(app: &App, path: &Path) -> bool {
    app.prefs.background_agents && (background::used(path)
        || app.db.as_ref().is_ok_and(Web::needed)
        || AgentTransport::Http.endpoint(&app.server, &app.db).is_some_and(|http| configured_for_http(&http, &home())))
}

// The picker is a setup preference. There may still be HTTP clients among stdio clients.
fn configured_for_http(http: &sheet_setup::Endpoint, home: &Path) -> bool {
    Agent::ALL.into_iter().any(|agent| {
        matches!(sheet_setup::configuration(MCP_SERVER_NAME, agent, http, home), Configuration::Current | Configuration::NeedsUpdate)
    })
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
    if cfg!(any(test, debug_assertions)) || custom_library || (on && custom_addr) { return Ok(()); }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_switch_is_visible_by_default_and_remembers_the_choice_for_a_used_library() {
        let dir = tempfile::tempdir().expect("library");
        let path = dir.path().join("sheet.db");
        std::fs::write(dir.path().join("mcp-sessions.json"), "[]").expect("previous HTTP use");
        let mut app = App::init_at(path.clone(), true);
        assert!(wanted(&app, &path));
        let addr = sheet_server::spawn("127.0.0.1:0", path.clone(), app.presence.clone()).expect("app server");
        app.server = Ok(addr);
        app.open_settings();
        let mut rt = rune::Runtime::new(app, crate::view, (640., 413.), rune::Env::default());
        rt.frame(0.);
        rt.click("settings/nav/Agents");
        let toggle = rt.find_by_role("switch", "Allow Sheet MCP to run in the background").expect("background switch");
        assert_eq!(toggle.visible, toggle.rect);
        for enabled in [false, true] {
            rt.click("settings/agents/background");
            assert_eq!(wanted(&rt.state, &path), enabled);
            assert_eq!(crate::Startup::new(path.clone()).prefs.background_agents, enabled);
            assert!(ureq::get(&format!("http://{addr}/ready")).call().is_ok());
        }
        background::shutdown_and_save(&path, &rt.state.presence).expect("close server");
    }

    #[cfg(not(windows))]
    #[test]
    fn stdio_entries_do_not_request_an_http_server_but_mixed_setups_do() {
        use sheet_setup::{Endpoint, install_agent};

        let dir = tempfile::tempdir().expect("agent home");
        let http = Endpoint::Http(format!("http://{}/mcp", sheet_server::DEFAULT_ADDR));
        let other = if cfg!(debug_assertions) { "sheet" } else { "sheet-dev" };
        install_agent(other, Agent::Codex, &http, dir.path()).expect("other build");
        assert!(!configured_for_http(&http, dir.path()));
        let stdio = Endpoint::Stdio { command: "/opt/Sheet/bin/sheet-mcp".into(), database: "/opt/Sheet/library/sheet.db".into() };
        for agent in Agent::ALL {
            install_agent(MCP_SERVER_NAME, agent, &stdio, dir.path()).expect("stdio setup");
        }
        assert!(!configured_for_http(&http, dir.path()));
        install_agent(MCP_SERVER_NAME, Agent::Codex, &http, dir.path()).expect("switch one client");
        assert!(configured_for_http(&http, dir.path()));
        install_agent(MCP_SERVER_NAME, Agent::Codex, &stdio, dir.path()).expect("switch back");
        assert!(!configured_for_http(&http, dir.path()));
    }
}
