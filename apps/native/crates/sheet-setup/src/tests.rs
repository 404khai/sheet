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

#[test]
fn claude_code_keeps_the_rest_of_the_file_in_order() {
    let h = home();
    std::fs::write(h.join(".claude.json"), r#"{"zeta":1,"mcpServers":{"other":{"url":"x"}},"alpha":[true,null,1.50]}"#).ok();
    let Ok((path, status)) = install_agent(Agent::ClaudeCode, URL, &h) else { panic!("installs") };
    assert_eq!(status, Installed::Installed);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let (z, a) = (text.find("\"zeta\"").unwrap_or(usize::MAX), text.find("\"alpha\"").unwrap_or(0));
    assert!(z < a, "key order kept:\n{text}");
    assert!(text.contains("1.50") && text.contains("\"other\""), "{text}");
    assert!(text.contains("\"sheet\": {\n      \"type\": \"http\",\n      \"url\": \"http://127.0.0.1:4100/mcp\"\n    }"), "{text}");
    assert_eq!(install_agent(Agent::ClaudeCode, URL, &h).map(|r| r.1), Ok(Installed::AlreadyInstalled));
    assert_eq!(install_agent(Agent::ClaudeCode, "http://127.0.0.1:4101/mcp", &h).map(|r| r.1), Ok(Installed::Updated));
    assert_eq!(configuration(Agent::ClaudeCode, URL, &h), Configuration::NeedsUpdate);
    assert_eq!(configuration(Agent::ClaudeCode, "http://127.0.0.1:4101/mcp", &h), Configuration::Current);
}

#[test]
fn a_broken_config_is_left_alone() {
    let h = home();
    let _ = std::fs::create_dir_all(h.join(".cursor"));
    std::fs::write(h.join(".cursor/mcp.json"), "{ not json").ok();
    assert!(matches!(install_agent(Agent::GrokBuild, URL, &h), Err(InstallError::Unreadable { .. })));
    assert_eq!(std::fs::read_to_string(h.join(".cursor/mcp.json")).unwrap_or_default(), "{ not json");
}

#[test]
fn codex_appends_a_toml_table_once() {
    let h = home();
    let _ = std::fs::create_dir_all(h.join(".codex"));
    std::fs::write(h.join(".codex/config.toml"), "model = \"o3\"").ok();
    assert_eq!(install_agent(Agent::Codex, URL, &h).map(|r| r.1), Ok(Installed::Installed));
    assert_eq!(std::fs::read_to_string(h.join(".codex/config.toml")).unwrap_or_default(), "model = \"o3\"\n\n[mcp_servers.sheet]\nurl = \"http://127.0.0.1:4100/mcp\"\n");
    assert_eq!(install_agent(Agent::Codex, URL, &h).map(|r| r.1), Ok(Installed::AlreadyInstalled));
    assert_eq!(configuration(Agent::Codex, URL, &h), Configuration::Current);
    assert_eq!(configuration(Agent::OpenCode, URL, &h), Configuration::Missing);
}

#[test]
fn codex_repairs_a_stale_or_disabled_entry_and_preserves_other_settings() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let path = Agent::Codex.config_path(home);
    let live = "http://127.0.0.1:49377/mcp";
    let old = format!("# user config\n[mcp_servers.sheet]\nurl = '{URL}' # my port\nenabled = false\nstartup_timeout_sec = 40\n[mcp_servers.docs]\nurl = '{URL}'\n");
    write_atomic(&path, &old).expect("config");
    assert_eq!(configuration(Agent::Codex, URL, home), Configuration::NeedsUpdate);
    assert_eq!(configuration(Agent::Codex, live, home), Configuration::NeedsUpdate);
    assert_eq!(install_agent(Agent::Codex, live, home).map(|r| r.1), Ok(Installed::Updated));
    let text = std::fs::read_to_string(&path).expect("updated config");
    assert!(text.starts_with("# user config\n"));
    assert!(text.contains("# my port\nenabled = true\nstartup_timeout_sec = 40"));
    assert!(text.contains(&format!("[mcp_servers.docs]\nurl = '{URL}'")));
    assert_eq!(configuration(Agent::Codex, live, home), Configuration::Current);
    assert_eq!(configuration(Agent::Codex, URL, home), Configuration::NeedsUpdate);
    assert_eq!(install_agent(Agent::Codex, live, home).map(|r| r.1), Ok(Installed::AlreadyInstalled));
    for invalid in ["[mcp_servers.sheet", "mcp_servers = 3", "[mcp_servers.sheet]\ncommand = 'local'"] {
        write_atomic(&path, invalid).expect("malformed config");
        assert_eq!(configuration(Agent::Codex, live, home), Configuration::Invalid);
        assert!(install_agent(Agent::Codex, live, home).is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("preserved"), invalid);
    }
}

#[test]
fn pi_reads_the_sheet_server_from_its_agent_folder() {
    let h = tempfile::tempdir().expect("home");
    let path = h.path().join(".pi/agent/mcp.json");
    write_atomic(&path, r#"{"mcpServers":{"docs":{"url":"x"}}}"#).expect("write");
    assert_eq!(configuration(Agent::Pi, URL, h.path()), Configuration::Missing);
    assert_eq!(install_agent(Agent::Pi, URL, h.path()), Ok((path.clone(), Installed::Installed)));
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
    assert_eq!(cfg, serde_json::json!({ "mcpServers": { "docs": { "url": "x" }, "sheet": { "url": URL } } }));
    assert_eq!(configuration(Agent::Pi, URL, h.path()), Configuration::Current);
}

#[test]
fn grok_build_keeps_the_entry_cursor_had() {
    let h = tempfile::tempdir().expect("home");
    write_atomic(&h.path().join(".cursor/mcp.json"), &format!(r#"{{"mcpServers":{{"sheet":{{"url":"{URL}"}}}}}}"#)).expect("write");
    assert_eq!(configuration(Agent::GrokBuild, URL, h.path()), Configuration::Current);
}

#[test]
fn prime_agent_settings_keep_the_rest_and_name_the_client() {
    let h = tempfile::tempdir().expect("home");
    let path = h.path().join(".prime/agent/settings.json");
    write_atomic(&path, r#"{"theme":"dark","mcpServers":{"docs":{"type":"http","url":"x"}}}"#).expect("write");
    assert_eq!(configuration(Agent::PrimeAgent, URL, h.path()), Configuration::Missing);
    assert_eq!(install_agent(Agent::PrimeAgent, URL, h.path()), Ok((path.clone(), Installed::Installed)));
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
    assert_eq!(cfg, serde_json::json!({ "theme": "dark", "mcpServers": {
        "docs": { "type": "http", "url": "x" },
        "sheet": { "type": "http", "url": format!("{URL}?client=prime-agent") },
    } }));
    assert_eq!(configuration(Agent::PrimeAgent, URL, h.path()), Configuration::Current);
}

#[test]
fn updating_a_json_endpoint_keeps_agent_options_and_refuses_malformed_maps() {
    let h = tempfile::tempdir().expect("home");
    let path = Agent::GrokBuild.config_path(h.path());
    write_atomic(&path, r#"{"mcpServers":{"sheet":{"url":"old","disabled":true,"timeout":30}}}"#).expect("write");
    assert_eq!(configuration(Agent::GrokBuild, URL, h.path()), Configuration::NeedsUpdate);
    install_agent(Agent::GrokBuild, URL, h.path()).expect("update");
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
    assert_eq!(cfg["mcpServers"]["sheet"]["timeout"], 30);
    assert_eq!(cfg["mcpServers"]["sheet"]["disabled"], false);
    assert_eq!(configuration(Agent::GrokBuild, URL, h.path()), Configuration::Current);
    for bad in [r#"{"mcpServers":[]}"#, r#"{"mcpServers":{"sheet":"other"}}"#] {
        write_atomic(&path, bad).expect("write");
        assert!(install_agent(Agent::GrokBuild, URL, h.path()).is_err());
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
    install_agent(Agent::Codex, URL, h.path()).expect("repair");
    assert_eq!(std::fs::metadata(&path).expect("metadata").permissions().mode() & 0o777, 0o600);
    let managed = h.path().join("managed.toml");
    std::fs::rename(&path, &managed).expect("move");
    symlink(&managed, &path).expect("link");
    assert!(install_agent(Agent::Codex, "http://127.0.0.1:4200/mcp", h.path()).is_err());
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
    let documented: BTreeMap<_, _> = catalog.lines().filter_map(|line| {
        let mut cols = line.strip_prefix("| `")?.split('|');
        let tool = cols.next()?.trim().strip_suffix('`')?;
        Some((tool, (names(cols.next()?), names(cols.next()?))))
    }).collect();
    assert_eq!(documented.len(), tools.len());
    for tool in tools {
        let name = tool["name"].as_str().expect("tool name");
        let schema = &tool["inputSchema"];
        let required: BTreeSet<_> = schema["required"].as_array().into_iter().flatten()
            .map(|key| key.as_str().expect("required argument").to_owned()).collect();
        let optional = schema["properties"].as_object().into_iter().flat_map(|fields| fields.keys())
            .filter(|key| !required.contains(*key)).cloned().collect();
        assert_eq!(documented.get(name), Some(&(required, optional)), "{name}");
    }
}
