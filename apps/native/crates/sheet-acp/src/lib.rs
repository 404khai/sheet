//! A local ACP v1 process per conversation. No login, installation, or shell
//! expansion here. The selected agent owns credentials and its tool sandbox.
#![forbid(unsafe_code)]

mod process;
mod protocol;
#[cfg(test)]
mod tests;

use serde_json::Value;
use sheet_setup::{Agent, Endpoint};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Clone, Debug)]
pub struct Provider {
    pub agent: Agent,
    pub executable: PathBuf,
    args: &'static [&'static str],
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}

fn find(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    let extensions: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    dirs.iter().filter(|dir| dir.is_absolute()).find_map(|dir| {
        extensions
            .iter()
            .map(|ext| dir.join(format!("{name}{ext}")))
            .find(|p| executable(p))
    })
}

/// GUI launches (especially Finder) often have a shorter PATH than a terminal.
pub fn discover(home: &Path) -> Vec<Provider> {
    let mut dirs: Vec<_> = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .collect();
    if cfg!(windows) {
        dirs.push(home.join("AppData/Roaming/npm"));
    } else {
        dirs.extend([
            "/opt/homebrew/bin".into(),
            "/usr/local/bin".into(),
            home.join(".local/bin"),
            home.join(".opencode/bin"),
            home.join(".bun/bin"),
            home.join(".cargo/bin"),
        ]);
    }
    let commands: &[(Agent, &str, &[&str])] = &[
        (Agent::ClaudeCode, "claude-agent-acp", &[]),
        (Agent::Codex, "codex-acp", &[]),
        (Agent::OpenCode, "opencode", &["acp"]),
        (Agent::GithubCopilot, "copilot", &["--acp", "--stdio"]),
        (Agent::GrokBuild, "grok", &["agent", "stdio"]),
        (Agent::Antigravity, "agy", &["acp"]),
        (Agent::Pi, "pi-acp", &[]),
    ];
    commands
        .iter()
        .filter_map(|&(agent, name, args)| {
            Some(Provider {
                agent,
                executable: find(&dirs, name)?,
                args,
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effort {
    pub id: String,
    pub current: String,
    pub choices: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Models {
    pub effort: Option<Effort>,
    pub current: String,
    pub choices: Vec<(String, String)>,
    config: Option<String>,
}

#[derive(Debug)]
pub struct Permission {
    pub id: Value,
    pub title: String,
    pub detail: String,
    pub options: Vec<PermissionOption>,
}

#[derive(Debug)]
pub struct PermissionOption {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug)]
pub struct FileEdit {
    pub path: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug)]
pub struct Tool {
    pub id: String,
    pub title: Option<String>,
    pub status: Option<String>,
    pub files: Vec<FileEdit>,
}

#[derive(Debug)]
pub enum Event {
    Ready { images: bool, resources: bool },
    Models(Models),
    Configured(Models),
    ConfigError(String),
    Text(String),
    Tool(Tool),
    Permission(Permission),
    Finished(String),
    Failed(String),
}

enum Input {
    Message(Value),
    Exit(String),
    Prompt(Vec<Value>),
    Model(String),
    Effort(String),
    Permission(Value, Option<String>),
    Cancel,
    Close,
}

pub struct Session {
    input: Sender<Input>,
    events: Receiver<Event>,
}

impl Session {
    pub fn start(
        provider: Provider,
        project: Option<PathBuf>,
        name: &str,
        endpoint: Endpoint,
        chat: &str,
        wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    ) -> std::io::Result<Self> {
        let (input, incoming) = mpsc::channel();
        let (output, events) = mpsc::channel();
        let sender = input.clone();
        let name = name.to_owned();
        let identity = format!("{}.{chat}", provider.agent.id());
        std::thread::Builder::new()
            .name("sheet-acp".into())
            .spawn(move || {
                let client = process::Client {
                    sender,
                    incoming,
                    output,
                    wake,
                };
                if let Err(message) = client.run(provider, project, name, endpoint, identity) {
                    let _ = client.emit(Event::Failed(message));
                }
            })?;
        Ok(Self { input, events })
    }

    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        self.events.try_iter()
    }
    pub fn prompt(&self, blocks: Vec<Value>) {
        let _ = self.input.send(Input::Prompt(blocks));
    }
    pub fn model(&self, id: String) {
        let _ = self.input.send(Input::Model(id));
    }
    pub fn effort(&self, value: String) {
        let _ = self.input.send(Input::Effort(value));
    }
    pub fn answer(&self, id: Value, option: Option<String>) {
        let _ = self.input.send(Input::Permission(id, option));
    }
    pub fn cancel(&self) {
        let _ = self.input.send(Input::Cancel);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Close);
    }
}
