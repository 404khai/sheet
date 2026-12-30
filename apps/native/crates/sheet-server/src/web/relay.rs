use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use flate2::{Compression, write::GzEncoder};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

use super::*;

pub const HOST: &str = "web.usesheet.xyz";
/// Parts of copies that may be on their way at once, 256 KB in all. A page's answer waits behind no more.
const UNANSWERED: usize = 4;
const TIMEOUT: Duration = Duration::from_secs(15);
type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
type Failure = Box<dyn std::error::Error>;

pub(super) fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

pub fn device_id(db: &Db) -> Result<String, String> {
    db.web_secret(&random_key()?).map(|key| digest(&key)).map_err(|e| e.to_string())
}

impl Web {
    /// Production has no hosted relay. Only a debug build explicitly pointed
    /// at a local Wrangler instance may start the connection loop.
    pub fn relay_enabled() -> bool {
        cfg!(debug_assertions) && option_env!("SHEET_LOCAL_RELAY") == Some("1")
    }

    pub fn hosted(path: &Path) -> Result<Self, String> {
        if !Self::relay_enabled() {
            return Err("The hosted web relay is disabled. Use the desktop app.".into());
        }
        let web = Self::start(path, HOST.into(), 0)?;
        let db = Db::open_worker(path).map_err(|e| e.to_string())?;
        let secret = db.web_secret(&random_key()?).map_err(|e| e.to_string())?;
        let addr = web.server.server_addr().to_ip().ok_or("Could not find the web listener. Restart Sheet.")?;
        let state = web.state.clone();
        std::thread::Builder::new().name("sheet-relay".into()).spawn(move || {
            let mut retry = 1;
            while !state.stopped.load(Ordering::Acquire) {
                if let Ok(socket) = connect(&secret) {
                    retry = 1;
                    state.online.store(true, Ordering::Release);
                    let _ = state.serve(socket, addr);
                    if let Some(code) = lock(&state.code).as_mut() { code.disconnected(); }
                    state.online.store(false, Ordering::Release);
                    state.wake_pairing();
                }
                let code = lock(&state.code);
                if state.stopped.load(Ordering::Acquire) { break; }
                let delay = if code.is_some() { retry.min(4) } else { retry };
                drop(state.code_changed.wait_timeout(code, Duration::from_secs(delay)));
                retry = (retry * 2).min(15);
            }
        }).map_err(|_| "Could not start the web connection. Close other apps and try again.")?;
        Ok(web)
    }

    pub fn online(&self) -> bool {
        self.host() != HOST || self.state.online.load(Ordering::Acquire)
    }
}

fn connect(secret: &str) -> Result<Socket, Failure> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, 8790));
    let mut request = format!("ws://{addr}/connect").into_client_request()?;
    request.headers_mut().insert("Authorization", format!("Bearer {secret}").parse()?);
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.set_nodelay(true)?;
    let (socket, _) = tungstenite::client_tls(request, stream)?;
    Ok(socket)
}

#[derive(Deserialize)]
struct RequestHead {
    id: u32,
    path: String,
    method: String,
    auth: String,
    image: String,
    /// The version the relay holds of the picture that is asked for.
    #[serde(default)]
    have: String,
    guest: String,
    #[serde(default)]
    stream: String,
    replay: Option<Replay>,
    /// The relay passes a compressed answer on as it is.
    #[serde(default)]
    gzip: bool,
    #[serde(skip)]
    too_large: bool,
    #[serde(skip)]
    bytes: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Replay {
    pub(super) browser_id: String,
    pub(super) accepted_at: i64,
    pub(super) seq: i64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Incoming {
    Mirror {
        mirror: bool,
        #[serde(default)]
        parts: bool,
        #[serde(default)]
        settlements: bool,
        #[serde(default)]
        have: HashMap<String, String>,
        #[serde(default)]
        receipts: HashMap<String, i64>,
        #[serde(default)]
        room: usize,
    },
    Stored { stored: HashMap<String, String>, room: usize, #[serde(default)] settlement: u64 },
    Ended { ended: Vec<String> },
    Ack { ack: usize },
    Removal { removed: String },
    Code { registered: String },
    Conflict { conflict: bool, register: Option<String> },
    Request(RequestHead),
    Ready { id: u32, ready: bool },
    Cancel { id: u32, cancel: bool },
}

enum Out {
    Send(Message),
    End(u32, bool),
}

struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) { self.0.store(true, Ordering::Release); }
}

impl State {
    fn roster(&self, previous: &mut Vec<(Arc<Browser>, bool)>) -> Option<Message> {
        let now = sheet_db::now_ms();
        let browsers = lock(&self.browsers);
        let current = browsers.iter().filter_map(|browser| {
            let live = now < browser.expires_at();
            (live || browser.sync && now - sheet_db::PairedBrowser::REPLAY_MS < browser.expires_at()).then_some((browser, live))
        });
        if current.clone().map(|(b, live)| (&b.id, live)).eq(previous.iter().map(|(b, live)| (&b.id, *live))) {
            return None;
        }
        previous.clear();
        previous.extend(current.map(|(b, live)| (b.clone(), live)));
        drop(browsers);
        Some(self.roster_message(previous))
    }

    fn roster_message(&self, browsers: &[(Arc<Browser>, bool)]) -> Message {
        let pending = Db::open_worker(&self.path).and_then(|db| db.pending_web_removal()).ok().flatten();
        let browsers: Vec<_> = browsers.iter().map(|(b, live)| {
            let mut entry = json!({"id": b.id, "expiresAt": b.expires_at(), "sync": b.sync});
            if b.sync && *live {
                entry["hash"] = b.hex().into();
            }
            entry
        }).collect();
        Message::text(json!({"sync": 1, "browsers": browsers, "pendingRemoval": pending, "mirrorVersion": 1, "parts": 1, "receipts": 1, "logOut": 1}).to_string())
    }

    fn serve(self: &Arc<Self>, mut socket: Socket, addr: SocketAddr) -> Result<(), Failure> {
        let agent = ureq::AgentBuilder::new().redirects(0).try_proxy_from_env(false)
            .timeout_connect(TIMEOUT).timeout_read(Duration::from_secs(90)).timeout_write(TIMEOUT).build();
        let (send, receive) = sync_channel(128);
        // The copies on their way to the cloud, and the parts of them it has not answered yet.
        let mut mirror: Option<(Running, Receiver<snapshot::Copy>, std::sync::mpsc::Sender<snapshot::Stored>)> = None;
        let mut unanswered = 0;
        let mut uploads = HashMap::<u32, RequestHead>::new();
        let mut running = HashMap::<u32, Running>::new();
        let mut announced = None;
        let mut roster = Vec::new();
        socket.send(self.roster(&mut roster).unwrap_or_else(|| self.roster_message(&[])))?;
        let mut ping = Instant::now();
        let mut heard = ping;
        let mut timeout = None;
        while !self.stopped.load(Ordering::Acquire) && heard.elapsed() < TIMEOUT * 3 {
            if ping.elapsed() >= TIMEOUT {
                socket.send(Message::text("ping"))?;
                ping = Instant::now();
            }
            let (pairing, registration) = {
                let mut code = lock(&self.code);
                (code.is_some(), code.as_mut().and_then(pair::Code::registration))
            };
            if let Some(hash) = registration {
                socket.send(Message::text(json!({"register": hash}).to_string()))?;
                announced = Some(hash);
            }
            let batch: Vec<_> = receive.try_iter().take(128).collect();
            if let Some(frame) = self.roster(&mut roster) { socket.send(frame)?; }
            for msg in batch {
                let msg = match msg {
                    Out::Send(data) => data,
                    Out::End(id, failed) => {
                        running.remove(&id);
                        Message::text(json!({"id":id, "done":true, "failed":failed}).to_string())
                    }
                };
                socket.write(msg)?;
            }
            // What a page asked for has gone first. More copies are likely right behind these.
            let mut copying = false;
            while let Some((_, copies, _)) = &mirror && unanswered < UNANSWERED && let Ok(copy) = copies.try_recv() {
                copying = true;
                if !roster.iter().any(|(b, _)| b.sync && !b.ended()) { continue; }
                match copy {
                    snapshot::Copy::Part(bytes) => {
                        unanswered += 1;
                        socket.write(Message::binary(bytes))?;
                    }
                    snapshot::Copy::Whole(message) => {
                        socket.write(message)?;
                        break;
                    }
                }
            }
            socket.flush()?;
            let wait = Duration::from_millis(if !pairing && running.is_empty() && !copying { 250 } else { 15 });
            if timeout != Some(wait) {
                let stream = match socket.get_ref() {
                    MaybeTlsStream::Rustls(tls) => tls.get_ref(),
                    #[cfg(debug_assertions)]
                    MaybeTlsStream::Plain(stream) if option_env!("SHEET_LOCAL_RELAY") == Some("1") => stream,
                    _ => return Err("TLS required".into()),
                };
                stream.set_read_timeout(Some(wait))?;
                timeout = Some(wait);
            }
            let message = match socket.read() {
                Ok(msg) => msg,
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
                Err(e) => return Err(e.into()),
            };
            heard = Instant::now();
            match message {
                Message::Close(_) => break,
                Message::Binary(frame) => {
                    let (id, data) = frame.split_first_chunk::<4>().ok_or("Missing request id")?;
                    let Some(upload) = uploads.get_mut(&u32::from_be_bytes(*id)) else { continue };
                    if upload.bytes.len() + data.len() > edit::MAX_EDIT { upload.too_large = true; }
                    if !upload.too_large { upload.bytes.extend_from_slice(data); }
                }
                Message::Text(text) if text != "pong" => match serde_json::from_str(&text)? {
                    Incoming::Ack { ack } => unanswered = usize::saturating_sub(unanswered, ack),
                    Incoming::Stored { stored, room, settlement } => {
                        if let Some((_, _, answer)) = &mirror { let _ = answer.send(snapshot::Stored { assets: stored, room, settlement }); }
                    }
                    Incoming::Ended { ended } => self.end(&ended)?,
                    Incoming::Mirror { mirror: enabled, parts, settlements, have, receipts, room } => {
                        drop(mirror.take());
                        if enabled && roster.iter().any(|(b, _)| b.sync && !b.ended()) {
                            let cancelled = Arc::new(AtomicBool::new(false));
                            let (send, copies) = sync_channel(UNANSWERED);
                            let (answer, answers) = std::sync::mpsc::channel();
                            mirror = Some((Running(cancelled.clone()), copies, answer));
                            let state = self.clone();
                            // A relay that can't identify replies still understands the original whole copies.
                            let parts = parts && settlements;
                            std::thread::Builder::new().name("sheet-cloud-copy".into()).stack_size(8 * 1024 * 1024)
                                .spawn(move || state.mirror(send, &cancelled, snapshot::Wanted { parts, have, receipts, room, answers }))?;
                        }
                    }
                    Incoming::Removal { removed } => {
                        Db::open_worker(&self.path)?.confirm_web_removal(&removed)?;
                    }
                    Incoming::Code { registered } => self.registration_result(&registered, true),
                    Incoming::Conflict { conflict: true, register } => {
                        if let Some(hash) = register.as_ref().or(announced.as_ref()) { self.registration_result(hash, false); }
                    }
                    Incoming::Request(req) => {
                        if uploads.len() + running.len() >= 128 { return Err("Too many requests".into()); }
                        uploads.insert(req.id, req);
                    }
                    Incoming::Cancel { id, cancel: true } => {
                        uploads.remove(&id);
                        running.remove(&id);
                    }
                    Incoming::Ready { id, ready: true } => {
                        let Some(req) = uploads.remove(&id) else { continue };
                        let cancelled = Arc::new(AtomicBool::new(false));
                        running.insert(id, Running(cancelled.clone()));
                        let (send, agent) = (send.clone(), agent.clone());
                        let state = self.clone();
                        std::thread::Builder::new().name("sheet-response".into()).stack_size(8 * 1024 * 1024).spawn(move || {
                            let answer = req.forward(&state, &agent, addr, &send, &cancelled);
                            let _ = send.send(Out::End(id, answer.is_err()));
                        })?;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        Ok(())
    }
}

fn send_reply(id: u32, reply: Reply, send: &SyncSender<Out>) -> Result<(), Failure> {
    let status = reply.status_code().0;
    let mime = if status == 200 { "application/json" } else { "text/plain" };
    send.send(Out::Send(Message::text(json!({"id": id, "status": status, "mime": mime}).to_string())))?;
    let mut bytes = id.to_be_bytes().to_vec();
    bytes.extend_from_slice(&reply.into_reader().into_inner());
    send.send(Out::Send(Message::binary(bytes)))?;
    Ok(())
}

impl RequestHead {
    fn allowed(&self) -> bool {
        let parts: Vec<_> = self.path.split('/').collect();
        match (self.method.as_str(), parts.as_slice()) {
            ("GET", ["", "library" | "image" | "kits"]) | ("POST", ["", "pair" | "logout" | "designs" | "kits"]) => true,
            ("GET", ["", "kit", id]) | ("POST", ["", "kit", id, "delete"]) => valid_id(id),
            ("GET", ["", "public", id, "live" | "image"]) |
            ("GET", ["", "design", id, "live" | "picture" | "thumbnail"]) |
            ("POST", ["", "design", id, "edit" | "export" | "visibility" | "delete"]) => valid_id(id),
            _ => false,
        }
    }

    fn forward(self, state: &State, agent: &ureq::Agent, addr: SocketAddr, send: &SyncSender<Out>, cancelled: &AtomicBool) -> Result<(), Failure> {
        if cancelled.load(Ordering::Acquire) { return Err("Cancelled request".into()); }
        if self.too_large { return send_reply(self.id, error(413), send); }
        if let Some(replay) = self.replay {
            if self.method != "POST" || !self.auth.is_empty() || !self.guest.is_empty() || !self.image.is_empty() || replay.seq <= 0 {
                return send_reply(self.id, error(403), send);
            }
            let reply = state.replay(&replay, &self.path, self.bytes).unwrap_or_else(|reply| reply);
            return send_reply(self.id, reply, send);
        }
        if !self.allowed() { return Err("Unexpected request".into()); }
        let req = agent.request(&self.method, &format!("http://{addr}{}", self.path))
            .set("Host", HOST).set("Authorization", &self.auth).set("X-Sheet-Image", &self.image)
            .set("X-Sheet-Have", &self.have).set("X-Sheet-Guest", &self.guest)
            .set("X-Sheet-Stream", &self.stream).set("Accept-Encoding", "identity");
        let reply = if self.method == "POST" { req.send_bytes(&self.bytes) } else { req.call() };
        let reply = match reply {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(e) => return Err(e.into()),
        };
        // A design is mostly repeated text, and a home connection sends far slower than it receives.
        let gzip = self.gzip && reply.status() == 200 && matches!(reply.content_type(), "text/event-stream" | "application/json");
        let head = json!({
            "id": self.id, "gzip": gzip, "status": reply.status(), "mime": reply.content_type(),
            "missing": reply.header("X-Sheet-Images").is_some(), "stale": reply.header("X-Sheet-Stale").is_some(),
            "svg": reply.header("X-Sheet-Svg").is_some(),
            "version": reply.header("X-Sheet-Version"),
            "revision": reply.header("X-Sheet-Revision").and_then(|r| r.parse::<i64>().ok()),
        });
        send.send(Out::Send(Message::text(head.to_string())))?;
        let mut reader = reply.into_reader();
        let mut frame = vec![0u8; 64 * 1024 + 4];
        frame[..4].copy_from_slice(&self.id.to_be_bytes());
        let mut packed = gzip.then(|| GzEncoder::new(Vec::new(), Compression::fast()));
        while !cancelled.load(Ordering::Acquire) {
            let n = reader.read(&mut frame[4..])?;
            let Some(packer) = &mut packed else {
                if n == 0 { break; }
                send.send(Out::Send(Message::binary(frame[..n + 4].to_vec())))?;
                continue;
            };
            if n == 0 { packer.try_finish()?; } else {
                packer.write_all(&frame[4..n + 4])?;
                packer.flush()?;
            }
            let mut out = frame[..4].to_vec();
            out.append(packer.get_mut());
            if out.len() > 4 { send.send(Out::Send(Message::binary(out)))?; }
            if n == 0 { break; }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(path: &str, method: &str) -> RequestHead {
        RequestHead { id: 17, path: path.into(), method: method.into(), auth: String::new(),
            guest: String::new(), stream: String::new(), image: String::new(), have: String::new(), replay: None, gzip: false, too_large: false, bytes: Vec::new() }
    }

    #[test]
    fn the_relay_only_forwards_web_api_paths() {
        for path in ["/api/asset/x", "/api/handoff/x", "/mcp", "/ready", "/app.js",
            "//other.site/library", "/design/../live", "/public/a%2fb/live", "/public/demo/edit"] {
            assert!(!request(path, "GET").allowed());
            assert!(!request(path, "POST").allowed());
        }
        assert!(request("/public/test/live", "GET").allowed());
        assert!(!request("/public/test/live", "POST").allowed());
        assert!(request("/design/test/visibility", "POST").allowed());
        assert!(request("/kit/magicui", "GET").allowed() && request("/kit/magicui/delete", "POST").allowed());
        assert!(!request("/kit/magicui/delete", "GET").allowed() && !request("/kit/..%2fsheet", "GET").allowed());
    }

    #[test]
    fn a_compressed_stream_delivers_each_change_as_it_happens() {
        let rig = super::super::tests::Rig::new();
        let browser = rig.db.pair_browser_with_sync("Tablet", &{
            let mut hash = [0u8; 32];
            hash.copy_from_slice(&Sha256::digest("k".repeat(43)));
            hash
        }, false).expect("paired");
        let web = Web::start(&rig.path, HOST.into(), 0).expect("web");
        let mut req = request(&rig.at("live"), "GET");
        req.auth = format!("Bearer {}", "k".repeat(43));
        req.guest = "a".repeat(32);
        req.gzip = true;
        let (tx, rx) = sync_channel(64);
        let addr = web.server.server_addr().to_ip().expect("loopback");
        let cancelled = Arc::new(AtomicBool::new(false));
        let (state, stop) = (web.state.clone(), cancelled.clone());
        let stream = std::thread::spawn(move || { let _ = req.forward(&state, &ureq::Agent::new(), addr, &tx, &stop); });
        let next = || match rx.recv_timeout(Duration::from_secs(10)).expect("frame") { Out::Send(m) => m, Out::End(..) => panic!("ended") };
        let head: serde_json::Value = serde_json::from_str(next().to_text().expect("head")).expect("json");
        assert_eq!((head["status"].as_u64(), head["gzip"].as_bool()), (Some(200), Some(true)));
        let mut plain = flate2::write::GzDecoder::new(Vec::new());
        let mut until = |text: &str| while !String::from_utf8_lossy(plain.get_ref()).contains(text) {
            plain.write_all(&next().into_data()[4..]).expect("gzip");
            plain.flush().expect("gzip");
        };
        until("\"document\"");
        until("\n\n");
        rig.db.rename(&rig.id, "Renamed while open").expect("rename");
        until("Renamed while open");
        cancelled.store(true, Ordering::Release);
        drop(until);
        web.remove(&browser.id).expect("remove");
        drop(rx);
        stream.join().expect("stream");
    }

    #[test]
    fn queued_edits_survive_expiry_but_not_removal() {
        use sheet_db::{PairedBrowser, remote::{Edit, Outgoing}};
        let rig = super::super::tests::Rig::new();
        let mut browser = rig.db.pair_browser_with_sync("Tablet", &[22; 32], true).expect("paired");
        let id = browser.id.clone();
        let state = &rig.web.state;
        lock(&state.browsers).push(Arc::new(browser.clone().into()));
        let mut roster = Vec::new();
        let frame = |msg: Message| serde_json::from_str::<serde_json::Value>(msg.to_text().expect("text")).expect("json");
        let initial = frame(state.roster(&mut roster).expect("roster"));
        assert_eq!(initial["sync"], 1);
        assert!(initial.get("id").is_none());
        assert!(initial["browsers"][0].get("hash").is_none());
        assert_eq!(initial["browsers"][1]["hash"], "16".repeat(32));
        assert!(state.roster(&mut roster).is_none());

        let now = sheet_db::now_ms();
        browser.created_at = now - PairedBrowser::SESSION_MS - 100;
        let expired = browser.created_at + PairedBrowser::SESSION_MS;
        lock(&state.browsers)[1] = Arc::new(browser.clone().into());
        let changed = frame(state.roster(&mut roster).expect("expired roster"));
        assert_eq!(changed["browsers"][1]["id"], id);
        assert!(changed["browsers"][1].get("hash").is_none());
        let bytes = Outgoing::new(Edit::Rename { name: "Offline edit".into() }, vec![]).encode().expect("edit");
        let replay = |path: &str, author: &str, at: i64| {
            let mut req: RequestHead = serde_json::from_value(json!({
                "id": 17, "path": path, "method": "POST", "auth": "", "image": "", "guest": "",
                "replay": { "browserId": author, "acceptedAt": at, "seq": 1 }
            })).expect("request");
            req.bytes = bytes.clone();
            let (tx, rx) = sync_channel(2);
            let addr = rig.web.server.server_addr().to_ip().expect("loopback");
            req.forward(state, &ureq::Agent::new(), addr, &tx, &AtomicBool::new(false)).expect("forward");
            let Out::Send(head) = rx.recv().expect("answer") else { panic!("head") };
            let head = frame(head);
            assert_eq!(head["id"], 17);
            head["status"].as_u64().expect("status")
        };
        let edit = rig.at("edit");
        assert_eq!(replay(&edit, &rig.browser().id, now), 403);
        assert_eq!(replay(&edit, &id, expired), 403);
        assert_eq!(replay(&edit, &id, browser.created_at - 1), 403);
        assert_eq!(replay("/design/../edit", &id, expired - 1), 403);
        assert_eq!(replay(&rig.at("export"), &id, expired - 1), 403);
        assert_eq!(replay(&edit, &id, expired - 1), 200);
        assert_eq!(rig.db.design_name(&rig.id).expect("name"), "Offline edit");
        rig.db.rename(&rig.id, "Later").expect("rename");
        assert_eq!(replay(&edit, &id, expired - 1), 200);
        assert_eq!(rig.db.design_name(&rig.id).expect("name"), "Later");
        browser.created_at = now - PairedBrowser::REPLAY_MS - 100;
        lock(&state.browsers)[1] = Arc::new(browser.clone().into());
        assert_eq!(replay(&edit, &id, browser.created_at), 403);
        rig.web.remove(&id).expect("remove");
        assert_eq!(replay(&edit, &id, browser.created_at + 1000), 403);
        assert_eq!(frame(state.roster(&mut roster).expect("revoked roster"))["browsers"].as_array().expect("list").len(), 1);
    }

    #[test]
    fn queued_library_writes_are_atomic_and_never_delete_project_files() {
        let rig = super::super::tests::Rig::new();
        let project = tempfile::tempdir().expect("project");
        rig.db.open_project(project.path()).expect("open project");
        let browser = rig.db.pair_browser_with_sync("Tablet", &[22; 32], true).expect("paired");
        let web = Web::start(&rig.path, HOST.into(), 0).expect("restart");
        let send = |web: &Web, seq: i64, method: &str, path: &str, bytes: &[u8]| {
            let mut req = request(path, method);
            req.replay = Some(Replay { browser_id: browser.id.clone(), accepted_at: browser.created_at, seq });
            req.bytes = bytes.to_vec();
            let (tx, rx) = sync_channel(2);
            let addr = web.server.server_addr().to_ip().expect("loopback");
            req.forward(&web.state, &ureq::Agent::new(), addr, &tx, &AtomicBool::new(false)).expect("forward");
            let Out::Send(Message::Text(head)) = rx.recv().expect("reply") else { panic!("response head") };
            serde_json::from_str::<serde_json::Value>(&head).expect("head")["status"].as_u64().expect("status")
        };
        let create = br#"{"id":"design_offline","name":"Sketch"}"#;
        let visibility = "/design/design_offline/visibility";
        let delete = "/design/design_offline/delete";
        let id = "design_offline";
        assert_eq!(send(&web, 1, "GET", "/designs", create), 403);
        assert_eq!(send(&web, 1, "POST", "/pair", create), 403);
        assert_eq!(send(&web, 1, "POST", "/designs", b"{}"), 400);
        assert_eq!(send(&web, 1, "POST", "/designs", create), 200);
        assert_eq!(rig.db.design_name(id).expect("name"), "Sketch");
        rig.db.rename(id, "More recent").expect("rename");
        assert_eq!(send(&web, 1, "POST", "/designs", create), 200);
        assert_eq!(rig.db.design_name(id).expect("name"), "More recent");
        assert_eq!(send(&web, 2, "POST", visibility, b"true"), 200);
        assert!(rig.db.is_public(id).expect("public"));
        rig.db.set_public(id, false).expect("private");
        assert_eq!(send(&web, 2, "POST", visibility, b"true"), 200);
        assert!(!rig.db.is_public(id).expect("private"));
        rig.db.sync_projects(sheet_db::repository::projects::Scope::Edits).expect("sync files");
        let project_link = rig.db.design_files(id).expect("link").expect("linked");
        let folder = project_link.root.join("designs").join(project_link.folder.expect("folder"));
        assert!(folder.is_dir());
        assert_eq!(send(&web, 3, "POST", delete, b"true"), 400);
        assert_eq!(send(&web, 3, "POST", delete, b""), 200);
        assert!(rig.db.current_design(id).expect("archived").0.archived_at.is_some());
        assert!(folder.is_dir());
        assert_eq!(send(&web, 4, "POST", visibility, b"true"), 410);
        rig.db.set_archived(id, false).expect("restore");
        drop(web);
        let web = Web::start(&rig.path, HOST.into(), 0).expect("restart");
        assert_eq!(send(&web, 3, "POST", delete, b""), 200);
        assert!(rig.db.live_design_revision(id).expect("live").is_some());
        web.remove(&browser.id).expect("remove");
        assert_eq!(send(&web, 5, "POST", delete, b""), 403);
    }

    #[test]
    fn relay_frames_keep_the_request_id_and_the_desktops_authorization() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).expect("db");
        let web = Web::start(&path, HOST.into(), 0).expect("web");
        let addr = web.server.server_addr().to_ip().expect("loopback");
        let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).build();
        let answer = |req: RequestHead| {
            let (tx, rx) = sync_channel(8);
            req.forward(&web.state, &agent, addr, &tx, &AtomicBool::new(false)).expect("forward");
            let Out::Send(Message::Text(head)) = rx.recv().expect("response") else { panic!("head") };
            let head: serde_json::Value = serde_json::from_str(&head).expect("headers");
            assert_eq!(head["id"], 17);
            let Out::Send(Message::Binary(bytes)) = rx.recv().expect("body") else { panic!("body") };
            assert_eq!(&bytes[..4], &17u32.to_be_bytes());
            (head["status"].as_u64().expect("status"), bytes.slice(4..))
        };
        // Tests share the process-wide slots for both pairing and publishing.
        let admitted = |make: &dyn Fn() -> RequestHead| {
            (0..50).map(|_| answer(make())).find(|(status, _)| {
                if *status == 503 { std::thread::sleep(Duration::from_millis(100)); }
                *status != 503
            }).expect("the desktop stayed busy")
        };
        web.new_code().expect("new");
        let code = web.code().expect("code").0;
        let (status, bytes) = admitted(&|| {
            let mut pair = request("/pair", "POST");
            pair.bytes = json!({"code":code,"name":"Browser"}).to_string().into_bytes();
            pair
        });
        assert_eq!(status, 200);
        let token: serde_json::Value = serde_json::from_slice(&bytes).expect("credential");
        let id = db.create("Sample").expect("design").id;
        let route = format!("/design/{id}/visibility");
        assert_eq!(answer(request(&route, "POST")).0, 403);
        let (status, _) = admitted(&|| {
            let mut publish = request(&route, "POST");
            publish.auth = format!("Bearer {}", token["token"].as_str().expect("token"));
            publish.bytes = b"true".to_vec();
            publish
        });
        assert_eq!(status, 200);
        assert!(db.is_public(&id).expect("published"));

        // Relay forwards the SVG marker on SVG-option 409 refusals and omits it on legacy requests.
        let export_route = format!("/design/{id}/export");
        let auth = format!("Bearer {}", token["token"].as_str().expect("token"));
        let export_head = |body: serde_json::Value| {
            let bytes = body.to_string().into_bytes();
            (0..50).find_map(|_| {
                let mut req = request(&export_route, "POST");
                req.auth = auth.clone();
                req.bytes = bytes.clone();
                let (tx, rx) = sync_channel(8);
                req.forward(&web.state, &agent, addr, &tx, &AtomicBool::new(false)).expect("forward");
                let Out::Send(Message::Text(head)) = rx.recv().expect("head") else { panic!("head") };
                let head: serde_json::Value = serde_json::from_str(&head).expect("json");
                if head["status"] == 503 {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    None
                } else { Some(head) }
            }).expect("export response")
        };
        let tagged = export_head(json!({"format":"svg", "scale":1, "root":"no_such_node", "svg":{"additionalRoots":[],"outlineText":false}}));
        assert_eq!(tagged["status"], 409);
        assert_eq!(tagged["svg"], true);
        let legacy = export_head(json!({"format":"svg", "scale":1, "root":"no_such_node"}));
        assert_eq!(legacy["status"], 409);
        assert_eq!(legacy["svg"], false);
    }
}
