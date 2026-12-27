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
    let (path, status) = install_agent(Agent::OpenCode, URL, home).expect("install");
    assert_eq!(path, expected_path);
    assert_eq!(status, Installed::Installed);
    let text = std::fs::read_to_string(&path).expect("config");
    let cfg = jsonc_value(&text);
    assert_eq!(cfg["$schema"], "https://opencode.ai/config.json");
    assert_eq!(cfg["mcp"]["servers"]["sheet"], serde_json::json!({ "type": "remote", "url": URL, "enabled": true }));
    assert!(cfg["mcp"].get("sheet").is_none(), "no legacy V1 entry: {text}");
    assert!(!home.join(".config/opencode/opencode.jsonc").exists());
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::Current);
    assert_eq!(install_agent(Agent::OpenCode, URL, home).map(|r| r.1), Ok(Installed::AlreadyInstalled));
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
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::Missing);

    let (path, status) = install_agent(Agent::OpenCode, URL, home).expect("install");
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
    assert_eq!(configuration(Agent::OpenCode, live, home), Configuration::NeedsUpdate);
    assert_eq!(install_agent(Agent::OpenCode, live, home).map(|r| r.1), Ok(Installed::Updated));
    let text = std::fs::read_to_string(&jsonc).expect("updated jsonc");
    assert!(text.contains("// existing comments/settings"), "comment still kept: {text}");
    assert_eq!(jsonc_value(&text)["mcp"]["servers"]["sheet"]["url"], live);
    assert_eq!(jsonc_value(&text)["mcp"]["servers"]["example"]["type"], "local");
    assert_eq!(configuration(Agent::OpenCode, live, home), Configuration::Current);
    assert_eq!(install_agent(Agent::OpenCode, live, home).map(|r| r.1), Ok(Installed::AlreadyInstalled));
}

#[test]
fn opencode_repairs_jsonc_with_options_from_a_legacy_json_sibling() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let dir = home.join(".config/opencode");
    std::fs::create_dir_all(&dir).expect("opencode folder");
    let jsonc = dir.join("opencode.jsonc");
    let legacy = dir.join("opencode.json");
    std::fs::write(&jsonc, r#"{
  // keep this comment
  "theme": "system",
  "mcp": {
    "servers": {
      "example": { "type": "local", "command": ["/bin/true"] }
    }
  }
}
"#).expect("jsonc");
    let old = r#"{"mcp":{"sheet":{"type":"remote","url":"http://127.0.0.1:9999/mcp","enabled":false,"timeout":30,"headers":{"X-Test":"yes"},"oauth":{"clientId":"sheet-client","clientSecret":"s3","callbackPort":43123,"redirectUri":"http://127.0.0.1:43123/callback"}}}}"#;
    std::fs::write(&legacy, old).expect("legacy json");
    // The old file still provides the active Sheet entry; repairing .jsonc must look like an
    // update (so the background server stays wanted and the UI offers Repair), not Missing.
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::NeedsUpdate);

    let (path, status) = install_agent(Agent::OpenCode, URL, home).expect("repair");
    assert_eq!((path.as_path(), status), (jsonc.as_path(), Installed::Updated));
    let text = std::fs::read_to_string(&jsonc).expect("repaired jsonc");
    assert!(text.contains("// keep this comment"), "{text}");
    let cfg = jsonc_value(&text);
    assert_eq!(cfg["mcp"]["servers"]["sheet"], serde_json::json!({
        "type": "remote", "url": URL, "enabled": true, "timeout": 30, "headers": { "X-Test": "yes" },
        "oauth": { "client_id": "sheet-client", "client_secret": "s3", "callback_port": 43123, "redirect_uri": "http://127.0.0.1:43123/callback" },
    }));
    assert_eq!(cfg["mcp"]["servers"]["example"]["type"], "local");
    assert_eq!(std::fs::read_to_string(&legacy).expect("legacy json"), old);
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::Current);
}

#[test]
fn opencode_repairs_jsonc_with_a_native_entry_from_the_json_sibling() {
    let h = tempfile::tempdir().expect("home");
    let home = h.path();
    let dir = home.join(".config/opencode");
    std::fs::create_dir_all(&dir).expect("opencode folder");
    let jsonc = dir.join("opencode.jsonc");
    let sibling = dir.join("opencode.json");
    std::fs::write(&jsonc, "{\n  // preferred file\n}\n").expect("jsonc");
    std::fs::write(&sibling, r#"{"mcp":{"servers":{"sheet":{"type":"remote","url":"http://127.0.0.1:9999/mcp","timeout":30,"oauth":{"client_id":"sheet-client","callback_port":43123}}}}}"#).expect("sibling");
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::NeedsUpdate);
    let (path, status) = install_agent(Agent::OpenCode, URL, home).expect("repair");
    assert_eq!((path.as_path(), status), (jsonc.as_path(), Installed::Updated));
    let text = std::fs::read_to_string(&jsonc).expect("repaired jsonc");
    assert!(text.contains("// preferred file"), "{text}");
    let cfg = jsonc_value(&text);
    assert_eq!(cfg["mcp"]["servers"]["sheet"], serde_json::json!({
        "type": "remote", "url": URL, "enabled": true, "timeout": 30,
        "oauth": { "client_id": "sheet-client", "callback_port": 43123 },
    }));
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::Current);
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
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::NeedsUpdate);
    assert!(install_agent(Agent::OpenCode, URL, home).is_ok());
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
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::NeedsUpdate);
    let (returned, status) = install_agent(Agent::OpenCode, URL, home).expect("migrate");
    assert_eq!(returned, path);
    assert_eq!(status, Installed::Updated);
    let cfg = jsonc_value(&std::fs::read_to_string(&path).expect("updated config"));
    assert_eq!(cfg["mcp"]["servers"]["sheet"], serde_json::json!({
        "type": "remote", "url": URL, "enabled": true, "timeout": 30,
        "oauth": { "client_id": "sheet-client", "client_secret": "s3", "callback_port": 43123, "redirect_uri": "http://127.0.0.1:43123/callback" },
    }));
    assert!(cfg["mcp"].get("sheet").is_none(), "legacy entry moved: {cfg}");
    assert_eq!(cfg["mcp"]["other"]["url"], "http://127.0.0.1:9999/mcp");
    assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::Current);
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
        assert_eq!(configuration(Agent::OpenCode, URL, home), Configuration::Invalid, "{bad}");
        assert!(install_agent(Agent::OpenCode, URL, home).is_err(), "{bad}");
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
    assert!(install_agent(Agent::OpenCode, URL, home).is_err());
    assert!(!json.exists(), "must not create a parallel config beside the preferred link");
    assert!(jsonc.symlink_metadata().expect("link remains").file_type().is_symlink());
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
