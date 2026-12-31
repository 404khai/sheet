use super::*;

fn home() -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("system clock");
    let dir = std::env::temp_dir().join(format!("sheet-setup-{}-{}-{sequence}", std::process::id(), now.as_nanos()));
    std::fs::create_dir(&dir).expect("unique test home");
    dir
}

const URL: &str = "http://127.0.0.1:4100/mcp";
fn http() -> Endpoint { Endpoint::Http(URL.into()) }

// The existing client fixtures describe the installed app's "sheet" entry.
fn configuration(agent: Agent, endpoint: &Endpoint, home: &Path) -> Configuration {
    super::configuration("sheet", agent, endpoint, home)
}

fn install_agent(agent: Agent, endpoint: &Endpoint, home: &Path) -> Result<(PathBuf, Installed), InstallError> {
    super::install_agent("sheet", agent, endpoint, home)
}

fn launcher(home: &Path) -> PathBuf {
    let path = home.join("Sheet Install").join(if cfg!(windows) { "sheet-mcp.exe" } else { "sheet-mcp" });
    write_atomic(&path, "test launcher").expect("write launcher");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
    }
    path
}

fn stdio(home: &Path) -> Endpoint {
    let exe = launcher(home).with_file_name("sheet");
    Endpoint::bundled(&exe, &home.join("sheet.db")).expect("stdio launcher")
}

#[test]
fn stdio_needs_a_usable_sibling_and_keeps_its_install_path() {
    let h = tempfile::tempdir().expect("home");
    let command = launcher(h.path());
    let exe = command.with_file_name(if cfg!(windows) { "Sheet.exe" } else { "sheet" });
    let database = h.path().join("sheet.db");
    let expected = Endpoint::Stdio {
        command: command.to_str().expect("path").to_owned(),
        database: database.to_str().expect("database").to_owned(),
    };
    assert_eq!(Endpoint::bundled(&exe, &database), Some(expected.clone()));
    assert_eq!(Endpoint::bundled(&exe, Path::new("relative.db")), None);
    assert_eq!(Endpoint::bundled(Path::new("sheet"), &database), None);
    std::fs::remove_file(&command).expect("remove launcher");
    assert_eq!(Endpoint::bundled(&exe, &database), None);
    #[cfg(unix)]
    {
        let version = launcher(&h.path().join("v2"));
        std::os::unix::fs::symlink(&version, &command).expect("launcher link");
        assert_eq!(Endpoint::bundled(&exe, &database), Some(expected));
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&version, std::fs::Permissions::from_mode(0o644)).expect("disable");
        assert_eq!(Endpoint::bundled(&exe, &database), None);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn stdio_accepts_the_sheet_appimage_but_leaves_other_images_alone() {
    let args = || [Some("--stdio"), Some("--database=/home/test/sheet.db")].into_iter();
    assert!(sheet_command(Agent::Codex, "/Applications/Sheet-linux-x64.AppImage", args()));
    assert!(!sheet_command(Agent::Codex, "/Applications/Other.AppImage", args()));
}

#[test]
fn every_agent_can_set_up_stdio_and_switch_both_ways() {
    use serde_json::json;
    let h = tempfile::tempdir().expect("home");
    let command = launcher(h.path());
    let database = h.path().join("sheet.db");
    let flag = format!("--database={}", database.display());
    let stdio = Endpoint::bundled(&command.with_file_name("sheet"), &database).expect("launcher");
    for agent in Agent::ALL {
        // VS Code can use the real APPDATA on Windows. Exercise every writer on a private path.
        let path = h.path().join(agent.id());
        let plan = |endpoint: &Endpoint| planned_config("sheet", agent, endpoint, &path).expect("plan");
        let (installed, text) = plan(&stdio);
        assert_eq!(installed, Installed::Installed, "{agent:?}");
        if agent == Agent::Codex {
            let doc = text.parse::<toml_edit::DocumentMut>().expect("TOML");
            let sheet = doc["mcp_servers"]["sheet"].as_table().expect("server");
            assert_eq!(sheet.len(), 2);
            assert_eq!(sheet["command"].as_str(), command.to_str());
            let args = sheet["args"].as_array().expect("args");
            assert_eq!(args.iter().map(|arg| arg.as_str()).collect::<Vec<_>>(), [Some("--stdio"), Some(flag.as_str())]);
        } else {
            let doc = jsonc_value(&text);
            let untyped = json!({"command": command, "args": ["--stdio", flag]});
            let typed = json!({"type": "stdio", "command": command, "args": ["--stdio", flag]});
            match agent {
                Agent::ClaudeCode => assert_eq!(doc["mcpServers"]["sheet"], typed),
                Agent::VsCode | Agent::GithubCopilot => assert_eq!(doc["servers"]["sheet"], typed),
                Agent::GrokBuild | Agent::Antigravity | Agent::Pi => assert_eq!(doc["mcpServers"]["sheet"], untyped),
                Agent::PrimeAgent => assert_eq!(doc["mcpServers"]["sheet"],
                    json!({"type":"stdio","command":command,"args":["--stdio","--client=prime-agent",flag]})),
                Agent::OpenCode => assert_eq!(doc["mcp"]["servers"]["sheet"],
                    json!({"type":"local","command":[command,"--stdio",flag]})),
                Agent::Codex => unreachable!(),
            }
        }
        write_atomic(&path, &text).expect("stdio");
        assert_eq!(plan(&stdio), (Installed::AlreadyInstalled, text), "{agent:?}");
        let (switch, remote) = plan(&http());
        assert_eq!(switch, Installed::Switched, "{agent:?}");
        assert!(remote.contains(URL) && !remote.contains("command") && !remote.contains("args"), "{remote}");
        write_atomic(&path, &remote).expect("HTTP");
        assert_eq!(plan(&http()), (Installed::AlreadyInstalled, remote), "{agent:?}");
        let (switch, local) = plan(&stdio);
        assert_eq!(switch, Installed::Switched, "{agent:?}");
        assert!(local.contains("--stdio") && !local.contains(URL) && !local.contains("serverUrl"), "{local}");
        write_atomic(&path, &local).expect("switch back to stdio");
        assert_eq!(plan(&stdio), (Installed::AlreadyInstalled, local), "{agent:?}");
    }
}

#[test]
fn every_agent_keeps_dev_and_release_independent_across_repairs_and_transport_changes() {
    let h = tempfile::tempdir().expect("home");
    let release = http();
    let dev = Endpoint::Http("http://127.0.0.1:4101/mcp".into());
    let custom = Endpoint::Http("http://127.0.0.1:49377/mcp".into());
    let release_stdio = stdio(&h.path().join("release"));
    let dev_stdio = stdio(&h.path().join("dev"));
    for agent in Agent::ALL {
        let path = h.path().join(agent.id());
        let plan = |name, endpoint: &Endpoint| planned_config(name, agent, endpoint, &path).expect("plan");
        let apply = |name, endpoint: &Endpoint, expected| {
            let (change, text) = plan(name, endpoint);
            assert_eq!(change, expected, "{agent:?} {name}");
            write_atomic(&path, &text).expect("save");
            assert_eq!(plan(name, endpoint), (Installed::AlreadyInstalled, text), "{agent:?} {name}");
        };
        apply("sheet", &release, Installed::Installed);
        apply("sheet-dev", &dev, Installed::Installed);
        assert_eq!(plan("sheet", &release).0, Installed::AlreadyInstalled, "{agent:?}");
        apply("sheet-dev", &custom, Installed::Updated);
        assert_eq!(plan("sheet", &release).0, Installed::AlreadyInstalled, "{agent:?}");
        apply("sheet-dev", &dev_stdio, Installed::Switched);
        assert_eq!(plan("sheet", &release).0, Installed::AlreadyInstalled, "{agent:?}");
        apply("sheet", &release_stdio, Installed::Switched);
        assert_eq!(plan("sheet-dev", &dev_stdio).0, Installed::AlreadyInstalled, "{agent:?}");
        apply("sheet-dev", &dev, Installed::Switched);
        assert_eq!(plan("sheet", &release_stdio).0, Installed::AlreadyInstalled, "{agent:?}");
    }
}

#[test]
fn dev_ignores_the_old_shared_entry_even_when_it_points_to_the_dev_port() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let dev = Endpoint::Http("http://127.0.0.1:4101/mcp".into());
    for agent in [Agent::ClaudeCode, Agent::Codex, Agent::OpenCode] {
        install_agent(agent, &dev, home).expect("old shared entry");
        assert_eq!(super::configuration("sheet-dev", agent, &dev, home), Configuration::Missing);
        let (path, status) = super::install_agent("sheet-dev", agent, &dev, home).expect("add dev");
        assert_eq!(status, Installed::Installed);
        assert!(std::fs::read_to_string(path).expect("config").contains("sheet-dev"));
        assert_eq!(install_agent(agent, &http(), home).expect("repair release").1, Installed::Updated);
        assert_eq!(super::configuration("sheet-dev", agent, &dev, home), Configuration::Current);
        assert_eq!(configuration(agent, &http(), home), Configuration::Current);
    }
}

#[test]
fn dev_does_not_migrate_opencodes_legacy_release_entry() {
    let h = tempfile::tempdir().expect("home");
    let path = h.path().join(".config/opencode/opencode.jsonc");
    write_atomic(&path, r#"{
      "mcp": {
        // keep the release connection
        "sheet": {"type":"remote","url":"release","enabled":false}
      }
    }"#).expect("legacy");
    let dev = Endpoint::Http("http://127.0.0.1:4101/mcp".into());
    super::install_agent("sheet-dev", Agent::OpenCode, &dev, h.path()).expect("add dev");
    let text = std::fs::read_to_string(path).expect("config");
    assert!(text.contains("// keep the release connection"));
    let cfg = jsonc_value(&text);
    assert_eq!(cfg["mcp"]["sheet"], serde_json::json!({"type":"remote","url":"release","enabled":false}));
    assert!(cfg["mcp"]["servers"].get("sheet").is_none());
    assert_eq!(cfg["mcp"]["servers"]["sheet-dev"]["url"], "http://127.0.0.1:4101/mcp");
}

#[test]
fn repairing_back_to_the_default_library_keeps_an_explicit_database() {
    let h = tempfile::tempdir().expect("home");
    let exe = launcher(h.path()).with_file_name("sheet");
    let custom = Endpoint::bundled(&exe, &h.path().join("Designs = 工作.db")).expect("custom library");
    let default = Endpoint::bundled(&exe, &h.path().join("sheet.db")).expect("default library");
    for agent in Agent::ALL {
        let config = h.path().join(agent.id());
        let plan = |endpoint: &Endpoint| planned_config("sheet", agent, endpoint, &config).expect("plan");
        let (status, text) = plan(&custom);
        assert_eq!(status, Installed::Installed);
        write_atomic(&config, &text).expect("install");
        assert_eq!(plan(&custom), (Installed::AlreadyInstalled, text));
        let (status, updated) = plan(&default);
        assert_eq!(status, Installed::Updated);
        assert!(updated.contains("--database=") && updated.contains("sheet.db") && !updated.contains("工作.db"), "{updated}");
        write_atomic(&config, &updated).expect("repair");
        assert_eq!(plan(&default), (Installed::AlreadyInstalled, updated));
        let (status, text) = plan(&http());
        assert_eq!(status, Installed::Switched);
        assert!(!text.contains("--database="));
    }
}

#[test]
fn stdio_repairs_a_moved_install_and_preserves_local_options() {
    let h = tempfile::tempdir().expect("home");
    let exe = launcher(h.path()).with_file_name("sheet");
    let stdio = Endpoint::bundled(&exe, &h.path().join("sheet.db")).expect("stdio launcher");
    let custom = Endpoint::bundled(&exe, &h.path().join("custom.db")).expect("custom library");
    for (agent, old) in [
        (Agent::ClaudeCode, r#"{"mcpServers":{"sheet":{"command":"/old/sheet-mcp","args":["--stdio"],"env":{"SHEET_DATA_DIR":"keep"},"disabled":true}}}"#),
        (Agent::Codex, "[mcp_servers.sheet]\ncommand = '/old/sheet-mcp' # install\nargs = ['--stdio']\nenabled = false\nenv = { SHEET_SQLITE_PATH = 'keep' }\n"),
        (Agent::OpenCode, r#"{"mcp":{"servers":{"sheet":{"type":"local","command":["/old/sheet-mcp","--stdio"],"environment":{"SHEET_DATA_DIR":"keep"},"disabled":true}}}}"#),
    ] {
        let path = agent.config_path(h.path());
        write_atomic(&path, old).expect("old config");
        assert_eq!(configuration(agent, &stdio, h.path()), Configuration::NeedsUpdate);
        assert_eq!(install_agent(agent, &stdio, h.path()), Ok((path.clone(), Installed::Updated)));
        let current = std::fs::read_to_string(&path).expect("updated");
        assert!(current.contains("keep") && current.contains("Sheet Install") && !current.contains("/old/"), "{current}");
        assert!(!current.contains("\"disabled\": true") && !current.contains("enabled = false"), "{current}");
        assert!(current.contains("--database=") && current.contains("sheet.db"), "{current}");
        if agent == Agent::Codex { assert!(current.contains("# install")); }
        assert_eq!(configuration(agent, &stdio, h.path()), Configuration::Current);
        assert_eq!(install_agent(agent, &custom, h.path()), Ok((path.clone(), Installed::Updated)));
        let current = std::fs::read_to_string(&path).expect("custom");
        assert!(current.contains("keep") && current.contains("custom.db"), "{current}");
        assert_eq!(configuration(agent, &http(), h.path()), Configuration::Invalid);
        assert!(install_agent(agent, &http(), h.path()).is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("preserved"), current);
    }
}

#[test]
fn clients_can_switch_with_empty_transport_defaults() {
    let h = tempfile::tempdir().expect("home");
    let stdio = stdio(h.path());
    for (agent, old, target, removed) in [
        (Agent::ClaudeCode, r#"{"mcpServers":{"sheet":{"type":"stdio","command":"sheet-mcp","args":["--stdio"],"env":{}}}}"#, http(), "env"),
        (Agent::Codex, "[mcp_servers.sheet]\ncommand='sheet-mcp'\nargs=['--stdio']\nenv={}\nenv_vars=[]\n", http(), "env"),
        (Agent::OpenCode, r#"{"mcp":{"servers":{"sheet":{"type":"remote","url":"old","headers":{},"oauth":false}}}}"#, stdio, "headers"),
    ] {
        let path = agent.config_path(h.path());
        write_atomic(&path, old).expect("config");
        assert_eq!(configuration(agent, &target, h.path()), Configuration::OtherTransport);
        assert_eq!(install_agent(agent, &target, h.path()), Ok((path.clone(), Installed::Switched)));
        let text = std::fs::read_to_string(path).expect("config");
        assert!(!text.contains(removed) && !text.contains("oauth"), "{text}");
        assert_eq!(configuration(agent, &target, h.path()), Configuration::Current);
    }
}

#[test]
fn switching_does_not_replace_unrelated_commands_or_drop_credentials() {
    let h = tempfile::tempdir().expect("home");
    let stdio = stdio(h.path());
    for (agent, original) in [
        (Agent::Antigravity, r#"{"mcpServers":{"sheet":{"command":"wrapper","args":["--stdio"]}}}"#),
        (Agent::Codex, "[mcp_servers.sheet]\ncommand = 'custom'\nargs = ['--stdio']\n"),
        (Agent::Codex, "[mcp_servers.sheet]\ncommand = 'sheet-mcp'\nargs = ['--stdio', 'custom']\n"),
        (Agent::Codex, "[mcp_servers.sheet]\ncommand = 'sheet-mcp'\nargs = ['--stdio', '--database=relative.db']\n"),
        (Agent::OpenCode, r#"{"mcp":{"servers":{"sheet":{"type":"local","command":["custom","--stdio"]}}}}"#),
        (Agent::ClaudeCode, r#"{"mcpServers":{"sheet":{"url":"old","headers":{"Authorization":"keep"}}}}"#),
        (Agent::OpenCode, r#"{"mcp":{"servers":{"sheet":{"type":"remote","url":"old","oauth":{"client_secret":"keep"}}}}}"#),
        (Agent::Codex, "[mcp_servers.sheet]\nurl = 'old'\nbearer_token_env_var = 'keep'\n"),
    ] {
        let path = agent.config_path(h.path());
        write_atomic(&path, original).expect("config");
        assert_eq!(configuration(agent, &stdio, h.path()), Configuration::Invalid, "{original}");
        assert!(install_agent(agent, &stdio, h.path()).is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("preserved"), original);
    }
}

#[test]
fn opencode_switches_the_existing_jsonc_entry_in_place() {
    let h = tempfile::tempdir().expect("home");
    let path = h.path().join(".config/opencode/opencode.jsonc");
    let stdio = stdio(h.path());
    write_atomic(&path, r#"{
  // keep this file
  "mcp": { "servers": {
    "other": { "type": "local", "command": ["custom"] },
    "sheet": {
      "type": "remote",
      "url": "http://127.0.0.1:4100/mcp",
      "enabled": true,
      // keep this option
      "timeout": {"startup": 10000},
    },
  }},
}"#).expect("config");
    for endpoint in [&stdio, &http(), &stdio] {
        assert_eq!(configuration(Agent::OpenCode, endpoint, h.path()), Configuration::OtherTransport);
        assert_eq!(install_agent(Agent::OpenCode, endpoint, h.path()), Ok((path.clone(), Installed::Switched)));
        assert_eq!(configuration(Agent::OpenCode, endpoint, h.path()), Configuration::Current);
        let text = std::fs::read_to_string(&path).expect("config");
        assert!(text.contains("// keep this file") && text.contains("// keep this option"), "{text}");
        let cfg = jsonc_value(&text);
        let servers = &cfg["mcp"]["servers"];
        assert_eq!(servers["sheet"]["timeout"]["startup"], 10000);
        assert_eq!(servers["other"]["command"], serde_json::json!(["custom"]));
        if matches!(endpoint, Endpoint::Stdio { .. }) { assert!(servers["sheet"].get("enabled").is_none()); }
        assert!(!path.with_extension("json").exists());
    }
}

#[test]
fn claude_code_keeps_the_rest_of_the_file_in_order() {
    let h = home();
    std::fs::write(h.join(".claude.json"), r#"{"zeta":1,"mcpServers":{"other":{"url":"x"}},"alpha":[true,null,1.50]}"#).ok();
    let Ok((path, status)) = install_agent(Agent::ClaudeCode, &http(), &h) else { panic!("installs") };
    assert_eq!(status, Installed::Installed);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let (z, a) = (text.find("\"zeta\"").unwrap_or(usize::MAX), text.find("\"alpha\"").unwrap_or(0));
    assert!(z < a, "key order kept:\n{text}");
    assert!(text.contains("1.50") && text.contains("\"other\""), "{text}");
    assert!(text.contains("\"sheet\": {\n      \"type\": \"http\",\n      \"url\": \"http://127.0.0.1:4100/mcp\"\n    }"), "{text}");
    assert_eq!(install_agent(Agent::ClaudeCode, &http(), &h).map(|r| r.1), Ok(Installed::AlreadyInstalled));
    assert_eq!(install_agent(Agent::ClaudeCode, &Endpoint::Http("http://127.0.0.1:4101/mcp".into()), &h).map(|r| r.1), Ok(Installed::Updated));
    assert_eq!(configuration(Agent::ClaudeCode, &http(), &h), Configuration::NeedsUpdate);
    assert_eq!(configuration(Agent::ClaudeCode, &Endpoint::Http("http://127.0.0.1:4101/mcp".into()), &h), Configuration::Current);
}

#[test]
fn a_broken_config_is_left_alone() {
    let h = home();
    let _ = std::fs::create_dir_all(h.join(".cursor"));
    std::fs::write(h.join(".cursor/mcp.json"), "{ not json").ok();
    assert!(matches!(install_agent(Agent::GrokBuild, &http(), &h), Err(InstallError::Unreadable { .. })));
    assert_eq!(std::fs::read_to_string(h.join(".cursor/mcp.json")).unwrap_or_default(), "{ not json");
}

#[test]
fn codex_appends_a_toml_table_once() {
    let h = home();
    let _ = std::fs::create_dir_all(h.join(".codex"));
    std::fs::write(h.join(".codex/config.toml"), "model = \"o3\"").ok();
    assert_eq!(install_agent(Agent::Codex, &http(), &h).map(|r| r.1), Ok(Installed::Installed));
    assert_eq!(std::fs::read_to_string(h.join(".codex/config.toml")).unwrap_or_default(), "model = \"o3\"\n\n[mcp_servers.sheet]\nurl = \"http://127.0.0.1:4100/mcp\"\n");
    assert_eq!(install_agent(Agent::Codex, &http(), &h).map(|r| r.1), Ok(Installed::AlreadyInstalled));
    assert_eq!(configuration(Agent::Codex, &http(), &h), Configuration::Current);
    assert_eq!(configuration(Agent::OpenCode, &http(), &h), Configuration::Missing);
}

#[test]
fn codex_repairs_a_stale_or_disabled_entry_and_preserves_other_settings() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let path = Agent::Codex.config_path(home);
    let live = "http://127.0.0.1:49377/mcp";
    let old = format!("# user config\n[mcp_servers.sheet]\nurl = '{URL}' # my port\nenabled = false\nstartup_timeout_sec = 40\n[mcp_servers.docs]\nurl = '{URL}'\n");
    write_atomic(&path, &old).expect("config");
    assert_eq!(configuration(Agent::Codex, &http(), home), Configuration::NeedsUpdate);
    assert_eq!(configuration(Agent::Codex, &Endpoint::Http(live.into()), home), Configuration::NeedsUpdate);
    assert_eq!(install_agent(Agent::Codex, &Endpoint::Http(live.into()), home).map(|r| r.1), Ok(Installed::Updated));
    let text = std::fs::read_to_string(&path).expect("updated config");
    assert!(text.starts_with("# user config\n"));
    assert!(text.contains("# my port\nenabled = true\nstartup_timeout_sec = 40"));
    assert!(text.contains(&format!("[mcp_servers.docs]\nurl = '{URL}'")));
    assert_eq!(configuration(Agent::Codex, &Endpoint::Http(live.into()), home), Configuration::Current);
    assert_eq!(configuration(Agent::Codex, &http(), home), Configuration::NeedsUpdate);
    assert_eq!(install_agent(Agent::Codex, &Endpoint::Http(live.into()), home).map(|r| r.1), Ok(Installed::AlreadyInstalled));
    for invalid in ["[mcp_servers.sheet", "mcp_servers = 3", "[mcp_servers.sheet]\ncommand = 'local'"] {
        write_atomic(&path, invalid).expect("malformed config");
        assert_eq!(configuration(Agent::Codex, &Endpoint::Http(live.into()), home), Configuration::Invalid);
        assert!(install_agent(Agent::Codex, &Endpoint::Http(live.into()), home).is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("preserved"), invalid);
    }
}

#[test]
fn pi_reads_the_sheet_server_from_its_agent_folder() {
    let h = tempfile::tempdir().expect("home");
    let path = h.path().join(".pi/agent/mcp.json");
    write_atomic(&path, r#"{"mcpServers":{"docs":{"url":"x"}}}"#).expect("write");
    assert_eq!(configuration(Agent::Pi, &http(), h.path()), Configuration::Missing);
    assert_eq!(install_agent(Agent::Pi, &http(), h.path()), Ok((path.clone(), Installed::Installed)));
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
    assert_eq!(cfg, serde_json::json!({ "mcpServers": { "docs": { "url": "x" }, "sheet": { "url": URL } } }));
    assert_eq!(configuration(Agent::Pi, &http(), h.path()), Configuration::Current);
}

#[test]
fn grok_build_keeps_the_entry_cursor_had() {
    let h = tempfile::tempdir().expect("home");
    write_atomic(&h.path().join(".cursor/mcp.json"), &format!(r#"{{"mcpServers":{{"sheet":{{"url":"{URL}"}}}}}}"#)).expect("write");
    assert_eq!(configuration(Agent::GrokBuild, &http(), h.path()), Configuration::Current);
}

#[test]
fn prime_agent_settings_keep_the_rest_and_name_the_client() {
    let h = tempfile::tempdir().expect("home");
    let path = h.path().join(".prime/agent/settings.json");
    write_atomic(&path, r#"{"theme":"dark","mcpServers":{"docs":{"type":"http","url":"x"}}}"#).expect("write");
    assert_eq!(configuration(Agent::PrimeAgent, &http(), h.path()), Configuration::Missing);
    assert_eq!(install_agent(Agent::PrimeAgent, &http(), h.path()), Ok((path.clone(), Installed::Installed)));
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
    assert_eq!(cfg, serde_json::json!({ "theme": "dark", "mcpServers": {
        "docs": { "type": "http", "url": "x" },
        "sheet": { "type": "http", "url": format!("{URL}?client=prime-agent") },
    } }));
    assert_eq!(configuration(Agent::PrimeAgent, &http(), h.path()), Configuration::Current);
}

fn jsonc_value(text: &str) -> serde_json::Value {
    jsonc_parser::cst::CstRootNode::parse(text, &jsonc_parser::ParseOptions::default())
        .expect("valid JSONC")
        .to_serde_value()
        .expect("a JSONC value")
}

#[test]
fn opencode_writes_native_v2_shape_and_is_idempotent() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let expected_path = home.join(".config/opencode/opencode.json");
    let (path, status) = install_agent(Agent::OpenCode, &http(), home).expect("install");
    assert_eq!(path, expected_path);
    assert_eq!(status, Installed::Installed);
    let text = std::fs::read_to_string(&path).expect("config");
    let cfg = jsonc_value(&text);
    assert_eq!(cfg["$schema"], "https://opencode.ai/config.json");
    assert_eq!(cfg["mcp"]["servers"]["sheet"], serde_json::json!({ "type": "remote", "url": URL, "enabled": true }));
    assert!(cfg["mcp"].get("sheet").is_none(), "no legacy V1 entry: {text}");
    assert!(!home.join(".config/opencode/opencode.jsonc").exists());
    assert_eq!(configuration(Agent::OpenCode, &http(), home), Configuration::Current);
    assert_eq!(install_agent(Agent::OpenCode, &http(), home).map(|r| r.1), Ok(Installed::AlreadyInstalled));
}

#[test]
fn opencode_prefers_existing_jsonc_and_keeps_comments_and_other_settings() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let dir = home.join(".config/opencode");
    std::fs::create_dir_all(&dir).expect("opencode folder");
    let jsonc = dir.join("opencode.jsonc");
    let legacy_file = dir.join("opencode.json");
    let original = r#"{
  "$schema": "https://opencode.ai/config.json",
  // existing comments/settings
  "theme": "system",
  "mcp": {
    "servers": {
      "example": {
        "type": "local",
        "command": ["/bin/true"],
      },
    },
  },
}
"#;
    std::fs::write(&jsonc, original).expect("jsonc");
    std::fs::write(&legacy_file, r#"{"keep":true}"#).expect("json");
    assert_eq!(configuration(Agent::OpenCode, &http(), home), Configuration::Missing);

    let (path, status) = install_agent(Agent::OpenCode, &http(), home).expect("install");
    assert_eq!(path, jsonc);
    assert_eq!(status, Installed::Installed);
    let text = std::fs::read_to_string(&jsonc).expect("updated jsonc");
    assert!(text.contains("// existing comments/settings"), "comment kept: {text}");
    let cfg = jsonc_value(&text);
    assert_eq!(cfg["theme"], "system");
    assert_eq!(cfg["mcp"]["servers"]["example"]["type"], "local");
    assert_eq!(cfg["mcp"]["servers"]["example"]["command"], serde_json::json!(["/bin/true"]));
    assert_eq!(cfg["mcp"]["servers"]["sheet"], serde_json::json!({ "type": "remote", "url": URL, "enabled": true }));
    assert!(cfg["mcp"].get("sheet").is_none(), "no `mcp.sheet` beside `mcp.servers`: {text}");
    assert_eq!(std::fs::read_to_string(&legacy_file).expect("legacy json"), r#"{"keep":true}"#);

    let live = "http://127.0.0.1:49377/mcp";
    assert_eq!(configuration(Agent::OpenCode, &Endpoint::Http(live.into()), home), Configuration::NeedsUpdate);
    assert_eq!(install_agent(Agent::OpenCode, &Endpoint::Http(live.into()), home).map(|r| r.1), Ok(Installed::Updated));
    let text = std::fs::read_to_string(&jsonc).expect("updated jsonc");
    assert!(text.contains("// existing comments/settings"), "comment still kept: {text}");
    assert_eq!(jsonc_value(&text)["mcp"]["servers"]["sheet"]["url"], live);
    assert_eq!(jsonc_value(&text)["mcp"]["servers"]["example"]["type"], "local");
    assert_eq!(configuration(Agent::OpenCode, &Endpoint::Http(live.into()), home), Configuration::Current);
    assert_eq!(install_agent(Agent::OpenCode, &Endpoint::Http(live.into()), home).map(|r| r.1), Ok(Installed::AlreadyInstalled));
}

#[test]
fn opencode_repair_keeps_comments_inside_the_existing_sheet_entry() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let dir = home.join(".config/opencode");
    std::fs::create_dir_all(&dir).expect("opencode folder");
    let jsonc = dir.join("opencode.jsonc");
    std::fs::write(&jsonc, r#"{
  "mcp": {
    "servers": {
      "sheet": {
        // my endpoint comment
        "type": "remote",
        "url": "http://127.0.0.1:9999/mcp",
        // keep my timeout note
        "timeout": 30,
        "enabled": false
      }
    }
  }
}
"#).expect("jsonc");
    assert_eq!(configuration(Agent::OpenCode, &http(), home), Configuration::NeedsUpdate);
    assert!(install_agent(Agent::OpenCode, &http(), home).is_ok());
    let text = std::fs::read_to_string(&jsonc).expect("repaired jsonc");
    assert!(text.contains("// my endpoint comment"), "endpoint comment kept: {text}");
    assert!(text.contains("// keep my timeout note"), "option comment kept: {text}");
    let cfg = jsonc_value(&text);
    assert_eq!(cfg["mcp"]["servers"]["sheet"]["url"], URL);
    assert_eq!(cfg["mcp"]["servers"]["sheet"]["timeout"], 30);
    assert_eq!(cfg["mcp"]["servers"]["sheet"]["enabled"], true);
}

#[test]
fn opencode_moves_legacy_sheet_entry_into_servers() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let path = Agent::OpenCode.config_path(home);
    std::fs::create_dir_all(path.parent().expect("folder")).expect("create folder");
    std::fs::write(&path, r#"{
  "theme": "dark",
  "mcp": {
    "sheet": {"type":"remote","url":"old","enabled":false,"timeout":30,"oauth":{"clientId":"sheet-client","clientSecret":"s3","callbackPort":43123,"redirectUri":"http://127.0.0.1:43123/callback"}},
    "other": {"type":"remote","url":"http://127.0.0.1:9999/mcp"}
  }
}
"#).expect("legacy config");
    assert_eq!(configuration(Agent::OpenCode, &http(), home), Configuration::NeedsUpdate);
    let (returned, status) = install_agent(Agent::OpenCode, &http(), home).expect("migrate");
    assert_eq!(returned, path);
    assert_eq!(status, Installed::Updated);
    let cfg = jsonc_value(&std::fs::read_to_string(&path).expect("updated config"));
    assert_eq!(cfg["mcp"]["servers"]["sheet"], serde_json::json!({
        "type": "remote", "url": URL, "enabled": true, "timeout": 30,
        "oauth": { "client_id": "sheet-client", "client_secret": "s3", "callback_port": 43123, "redirect_uri": "http://127.0.0.1:43123/callback" },
    }));
    assert!(cfg["mcp"].get("sheet").is_none(), "legacy entry moved: {cfg}");
    assert_eq!(cfg["mcp"]["other"]["url"], "http://127.0.0.1:9999/mcp");
    assert_eq!(configuration(Agent::OpenCode, &http(), home), Configuration::Current);
}

#[test]
fn opencode_refuses_malformed_or_foreign_configs_and_leaves_them_alone() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let path = Agent::OpenCode.config_path(home);
    std::fs::create_dir_all(path.parent().expect("folder")).expect("create folder");
    for bad in [
        "{ not json",
        "[]",
        r#"{"mcp":[]}"#,
        r#"{"mcp":{"servers":[]}}"#,
        r#"{"mcp":{"servers":{"sheet":"other"}}}"#,
        r#"{"mcp":{"servers":{"sheet":{"command":["sheet-mcp","--stdio"]}}}}"#,
        r#"{"mcp":{"sheet":{"type":"remote","url":"old"},"servers":{"sheet":{"type":"remote","url":"old"}}}}"#,
    ] {
        std::fs::write(&path, bad).expect("malformed config");
        assert_eq!(configuration(Agent::OpenCode, &http(), home), Configuration::Invalid, "{bad}");
        assert!(install_agent(Agent::OpenCode, &http(), home).is_err(), "{bad}");
        assert_eq!(std::fs::read_to_string(&path).expect("preserved config"), bad);
    }
}

#[cfg(unix)]
#[test]
fn opencode_does_not_fall_back_to_json_for_a_dangling_jsonc_symlink() {
    use std::os::unix::fs::symlink;
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let dir = home.join(".config/opencode");
    std::fs::create_dir_all(&dir).expect("opencode folder");
    let jsonc = dir.join("opencode.jsonc");
    let json = dir.join("opencode.json");
    symlink("missing.jsonc", &jsonc).expect("dangling config link");
    assert_eq!(Agent::OpenCode.config_path(home), jsonc);
    assert!(install_agent(Agent::OpenCode, &http(), home).is_err());
    assert!(!json.exists(), "must not create a parallel config beside the preferred link");
    assert!(jsonc.symlink_metadata().expect("link remains").file_type().is_symlink());
}

#[test]
fn updating_a_json_endpoint_keeps_agent_options_and_refuses_malformed_maps() {
    let h = tempfile::tempdir().expect("home");
    let path = Agent::GrokBuild.config_path(h.path());
    write_atomic(&path, r#"{"mcpServers":{"sheet":{"url":"old","disabled":true,"timeout":30}}}"#).expect("write");
    assert_eq!(configuration(Agent::GrokBuild, &http(), h.path()), Configuration::NeedsUpdate);
    install_agent(Agent::GrokBuild, &http(), h.path()).expect("update");
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
    assert_eq!(cfg["mcpServers"]["sheet"]["timeout"], 30);
    assert_eq!(cfg["mcpServers"]["sheet"]["disabled"], false);
    assert_eq!(configuration(Agent::GrokBuild, &http(), h.path()), Configuration::Current);
    for bad in [r#"{"mcpServers":[]}"#, r#"{"mcpServers":{"sheet":"other"}}"#] {
        write_atomic(&path, bad).expect("write");
        assert!(install_agent(Agent::GrokBuild, &http(), h.path()).is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("preserved"), bad);
    }
}

#[test]
#[cfg(unix)]
fn config_repair_keeps_private_permissions_and_leaves_managed_links_in_place() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let h = tempfile::tempdir().expect("home");
    let path = Agent::Codex.config_path(h.path());
    write_atomic(&path, "[mcp_servers.sheet]\nurl='old'\n").expect("config");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("permissions");
    install_agent(Agent::Codex, &http(), h.path()).expect("repair");
    assert_eq!(std::fs::metadata(&path).expect("metadata").permissions().mode() & 0o777, 0o600);
    let managed = h.path().join("managed.toml");
    std::fs::rename(&path, &managed).expect("move");
    symlink(&managed, &path).expect("link");
    assert!(install_agent(Agent::Codex, &Endpoint::Http("http://127.0.0.1:4200/mcp".into()), h.path()).is_err());
    assert!(path.is_symlink());
    assert!(std::fs::read_to_string(&managed).expect("managed file").contains(URL));
}

#[test]
fn skill_reinstall_preserves_unknown_files_and_backs_up_local_edits() {
    let h = tempfile::tempdir().expect("home");
    let dir = h.path().join(".agents/skills").join(SKILL_NAME);
    assert_eq!(install_skill(h.path())[0].status, SkillStatus::Installed);
    std::fs::write(dir.join("team-notes.md"), "private").expect("notes");
    std::fs::write(dir.join("SKILL.md"), "my edit").expect("customized");
    assert_eq!(skill_changes(h.path()), vec![dir.join("SKILL.md")]);
    let result = install_skill(h.path());
    let SkillStatus::Updated { backup: Some(saved) } = &result[0].status else { panic!("{result:?}") };
    assert_eq!(std::fs::read_to_string(saved.join("SKILL.md")).expect("backup"), "my edit");
    assert_eq!(std::fs::read_to_string(dir.join("team-notes.md")).expect("notes"), "private");
    assert_eq!(std::fs::read_to_string(dir.join("SKILL.md")).expect("guide"), SKILL_FILES[0].1);
    assert_eq!(install_skill(h.path())[0].status, SkillStatus::Unchanged);
    assert!(skill_changes(h.path()).is_empty());
}

#[test]
fn a_blocked_guide_update_leaves_originals_untouched() {
    let h = tempfile::tempdir().expect("home");
    let dir = h.path().join(".agents/skills").join(SKILL_NAME);
    std::fs::create_dir_all(dir.join("references/mcp-tools.md")).expect("blocked managed file");
    std::fs::write(dir.join("SKILL.md"), "original").expect("write");
    assert!(matches!(install_skill(h.path())[0].status, SkillStatus::Failed(_)));
    assert_eq!(std::fs::read_to_string(dir.join("SKILL.md")).expect("original"), "original");
    assert!(!dir.join("agents/openai.yaml").exists());
}

#[test]
fn installed_tool_catalog_matches_the_server_schema() {
    use std::collections::{BTreeMap, BTreeSet};

    let h = home();
    assert!(install_skill(&h).iter().any(|result| result.status == SkillStatus::Installed));
    let references = h.join(".agents/skills/sheet-design-guide/references");
    let catalog = std::fs::read_to_string(references.join("mcp-tools.md")).expect("tool catalog");
    let schema = std::fs::read_to_string(references.join("mcp-tools.json")).expect("tool schemas");
    assert_eq!(schema, include_str!("../../sheet-server/src/tools.json"));
    let tools: Vec<serde_json::Value> = serde_json::from_str(&schema).expect("parse server schema");
    let names = |fields: &str| {
        fields.split('`').skip(1).step_by(2).map(str::to_owned).collect::<BTreeSet<_>>()
    };
    let mut documented_groups = BTreeMap::new();
    let mut documented_fields = BTreeMap::new();
    let (_, mapping_and_arguments) = catalog.split_once("## Tool mapping\n").expect("tool mapping");
    for line in mapping_and_arguments.lines() {
        let Some(row) = line.strip_prefix("| `").and_then(|row| row.strip_suffix('|')) else { continue };
        let mut cols = row.split('|');
        let name = cols.next().expect("name column").trim().strip_suffix('`').expect("name");
        let fields = names(cols.next().expect("arguments or operations column"));
        if let Some(optional) = cols.next() {
            assert!(documented_fields.insert(name, (fields, names(optional))).is_none(), "{name}");
        } else {
            assert!(documented_groups.insert(name, fields).is_none(), "{name}");
        }
    }
    let field_names = |fields: &serde_json::Value| -> BTreeSet<String> {
        fields.as_array().into_iter().flatten()
            .map(|key| key.as_str().expect("argument name").to_owned()).collect()
    };
    assert_eq!(tools.len(), 19);
    assert_eq!(documented_fields.len(), 67);
    for tool in &tools {
        let name = tool["name"].as_str().expect("tool name");
        if let Some(operations) = tool["operations"].as_array() {
            let mut op_names = BTreeSet::new();
            for operation in operations {
                let op = operation["op"].as_str().expect("operation name");
                assert!(op_names.insert(op.to_owned()), "duplicate {name} operation {op}");
                let fields = (field_names(&operation["required"]), field_names(&operation["optional"]));
                assert_eq!(documented_fields.remove(op), Some(fields), "{name} op {op}");
            }
            assert_eq!(documented_groups.remove(name), Some(op_names), "{name}");
        } else {
            let schema = &tool["inputSchema"];
            let required = field_names(&schema["required"]);
            let optional = schema["properties"].as_object().into_iter().flat_map(|fields| fields.keys())
                .filter(|key| !required.contains(*key)).cloned().collect();
            assert_eq!(documented_fields.remove(name), Some((required, optional)), "{name}");
        }
    }
    assert!(documented_groups.is_empty(), "extra documented groups: {documented_groups:?}");
    assert!(documented_fields.is_empty(), "extra documented operations: {documented_fields:?}");
}
