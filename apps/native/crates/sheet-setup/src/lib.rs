//! Connecting agents to Sheet: adding the local MCP server to each agent's own user-level
//! config, and installing the `sheet-design-guide` skill where agents look for skills.
//! Configs are rewritten atomically (write beside, then rename), and a file that cannot be read
//! is left alone with a message saying how to recover.

#![forbid(unsafe_code)]

pub mod background;
pub mod json;

use std::path::{Path, PathBuf};

use jsonc_parser::cst::{CstInputValue, CstRootNode};
use jsonc_parser::ParseOptions;

use json::Json;

pub const SKILL_NAME: &str = "sheet-design-guide";

/// Paths saved for later launches must outlive the AppImage's temporary mount.
/// Ignore APPIMAGE inherited from another app, such as a terminal.
fn appimage(exe: &Path) -> Option<PathBuf> {
    if !cfg!(target_os = "linux") || PathBuf::from(std::env::var_os("APPDIR")?).join("usr/bin/sheet") != exe {
        return None;
    }
    std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|path| path.is_absolute())
}

/// The live HTTP address or the absolute paths to the stdio executable and active library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    Http(String),
    Stdio { command: String, database: String },
}

impl Endpoint {
    /// Updates replace the app in place. Keep the path beside it, without resolving the
    /// launcher through a symlink, searching PATH or pinning a copy in the update cache.
    pub fn bundled(exe: &Path, database: &Path) -> Option<Self> {
        if !exe.is_absolute() || !database.is_absolute() || !background::stays(exe) { return None; }
        let path = appimage(exe).unwrap_or_else(|| exe.with_file_name(if cfg!(windows) { "sheet-mcp.exe" } else { "sheet-mcp" }));
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() { return None; }
        #[cfg(unix)]
        if std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 == 0 { return None; }
        let command = path.to_str().filter(|s| !s.contains(char::is_control))?;
        Some(Self::Stdio { command: command.to_owned(), database: database.to_str()?.to_owned() })
    }

    fn change(&self, exists: bool, was_stdio: bool, mut clear_empty: impl FnMut(&str) -> bool) -> Result<Installed, String> {
        if !exists { return Ok(Installed::Installed); }
        if was_stdio == matches!(self, Self::Stdio { .. }) { return Ok(Installed::Updated); }
        // Clients can write empty defaults such as Claude's "env": {}. Drop those from the
        // proposed edit on a switch, but abandon the entire edit for any custom value.
        let incompatible: &[&str] = if was_stdio {
            &["env", "env_vars", "environment", "envFile", "cwd"]
        } else {
            &["headers", "http_headers", "env_http_headers", "http_headers_helper", "bearer_token_env_var",
              "bearerTokenEnvVar", "oauth", "auth", "authProviderType", "identity"]
        };
        if let Some(key) = incompatible.iter().find(|key| !clear_empty(key)) {
            return Err(format!("the Sheet entry has a custom {key} setting. Review it before switching transports"));
        }
        Ok(Installed::Switched)
    }
}

/// Only take over a command that runs Sheet itself. A user may already have another
/// program or a wrapper configured under the same server name.
fn sheet_command<'a>(agent: Agent, command: &str, mut args: impl Iterator<Item = Option<&'a str>>) -> bool {
    let name = Path::new(command).file_name().and_then(|n| n.to_str());
    let launcher = matches!(name, Some("sheet-mcp" | "sheet-mcp.exe" | "Sheet-linux-x64.AppImage"))
        || std::env::current_exe().ok().and_then(|exe| appimage(&exe)).as_deref() == Some(Path::new(command));
    if !launcher || args.next() != Some(Some("--stdio")) {
        return false;
    }
    let mut next = args.next();
    if agent == Agent::PrimeAgent && next == Some(Some("--client=prime-agent")) {
        next = args.next();
    }
    match next {
        None => true,
        Some(Some(arg)) => arg.strip_prefix("--database=").is_some_and(|p| Path::new(p).is_absolute()) && args.next().is_none(),
        Some(None) => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    ClaudeCode,
    Codex,
    GrokBuild,
    VsCode,
    GithubCopilot,
    OpenCode,
    Antigravity,
    Pi,
    PrimeAgent,
}

impl Agent {
    pub const ALL: [Agent; 9] = [Agent::ClaudeCode, Agent::Codex, Agent::GrokBuild, Agent::VsCode, Agent::GithubCopilot, Agent::OpenCode, Agent::Antigravity, Agent::Pi, Agent::PrimeAgent];

    pub fn id(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "claude-code",
            Agent::Codex => "codex",
            Agent::GrokBuild => "grok-build",
            Agent::VsCode => "vscode",
            Agent::GithubCopilot => "github-copilot",
            Agent::OpenCode => "opencode",
            Agent::Antigravity => "antigravity",
            Agent::Pi => "pi",
            Agent::PrimeAgent => "prime-agent",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "Claude Code",
            Agent::Codex => "Codex",
            Agent::GrokBuild => "Grok Build",
            Agent::VsCode => "VS Code",
            Agent::GithubCopilot => "GitHub Copilot",
            Agent::OpenCode => "OpenCode",
            Agent::Antigravity => "Antigravity",
            Agent::Pi => "Pi",
            Agent::PrimeAgent => "Prime Agent",
        }
    }

    /// The config file this agent reads its MCP servers from. Grok Build was Cursor until
    /// November 2026; its app and its terminal client both still read Cursor's file.
    pub fn config_path(self, home: &Path) -> PathBuf {
        match self {
            Agent::ClaudeCode => home.join(".claude.json"),
            Agent::Codex => home.join(".codex").join("config.toml"),
            Agent::GrokBuild => home.join(".cursor").join("mcp.json"),
            Agent::VsCode | Agent::GithubCopilot => vscode_user_dir(home).join("mcp.json"),
            Agent::OpenCode => {
                // OpenCode V2 treats .jsonc as its native config. Editing the legacy .json
                // beside it would split the person's settings across two active files.
                let dir = home.join(".config").join("opencode");
                let jsonc = dir.join("opencode.jsonc");
                // Do not follow links here: a dangling opencode.jsonc is still the user's
                // preferred file and the atomic writer will refuse it, instead of us creating
                // a second config beside it. Other metadata errors select the preferred path
                // too, so the unreadable config is reported rather than silently bypassed.
                let jsonc_present = match std::fs::symlink_metadata(&jsonc) {
                    Ok(_) => true,
                    Err(error) => error.kind() != std::io::ErrorKind::NotFound,
                };
                if jsonc_present { jsonc } else { dir.join("opencode.json") }
            }
            Agent::Antigravity => home.join(".gemini").join("antigravity").join("mcp_config.json"),
            Agent::Pi => home.join(".pi").join("agent").join("mcp.json"),
            Agent::PrimeAgent => home.join(".prime").join("agent").join("settings.json"),
        }
    }

    // Arguments are separate values in every client. Keep the client's own environment
    // intact, even when it would otherwise select a different library.
    fn stdio_args(self, database: &str) -> Vec<String> {
        let mut args = vec!["--stdio".into()];
        if self == Self::PrimeAgent { args.push("--client=prime-agent".into()); }
        args.push(format!("--database={database}"));
        args
    }

    /// The other two clients have dedicated TOML and JSONC writers.
    fn json_entry(self, endpoint: &Endpoint) -> (&'static str, Json) {
        let key = if matches!(self, Self::VsCode | Self::GithubCopilot) { "servers" } else { "mcpServers" };
        let mut entry = Json::Object(Vec::new());
        if matches!(self, Self::ClaudeCode | Self::VsCode | Self::GithubCopilot | Self::PrimeAgent) {
            entry.set("type", Json::str(match endpoint { Endpoint::Http(_) => "http", Endpoint::Stdio { .. } => "stdio" }));
        }
        // Prime Agent's client gives no name of its own, so name it on both transports.
        match endpoint {
            Endpoint::Http(url) => match self {
                Self::PrimeAgent => entry.set("url", Json::str(&format!("{url}?client=prime-agent"))),
                Self::Antigravity => entry.set("serverUrl", Json::str(url)),
                _ => entry.set("url", Json::str(url)),
            },
            Endpoint::Stdio { command, database } => {
                let args = self.stdio_args(database);
                entry.set("command", Json::str(command));
                entry.set("args", Json::Array(args.into_iter().map(Json::String).collect()));
            }
        }
        (key, entry)
    }
}

fn vscode_user_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support").join("Code").join("User")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Roaming")).join("Code").join("User")
    } else {
        home.join(".config").join("Code").join("User")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    Installed,
    Updated,
    Switched,
    AlreadyInstalled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// The config cannot be safely updated in place.
    Unreadable { path: PathBuf, detail: String },
    WriteFailed { path: PathBuf, detail: String },
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Unreadable { path, detail } => write!(f, "Could not update {} ({detail}). The file was left untouched. Check the configuration and try again.", path.display()),
            InstallError::WriteFailed { path, detail } => write!(f, "Could not write {} ({detail}). Nothing was changed. Check the folder's permissions, then try again.", path.display()),
        }
    }
}

impl std::error::Error for InstallError {}

/// Writes beside `path`, then renames over it, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::{self, Write};
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    // Agent configs can include credentials. A repair must not widen access or
    // silently replace a symlink managed by the user's dotfiles.
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => return Err(io::Error::other("This file is a symbolic link. Update its target manually.")),
        Ok(meta) => temp.as_file().set_permissions(meta.permissions())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    temp.write_all(text.as_bytes())?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Configuration {
    Missing,
    Current,
    NeedsUpdate,
    OtherTransport,
    Invalid,
}

/// Inspect only this build's entry, even when both builds use the same transport.
/// The server name comes from the running app, independent of any address override.
pub fn configuration(server: &str, agent: Agent, endpoint: &Endpoint, home: &Path) -> Configuration {
    match planned_config(server, agent, endpoint, &agent.config_path(home)) {
        Ok((Installed::AlreadyInstalled, _)) => Configuration::Current,
        Ok((Installed::Installed, _)) => Configuration::Missing,
        Ok((Installed::Updated, _)) => Configuration::NeedsUpdate,
        Ok((Installed::Switched, _)) => Configuration::OtherTransport,
        Err(_) => Configuration::Invalid,
    }
}

pub fn install_agent(server: &str, agent: Agent, endpoint: &Endpoint, home: &Path) -> Result<(PathBuf, Installed), InstallError> {
    let path = agent.config_path(home);
    let (status, text) = planned_config(server, agent, endpoint, &path)?;
    if status != Installed::AlreadyInstalled {
        write_atomic(&path, &text).map_err(|e| InstallError::WriteFailed { path: path.clone(), detail: e.to_string() })?;
    }
    Ok((path, status))
}

fn planned_config(server: &str, agent: Agent, endpoint: &Endpoint, path: &Path) -> Result<(Installed, String), InstallError> {
    let unreadable = |detail| InstallError::Unreadable { path: path.into(), detail };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(unreadable(e.to_string())),
    };
    if agent == Agent::Codex {
        return codex_config(server, &text, endpoint).map_err(unreadable);
    }
    if agent == Agent::OpenCode {
        return opencode_config(server, &text, endpoint).map_err(unreadable);
    }
    let mut root = if text.trim().is_empty() {
        Json::Object(Vec::new())
    } else {
        Json::parse(&text).map_err(unreadable)?
    };
    if !matches!(root, Json::Object(_)) {
        return Err(unreadable("the top-level value must be an object".into()));
    }
    let (key, expected) = agent.json_entry(endpoint);
    let mut servers = root.get(key).cloned().unwrap_or_else(|| Json::Object(Vec::new()));
    let current = servers.get(server);
    let mut entry = current.cloned().unwrap_or_else(|| Json::Object(Vec::new()));
    if !matches!(servers, Json::Object(_)) || !matches!(entry, Json::Object(_)) {
        return Err(unreadable(format!("expected a server entry at {key}.{server}")));
    }
    let was_stdio = match (entry.get("command"), entry.get("args")) {
        (None, None) => false,
        (Some(Json::String(command)), Some(Json::Array(args))) if sheet_command(agent, command, args.iter().map(Json::as_str)) => true,
        _ => return Err(unreadable(format!("unrecognised command at {key}.{server}"))),
    };
    let status = endpoint.change(current.is_some(), was_stdio, |key| {
        match entry.remove(key) {
            None | Some(Json::Null) => true,
            Some(Json::Object(map)) => map.is_empty(),
            Some(Json::Array(items)) => items.is_empty(),
            _ => false,
        }
    }).map_err(unreadable)?;
    if let Json::Object(fields) = &mut entry {
        fields.retain(|(k, _)| !matches!(k.as_str(), "command" | "args" | "url" | "serverUrl" | "type") || expected.get(k).is_some());
    }
    if let Json::Object(fields) = expected {
        for (k, v) in fields {
            entry.set(&k, v);
        }
    }
    for (key, value) in [("enabled", true), ("disabled", false)] {
        if entry.get(key).is_some() {
            entry.set(key, Json::Bool(value));
        }
    }
    if current == Some(&entry) {
        return Ok((Installed::AlreadyInstalled, text));
    }
    servers.set(server, entry);
    root.set(key, servers);
    Ok((status, format!("{}\n", root.pretty())))
}

/// OpenCode V2's native config is JSONC with servers under `mcp.servers`. Its CST writer
/// changes only the Sheet entry, keeping the person's comments and formatting intact. Older
/// Sheet versions wrote directly under `mcp`. Only migrate the matching server name.
fn jsonc_options() -> ParseOptions {
    ParseOptions {
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
        ..ParseOptions::default()
    }
}

fn opencode_config(server: &str, text: &str, endpoint: &Endpoint) -> Result<(Installed, String), String> {
    use serde_json::{Value, json};
    let fresh = text.trim().is_empty();
    let root = CstRootNode::parse(if fresh { "{}" } else { text }, &jsonc_options()).map_err(|e| e.to_string())?;
    let root_obj = root.object_value().ok_or_else(|| "the top-level value must be an object".to_owned())?;
    if fresh {
        root_obj.append("$schema", CstInputValue::from("https://opencode.ai/config.json"));
    }
    let mcp = match root_obj.get("mcp") {
        Some(prop) => prop.object_value().ok_or_else(|| "expected an object at mcp".to_owned())?,
        None => root_obj.append("mcp", CstInputValue::Object(Vec::new()))
            .object_value().ok_or_else(|| "expected an object at mcp".to_owned())?,
    };
    let legacy = mcp.get(server);
    let servers = match mcp.get("servers") {
        Some(prop) => Some(prop.object_value().ok_or_else(|| "expected a server map at mcp.servers".to_owned())?),
        None => None,
    };
    let target = servers.as_ref().and_then(|servers| servers.get(server));
    if target.is_some() && legacy.is_some() {
        return Err(format!("both mcp.{server} and mcp.servers.{server} exist. Remove the old mcp.{server} entry before connecting Sheet."));
    }
    let (current, from_legacy) = if target.is_some() {
        (target.as_ref().and_then(|prop| prop.to_serde_value()), false)
    } else {
        (legacy.as_ref().and_then(|prop| prop.to_serde_value()), legacy.is_some())
    };
    let mut fields = match current {
        Some(Value::Object(fields)) => fields,
        Some(_) => return Err(format!("expected a server entry at mcp.servers.{server}")),
        None => serde_json::Map::new(),
    };
    let was_stdio = match fields.get("command") {
        None => false,
        Some(Value::Array(command)) if fields.get("type").and_then(Value::as_str) == Some("local")
            && command.split_first().is_some_and(|(exe, args)| exe.as_str().is_some_and(|exe|
                sheet_command(Agent::OpenCode, exe, args.iter().map(Value::as_str)))) => true,
        _ => return Err(format!("unrecognised command at mcp.servers.{server}")),
    };
    let before = fields.clone();
    let status = endpoint.change(target.is_some() || from_legacy, was_stdio, |key| {
        match fields.remove(key) {
            None | Some(Value::Null) => true,
            Some(Value::Object(map)) => map.is_empty(),
            Some(Value::Bool(false)) if key == "oauth" => true,
            _ => false,
        }
    })?;
    if from_legacy {
        normalize_legacy_oauth(&mut fields);
    }
    if let Some(disabled) = fields.get_mut("disabled") { *disabled = Value::Bool(false); }
    match endpoint {
        Endpoint::Http(url) => {
            fields.remove("command");
            fields.insert("type".into(), json!("remote"));
            fields.insert("url".into(), json!(url));
            fields.insert("enabled".into(), json!(true));
        }
        Endpoint::Stdio { command, database } => {
            fields.remove("url");
            // OpenCode's native local server is enabled by default.
            fields.remove("enabled");
            fields.insert("type".into(), json!("local"));
            let mut argv = vec![command.clone()];
            argv.extend(Agent::OpenCode.stdio_args(database));
            fields.insert("command".into(), json!(argv));
        }
    }
    if target.is_some() && before == fields {
        return Ok((Installed::AlreadyInstalled, text.to_owned()));
    }
    let servers = match servers {
        Some(servers) => servers,
        None => mcp.append("servers", CstInputValue::Object(Vec::new()))
            .object_value().ok_or_else(|| "expected a server map at mcp.servers".to_owned())?,
    };
    match servers.get(server) {
        Some(prop) => {
            // Update only the changed fields of an existing entry. Replacing the whole value
            // would discard comments inside it, including on options this repair keeps intact.
            let object = prop.object_value().ok_or_else(|| format!("expected an object at mcp.servers.{server}"))?;
            for key in before.keys().filter(|k| !fields.contains_key(*k)) {
                if let Some(field) = object.get(key) { field.remove(); }
            }
            for (key, value) in &fields {
                match object.get(key) {
                    Some(field) if field.to_serde_value().as_ref() == Some(value) => {}
                    Some(field) => field.set_value(cst_input(value)),
                    None => { object.append(key, cst_input(value)); }
                }
            }
        }
        None => { servers.append(server, cst_input(&Value::Object(fields))); }
    }
    if let Some(prop) = legacy {
        prop.remove();
    }
    let mut out = root.to_string();
    if !out.ends_with('\n') { out.push('\n'); }
    Ok((status, out))
}

/// The legacy remote shape used camelCase OAuth keys; V2's native shape uses snake_case.
fn normalize_legacy_oauth(fields: &mut serde_json::Map<String, serde_json::Value>) {
    let Some(serde_json::Value::Object(oauth)) = fields.get_mut("oauth") else { return };
    for (old, new) in [
        ("clientId", "client_id"),
        ("clientSecret", "client_secret"),
        ("callbackPort", "callback_port"),
        ("redirectUri", "redirect_uri"),
    ] {
        if let Some(value) = oauth.remove(old) {
            oauth.entry(new.to_owned()).or_insert(value);
        }
    }
}

fn cst_input(value: &serde_json::Value) -> CstInputValue {
    match value {
        serde_json::Value::Null => CstInputValue::Null,
        serde_json::Value::Bool(value) => CstInputValue::Bool(*value),
        serde_json::Value::Number(value) => CstInputValue::Number(value.to_string()),
        serde_json::Value::String(value) => CstInputValue::String(value.clone()),
        serde_json::Value::Array(values) => CstInputValue::Array(values.iter().map(cst_input).collect()),
        serde_json::Value::Object(fields) => CstInputValue::Object(fields.iter().map(|(key, value)| (key.clone(), cst_input(value))).collect()),
    }
}

fn codex_config(server: &str, text: &str, endpoint: &Endpoint) -> Result<(Installed, String), String> {
    use toml_edit::{Array, DocumentMut, Item, Table, Value};
    let mut doc = text.parse::<DocumentMut>().map_err(|e| e.message().to_owned())?;
    let mut parent = Table::new();
    parent.set_implicit(true);
    let servers = doc.entry("mcp_servers").or_insert(Item::Table(parent)).as_table_like_mut()
        .ok_or("mcp_servers must be a table")?;
    let existing = servers.contains_key(server);
    let sheet = servers.entry(server).or_insert(Item::Table(Table::new())).as_table_like_mut()
        .ok_or_else(|| format!("mcp_servers.{server} must be a table"))?;
    let was_stdio = match (sheet.get("command"), sheet.get("args")) {
        (None, None) => false,
        (Some(command), Some(args)) if command.as_str().zip(args.as_array()).is_some_and(|(exe, args)| {
            sheet_command(Agent::Codex, exe, args.iter().map(Value::as_str))
        }) => true,
        _ => return Err(format!("unrecognised command at mcp_servers.{server}")),
    };
    let status = endpoint.change(existing, was_stdio, |key| {
        sheet.remove(key).is_none_or(|v| v.as_table_like().is_some_and(|t| t.is_empty())
            || v.as_array().is_some_and(Array::is_empty))
    })?;
    let mut changed = false;
    let mut expected = match endpoint {
        Endpoint::Http(url) => {
            changed |= sheet.remove("command").is_some();
            changed |= sheet.remove("args").is_some();
            vec![("url", Value::from(url.as_str()))]
        }
        Endpoint::Stdio { command, database } => {
            changed |= sheet.remove("url").is_some();
            let args = Agent::Codex.stdio_args(database);
            vec![("command", Value::from(command.as_str())), ("args", Value::Array(Array::from_iter(args)))]
        }
    };
    for (key, value) in [("enabled", true), ("disabled", false)] {
        if sheet.contains_key(key) { expected.push((key, Value::from(value))); }
    }
    for (key, value) in expected {
        match sheet.get_mut(key) {
            Some(item) => {
                let old = item.as_value_mut().ok_or_else(|| format!("invalid mcp_servers.{server}.{key}"))?;
                if match &value {
                    Value::String(s) => old.as_str() == Some(s.value()),
                    Value::Boolean(b) => old.as_bool() == Some(*b.value()),
                    Value::Array(a) => old.as_array().is_some_and(|v| v.iter().map(Value::as_str).eq(a.iter().map(Value::as_str))),
                    _ => false,
                } {
                    continue;
                }
                let decor = old.decor().clone();
                *old = value;
                *old.decor_mut() = decor;
            }
            None => { sheet.insert(key, Item::Value(value)); }
        }
        changed = true;
    }
    if !changed {
        return Ok((Installed::AlreadyInstalled, text.to_owned()));
    }
    Ok((status, doc.to_string()))
}

/// The skill's files, embedded so the app can install it without the repository.
pub const SKILL_FILES: &[(&str, &str)] = &[
    ("SKILL.md", include_str!("../../../../../skills/sheet-design-guide/SKILL.md")),
    ("agents/openai.yaml", include_str!("../../../../../skills/sheet-design-guide/agents/openai.yaml")),
    ("references/design-craft.md", include_str!("../../../../../skills/sheet-design-guide/references/design-craft.md")),
    ("references/assets-and-exports.md", include_str!("../../../../../skills/sheet-design-guide/references/assets-and-exports.md")),
    ("references/mcp-tools.md", include_str!("../../../../../skills/sheet-design-guide/references/mcp-tools.md")),
    ("references/mcp-tools.json", include_str!("../../sheet-server/src/tools.json")),
    ("references/native-workflows.md", include_str!("../../../../../skills/sheet-design-guide/references/native-workflows.md")),
    ("references/prototypes.md", include_str!("../../../../../skills/sheet-design-guide/references/prototypes.md")),
    ("references/tool-workflows.md", include_str!("../../../../../skills/sheet-design-guide/references/tool-workflows.md")),
    ("references/web-authoring.md", include_str!("../../../../../skills/sheet-design-guide/references/web-authoring.md")),
    ("references/web-schema.md", include_str!("../../../../../skills/sheet-design-guide/references/web-schema.md")),
    ("references/worked-examples.md", include_str!("../../../../../skills/sheet-design-guide/references/worked-examples.md")),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillStatus {
    Installed,
    Updated { backup: Option<PathBuf> },
    Unchanged,
    /// The tool is not on this machine.
    Skipped,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillResult {
    pub label: &'static str,
    pub path: PathBuf,
    pub status: SkillStatus,
}

fn skill_targets(home: &Path) -> impl Iterator<Item = (&'static str, PathBuf, bool)> {
    [
        ("Shared agents folder (Codex, OpenCode, Copilot, Grok Build, Pi, Prime Agent)", home.join(".agents").join("skills"), None),
        ("Claude Code", home.join(".claude").join("skills"), Some(home.join(".claude"))),
        ("Grok Build", home.join(".cursor").join("skills"), Some(home.join(".cursor"))),
        ("Codex", home.join(".codex").join("skills"), Some(home.join(".codex"))),
        ("OpenCode", home.join(".config").join("opencode").join("skills"), Some(home.join(".config").join("opencode"))),
        ("Copilot", home.join(".copilot").join("skills"), Some(home.join(".copilot"))),
        ("Antigravity", home.join(".gemini").join("antigravity").join("skills"), Some(home.join(".gemini").join("antigravity"))),
    ].into_iter().map(|(label, dir, requires)| (label, dir.join(SKILL_NAME), requires.is_none_or(|r| r.is_dir())))
}

/// Only managed files with different contents need review. Other files are never touched.
pub fn skill_changes(home: &Path) -> Vec<PathBuf> {
    let mut changes = Vec::new();
    for (_, path, available) in skill_targets(home) {
        if available && let Ok(plan) = skill_plan(&path) {
            changes.extend(plan.into_iter().filter(|f| f.replaces).map(|f| path.join(f.name)));
        }
    }
    changes
}

struct GuideFile {
    name: &'static str,
    content: &'static str,
    replaces: bool,
}

fn skill_plan(path: &Path) -> std::io::Result<Vec<GuideFile>> {
    use std::{fs, io};
    let mut plan = Vec::new();
    for &(name, content) in SKILL_FILES {
        let mut target = path.to_owned();
        for part in Path::new(name).components() {
            if target.is_symlink() {
                return Err(io::Error::other(format!("{} is a symlink", target.display())));
            }
            target.push(part);
        }
        let replaces = match fs::symlink_metadata(&target) {
            Ok(m) if !m.is_file() => return Err(io::Error::other(format!("{} is not a regular file", target.display()))),
            Ok(_) if fs::read(&target)? == content.as_bytes() => continue,
            Ok(_) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e),
        };
        plan.push(GuideFile { name, content, replaces });
    }
    Ok(plan)
}

fn install_guide(path: &Path) -> std::io::Result<SkillStatus> {
    use std::{fs, io};
    let plan = skill_plan(path)?;
    if plan.is_empty() {
        return Ok(SkillStatus::Unchanged);
    }
    let dir = path.parent().ok_or_else(|| io::Error::other("missing skills folder"))?;
    fs::create_dir_all(dir)?;
    let stage = tempfile::Builder::new().prefix(".sheet-stage-").tempdir_in(dir)?;
    // Keep backups outside skill discovery, so a saved SKILL.md cannot be loaded twice.
    let backup = if plan.iter().any(|f| f.replaces) {
        let owner = dir.parent().ok_or_else(|| io::Error::other("missing agent folder"))?;
        Some(tempfile::Builder::new().prefix("sheet-guide-backup-").tempdir_in(owner)?)
    } else { None };
    for file in &plan {
        write_atomic(&stage.path().join(file.name), file.content)?;
        if file.replaces && let Some(saved) = &backup {
            let copy = saved.path().join(file.name);
            if let Some(parent) = copy.parent() { fs::create_dir_all(parent)?; }
            fs::copy(path.join(file.name), copy)?;
        }
    }
    if !path.exists() {
        fs::rename(stage.path(), path)?;
        return Ok(SkillStatus::Installed);
    }
    for file in &plan {
        if let Some(parent) = path.join(file.name).parent() { fs::create_dir_all(parent)?; }
    }
    for (index, file) in plan.iter().enumerate() {
        if let Err(e) = fs::rename(stage.path().join(file.name), path.join(file.name)) {
            let mut failed = Vec::new();
            for old in plan[..index].iter().rev() {
                let dst = path.join(old.name);
                let restored = match &backup {
                    Some(saved) if old.replaces => fs::copy(saved.path().join(old.name), dst).map(|_| ()),
                    _ => fs::remove_file(dst),
                };
                if restored.is_err() { failed.push(old.name); }
            }
            if !failed.is_empty() {
                let saved = backup.map(|b| format!(" Originals saved in {}.", b.keep().display())).unwrap_or_default();
                return Err(io::Error::other(format!("{e}. Check {} after recovery.{saved}", failed.join(", "))));
            }
            return Err(e);
        }
    }
    Ok(SkillStatus::Updated { backup: backup.map(tempfile::TempDir::keep) })
}

pub fn install_skill(home: &Path) -> Vec<SkillResult> {
    skill_targets(home).map(|(label, path, available)| {
        let status = if available {
            install_guide(&path).unwrap_or_else(|e| SkillStatus::Failed(format!("Could not update {} ({e}). Check the listed path and try again.", path.display())))
        } else {
            SkillStatus::Skipped
        };
        SkillResult { label, path, status }
    }).collect()
}

#[cfg(test)]
mod tests;
