use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::{Event, Input, Models, Provider, protocol};
use serde_json::{Value, json};
use sheet_setup::Endpoint;

pub(super) struct Client {
    pub sender: Sender<Input>,
    pub incoming: Receiver<Input>,
    pub output: Sender<Event>,
    pub wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

struct Agent(Child);
impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn describe(e: std::io::Error) -> String {
    e.to_string()
}

// Separate pipe workers keep closing and cancellation responsive even when
// the agent hangs while reading a large attachment or writing a partial line.
fn pipes(child: &mut Child, sender: Sender<Input>) -> Result<Sender<Value>, String> {
    let mut stdin = child.stdin.take().ok_or("Missing ACP stdin")?;
    let stdout = child.stdout.take().ok_or("Missing ACP stdout")?;
    let (writer, writes) = mpsc::channel::<Value>();
    let errors = sender.clone();
    std::thread::Builder::new()
        .name("acp-in".into())
        .spawn(move || {
            for v in writes {
                let mut line = v.to_string();
                line.push('\n');
                if let Err(e) = stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush()) {
                    let _ = errors.send(Input::Exit(e.to_string()));
                    break;
                }
            }
        })
        .map_err(describe)?;
    std::thread::Builder::new()
        .name("acp-out".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            const LIMIT: u64 = 32 * 1024 * 1024;
            let error = loop {
                line.clear();
                match reader.by_ref().take(LIMIT).read_until(b'\n', &mut line) {
                    Ok(0) => break "Agent disconnected".into(),
                    Ok(n) if n as u64 >= LIMIT => break "ACP message exceeded 32 MiB".into(),
                    Err(e) => break e.to_string(),
                    _ => {}
                }
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                match serde_json::from_slice(&line) {
                    Ok(v) => {
                        if sender.send(Input::Message(v)).is_err() {
                            return;
                        }
                    }
                    Err(e) => break format!("Invalid ACP message ({e})"),
                }
            };
            let _ = sender.send(Input::Exit(error));
        })
        .map_err(describe)?;
    Ok(writer)
}

enum Pending {
    Initialize,
    New,
    Model(String),
    Effort(String),
    Prompt,
    Idle,
}

impl Client {
    pub fn emit(&self, event: Event) -> Result<(), String> {
        self.output.send(event).map_err(|_| "Closed".to_owned())?;
        if let Some(wake) = &self.wake {
            wake();
        }
        Ok(())
    }

    pub fn run(
        &self,
        provider: Provider,
        project: Option<PathBuf>,
        name: String,
        endpoint: Endpoint,
        identity: String,
    ) -> Result<(), String> {
        // A library design has no project. Never expose the app data directory
        // or an unrelated project as the agent's default workspace.
        let scratch = if project.is_none() {
            Some(tempfile::tempdir().map_err(describe)?)
        } else {
            None
        };
        let cwd = project
            .as_deref()
            .or_else(|| scratch.as_ref().map(|d| d.path()))
            .ok_or("Missing working directory")?;
        let mut command = Command::new(&provider.executable);
        command
            .args(provider.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(dir) = provider.executable.parent() {
            let path = std::env::var_os("PATH").unwrap_or_default();
            if let Ok(path) = std::env::join_paths(
                std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&path)),
            ) {
                command.env("PATH", path);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = Agent(command.spawn().map_err(describe)?);
        let writer = pipes(&mut child.0, self.sender.clone())?;
        let send = |v| writer.send(v).map_err(|_| "Agent disconnected".to_owned());
        let request = |id: u64, method: &str, params: Value| {
            send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
        };
        let emit = |ev| self.emit(ev);
        let mut session = String::new();
        let mut models = Models::default();
        let mut images = false;
        let mut resources = false;
        let mut id = 1;
        let mut pending = Pending::Initialize;
        let mut cancelling = false;
        let timeout = || Some(Instant::now() + Duration::from_secs(60));
        let mut deadline = timeout();
        request(
            id,
            "initialize",
            json!({"protocolVersion":1,"clientCapabilities":{},
            "clientInfo":{"name":"sheet","version":env!("CARGO_PKG_VERSION")}}),
        )?;
        loop {
            let input = match deadline {
                Some(at) => {
                    let wait = at
                        .checked_duration_since(Instant::now())
                        .ok_or("Agent timed out")?;
                    self.incoming
                        .recv_timeout(wait)
                        .map_err(|_| "Agent timed out")?
                }
                None => self.incoming.recv().map_err(|_| "Agent disconnected")?,
            };
            match input {
                Input::Exit(msg) => return Err(msg),
                Input::Close => return Ok(()),
                Input::Prompt(blocks) if matches!(pending, Pending::Idle) => {
                    id += 1;
                    pending = Pending::Prompt;
                    request(
                        id,
                        "session/prompt",
                        json!({"sessionId":session,"prompt":blocks}),
                    )?;
                }
                Input::Model(value) if matches!(pending, Pending::Idle) => {
                    id += 1;
                    deadline = timeout();
                    if let Some(config) = &models.config {
                        request(
                            id,
                            "session/set_config_option",
                            json!({"sessionId":session,"configId":config,"value":value}),
                        )?;
                    } else {
                        request(
                            id,
                            "session/set_model",
                            json!({"sessionId":session,"modelId":value}),
                        )?;
                    }
                    pending = Pending::Model(value);
                }
                Input::Effort(value) if matches!(pending, Pending::Idle) => {
                    let Some(option) = models
                        .effort
                        .as_ref()
                        .filter(|o| o.choices.iter().any(|(id, _)| id == &value))
                    else {
                        emit(Event::Configured(models.clone()))?;
                        continue;
                    };
                    id += 1;
                    deadline = timeout();
                    request(
                        id,
                        "session/set_config_option",
                        json!({"sessionId":session,"configId":option.id,"value":value}),
                    )?;
                    pending = Pending::Effort(value);
                }
                Input::Permission(key, option) => {
                    let outcome = match option {
                        Some(value) => json!({"outcome":"selected","optionId":value}),
                        None => json!({"outcome":"cancelled"}),
                    };
                    send(json!({"jsonrpc":"2.0","id":key,"result":{"outcome":outcome}}))?;
                }
                Input::Cancel if matches!(pending, Pending::Prompt) => {
                    cancelling = true;
                    deadline = Some(Instant::now() + Duration::from_secs(5));
                    send(
                        json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}),
                    )?;
                }
                Input::Message(v) => {
                    let p = &v["params"];
                    if let Some(method) = v["method"].as_str() {
                        let ours = !session.is_empty() && p["sessionId"] == session;
                        if let Some(key) = v.get("id") {
                            if method == "session/request_permission" && ours && !cancelling {
                                emit(Event::Permission(protocol::permission(key.clone(), p)))?;
                            } else if method == "session/request_permission" {
                                send(
                                    json!({"jsonrpc":"2.0","id":key,"result":{"outcome":{"outcome":"cancelled"}}}),
                                )?;
                            } else {
                                send(
                                    json!({"jsonrpc":"2.0","id":key,"error":{"code":-32601,"message":"Unsupported client method"}}),
                                )?;
                            }
                        } else if method == "session/update"
                            && ours
                            && !cancelling
                            && let Some(event) = protocol::update(&p["update"])
                        {
                            if let Event::Models(m) = &event {
                                models = m.clone();
                                // A provider can publish the new selector before
                                // acknowledging the request. Keep Send disabled.
                                if matches!(pending, Pending::Model(_) | Pending::Effort(_)) {
                                    continue;
                                }
                            }
                            if matches!(event, Event::Models(_))
                                || matches!(pending, Pending::Prompt)
                            {
                                emit(event)?;
                            }
                        }
                        continue;
                    }
                    if v["id"] != id {
                        continue;
                    }
                    if let Some(error) = v.get("error").filter(|_| !cancelling) {
                        if matches!(pending, Pending::Model(_) | Pending::Effort(_)) {
                            pending = Pending::Idle;
                            deadline = None;
                            emit(Event::ConfigError(
                                error["message"]
                                    .as_str()
                                    .unwrap_or("Could not change this option.")
                                    .to_owned(),
                            ))?;
                            continue;
                        }
                        return Err(error["message"]
                            .as_str()
                            .unwrap_or("ACP request failed")
                            .to_owned());
                    }
                    let result = &v["result"];
                    deadline = None;
                    match std::mem::replace(&mut pending, Pending::Idle) {
                        Pending::Initialize => {
                            if result["protocolVersion"] != 1 {
                                return Err("Agent does not support ACP v1".into());
                            }
                            let caps = &result["agentCapabilities"];
                            images = caps["promptCapabilities"]["image"] == true;
                            resources = caps["promptCapabilities"]["embeddedContext"] == true;
                            let servers = protocol::server(
                                &name,
                                &endpoint,
                                &identity,
                                caps["mcpCapabilities"]["http"] == true,
                            );
                            if servers.is_empty() {
                                return Err("This agent cannot connect to Sheet over HTTP. Choose Stdio in Settings → Agents and set up this agent again.".into());
                            }
                            pending = Pending::New;
                            deadline = timeout();
                            id += 1;
                            request(id, "session/new", json!({"cwd":cwd,"mcpServers":servers}))?;
                        }
                        Pending::New => {
                            session = result["sessionId"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .ok_or("Missing ACP session ID")?
                                .to_owned();
                            models = protocol::models(result).unwrap_or_default();
                            emit(Event::Models(models.clone()))?;
                            emit(Event::Ready { images, resources })?;
                        }
                        Pending::Model(value) => {
                            models.current = value;
                            if let Some(options) = protocol::models(result) {
                                models = options;
                            }
                            emit(Event::Configured(models.clone()))?;
                        }
                        Pending::Effort(value) => {
                            if let Some(opt) = &mut models.effort {
                                opt.current = value;
                            }
                            if let Some(options) = protocol::models(result) {
                                models = options;
                            }
                            emit(Event::Configured(models.clone()))?;
                        }
                        Pending::Prompt => {
                            let reason = if cancelling {
                                "cancelled"
                            } else {
                                result["stopReason"].as_str().unwrap_or("unknown")
                            };
                            cancelling = false;
                            emit(Event::Finished(reason.to_owned()))?;
                        }
                        Pending::Idle => {}
                    }
                }
                // The provider can finish while the Stop press is in flight.
                Input::Cancel => {}
                _ => return Err("Agent is busy".into()),
            }
        }
    }
}
