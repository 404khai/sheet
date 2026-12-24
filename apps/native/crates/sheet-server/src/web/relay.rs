use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{SyncSender, sync_channel};

use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

use super::*;

pub const HOST: &str = "web.sheet.dipxsy.app";
const TIMEOUT: Duration = Duration::from_secs(15);
type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
type Failure = Box<dyn std::error::Error>;

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

pub fn device_id(db: &Db) -> Result<String, String> {
    db.web_secret(&random_key()?).map(|key| digest(&key)).map_err(|e| e.to_string())
}

impl Web {
    pub fn hosted(path: &Path) -> Result<Self, String> {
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
                    state.online.store(false, Ordering::Release);
                    *lock(&state.registered) = None;
                }
                std::thread::sleep(Duration::from_secs(retry));
                retry = (retry * 2).min(15);
            }
        }).map_err(|_| "Could not start the web connection. Close other apps and try again.")?;
        Ok(web)
    }

    pub fn online(&self) -> bool {
        self.host() != HOST || self.state.online.load(Ordering::Acquire)
    }

    pub fn ready_code(&self) -> Option<(String, Duration)> {
        self.code().filter(|(code, _)| self.host() != HOST ||
            lock(&self.state.registered).as_ref() == Some(&digest(&code.replace('-', ""))))
    }
}

fn connect(secret: &str) -> Result<Socket, Failure> {
    let mut request = format!("wss://{HOST}/connect").into_client_request()?;
    request.headers_mut().insert("Authorization", format!("Bearer {secret}").parse()?);
    let stream = (HOST, 443).to_socket_addrs()?.find_map(|addr| TcpStream::connect_timeout(&addr, TIMEOUT).ok())
        .ok_or("Could not reach Sheet")?;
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
    guest: String,
    #[serde(skip)]
    bytes: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Incoming {
    Code { registered: String },
    Conflict { conflict: bool },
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
    fn serve(&self, mut socket: Socket, addr: SocketAddr) -> Result<(), Failure> {
        let agent = ureq::AgentBuilder::new().redirects(0).try_proxy_from_env(false)
            .timeout_connect(TIMEOUT).timeout_read(Duration::from_secs(90)).timeout_write(TIMEOUT).build();
        let (send, receive) = sync_channel(128);
        let mut uploads = HashMap::<u32, RequestHead>::new();
        let mut running = HashMap::<u32, Running>::new();
        let mut announced = None;
        let mut ping = Instant::now();
        let mut heard = ping;
        let mut timeout = None;
        while !self.stopped.load(Ordering::Acquire) && heard.elapsed() < TIMEOUT * 3 {
            if ping.elapsed() >= TIMEOUT {
                socket.send(Message::text("ping"))?;
                ping = Instant::now();
            }
            let code = lock(&self.code).as_ref().map(|c| digest(&c.text));
            if code != announced {
                if let Some(hash) = &code { socket.send(Message::text(json!({"register": hash}).to_string()))?; }
                announced = code;
            }
            for msg in receive.try_iter().take(128) {
                let msg = match msg {
                    Out::Send(data) => data,
                    Out::End(id, failed) => {
                        running.remove(&id);
                        Message::text(json!({"id":id, "done":true, "failed":failed}).to_string())
                    }
                };
                socket.write(msg)?;
            }
            socket.flush()?;
            let wait = Duration::from_millis(if running.is_empty() { 250 } else { 15 });
            if timeout != Some(wait) {
                let MaybeTlsStream::Rustls(tls) = socket.get_ref() else { return Err("TLS required".into()) };
                tls.get_ref().set_read_timeout(Some(wait))?;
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
                    if upload.bytes.len() + data.len() > edit::MAX_EDIT { return Err("Upload too large".into()); }
                    upload.bytes.extend_from_slice(data);
                }
                Message::Text(text) if text != "pong" => match serde_json::from_str(&text)? {
                    Incoming::Code { registered } => *lock(&self.registered) = Some(registered),
                    Incoming::Conflict { conflict: true } => *lock(&self.code) = None,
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
                        std::thread::Builder::new().name("sheet-response".into()).spawn(move || {
                            let answer = req.forward(&agent, addr, &send, &cancelled);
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

impl RequestHead {
    fn allowed(&self) -> bool {
        let parts: Vec<_> = self.path.split('/').collect();
        match (self.method.as_str(), parts.as_slice()) {
            ("GET", ["", "library" | "image"]) | ("POST", ["", "pair" | "designs"]) => true,
            ("GET", ["", "public", id, "live" | "image"]) |
            ("GET", ["", "design", id, "live" | "picture" | "thumbnail"]) |
            ("POST", ["", "design", id, "edit" | "export" | "visibility" | "delete"]) => valid_id(id),
            _ => false,
        }
    }

    fn forward(self, agent: &ureq::Agent, addr: SocketAddr, send: &SyncSender<Out>, cancelled: &AtomicBool) -> Result<(), Failure> {
        if !self.allowed() || cancelled.load(Ordering::Acquire) { return Err("Unexpected request".into()); }
        let req = agent.request(&self.method, &format!("http://{addr}{}", self.path))
            .set("Host", HOST).set("Authorization", &self.auth).set("X-Sheet-Image", &self.image)
            .set("X-Sheet-Guest", &self.guest).set("Accept-Encoding", "identity");
        let reply = if self.method == "POST" { req.send_bytes(&self.bytes) } else { req.call() };
        let reply = match reply {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(e) => return Err(e.into()),
        };
        let head = json!({
            "id": self.id, "status": reply.status(), "mime": reply.content_type(),
            "missing": reply.header("X-Sheet-Images").is_some(), "stale": reply.header("X-Sheet-Stale").is_some(),
        });
        send.send(Out::Send(Message::text(head.to_string())))?;
        let mut reader = reply.into_reader();
        let mut frame = vec![0u8; 64 * 1024 + 4];
        frame[..4].copy_from_slice(&self.id.to_be_bytes());
        while !cancelled.load(Ordering::Acquire) {
            let n = reader.read(&mut frame[4..])?;
            if n == 0 { break; }
            send.send(Out::Send(Message::binary(frame[..n + 4].to_vec())))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(path: &str, method: &str) -> RequestHead {
        RequestHead { id: 17, path: path.into(), method: method.into(), auth: String::new(),
            guest: String::new(), image: String::new(), bytes: Vec::new() }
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
            req.forward(&agent, addr, &tx, &AtomicBool::new(false)).expect("forward");
            let Out::Send(Message::Text(head)) = rx.recv().expect("response") else { panic!("head") };
            let head: serde_json::Value = serde_json::from_str(&head).expect("headers");
            assert_eq!(head["id"], 17);
            let Out::Send(Message::Binary(bytes)) = rx.recv().expect("body") else { panic!("body") };
            assert_eq!(&bytes[..4], &17u32.to_be_bytes());
            (head["status"].as_u64().expect("status"), bytes.slice(4..))
        };
        web.new_code().expect("new");
        let mut pair = request("/pair", "POST");
        pair.bytes = json!({"code":web.code().expect("code").0,"name":"Browser"}).to_string().into_bytes();
        let (status, bytes) = answer(pair);
        assert_eq!(status, 200);
        let token: serde_json::Value = serde_json::from_slice(&bytes).expect("credential");
        let id = db.create("Sample").expect("design").id;
        let route = format!("/design/{id}/visibility");
        assert_eq!(answer(request(&route, "POST")).0, 403);
        let mut publish = request(&route, "POST");
        publish.auth = format!("Bearer {}", token["token"].as_str().expect("token"));
        publish.bytes = b"true".to_vec();
        assert_eq!(answer(publish).0, 200);
        assert!(db.is_public(&id).expect("published"));
    }
}
