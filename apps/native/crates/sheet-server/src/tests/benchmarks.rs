//! A local integration benchmark. It uses the same loopback requests as Play and MCP clients.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{call, post};

const TIMEOUT: Duration = Duration::from_secs(8);
const WARMUP: usize = 8;
const SCREENS: usize = 4;
const CARDS_PER_SCREEN: usize = 60;
const MARKER: &str = "Preview benchmark editable marker";

fn socket(addr: SocketAddr) -> TcpStream {
    let socket = TcpStream::connect_timeout(&addr, TIMEOUT).expect("connect to the local server");
    socket
        .set_read_timeout(Some(TIMEOUT))
        .expect("read timeout");
    socket
        .set_write_timeout(Some(TIMEOUT))
        .expect("write timeout");
    socket
}

fn get(addr: SocketAddr, path: &str) -> String {
    let mut socket = socket(addr);
    write!(
        socket,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .expect("send preview request");
    let mut response = String::new();
    socket
        .read_to_string(&mut response)
        .expect("read preview response");
    let (headers, body) = response.split_once("\r\n\r\n").expect("HTTP response");
    assert!(headers.starts_with("HTTP/1.1 200"), "{path}: {headers}");
    body.to_owned()
}

struct Events {
    connection: TcpStream,
    revisions: mpsc::Receiver<(i64, Instant)>,
    listener: Option<std::thread::JoinHandle<()>>,
}

impl Events {
    fn open(addr: SocketAddr, path: &str) -> Self {
        let mut socket = socket(addr);
        write!(socket, "GET {path}/events HTTP/1.1\r\nHost: {addr}\r\n\r\n")
            .expect("open event stream");
        let connection = socket.try_clone().expect("clone event stream socket");
        let mut lines = BufReader::new(socket).lines();
        let status = lines
            .next()
            .transpose()
            .expect("read event stream response")
            .expect("event stream status");
        assert!(status.starts_with("HTTP/1.1 200"), "{status}");
        let (sender, revisions) = mpsc::channel();
        let listener = std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                if let Some(revision) = line
                    .strip_prefix("data: ")
                    .and_then(|data| data.parse::<i64>().ok())
                    && sender.send((revision, Instant::now())).is_err()
                {
                    break;
                }
            }
        });
        Self {
            connection,
            revisions,
            listener: Some(listener),
        }
    }

    fn wait(&self, revision: i64) -> Instant {
        let (actual, time) = self
            .revisions
            .recv_timeout(TIMEOUT)
            .expect("receive revision event");
        assert_eq!(
            actual, revision,
            "the event must match the revision confirmed by MCP"
        );
        time
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        let _ = self.connection.shutdown(Shutdown::Both);
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
    }
}

fn design(addr: SocketAddr, dir: &Path) -> (String, String, String, String, i64, usize) {
    let (session, _) = post(
        addr,
        None,
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "Sheet latency benchmark" }, "capabilities": {} }
        }),
    );
    assert!(!session.is_empty(), "MCP initialize returned a session");
    let tool = |name, args| {
        let (value, error) = call(addr, &session, name, args);
        assert!(!error, "{name}: {value}");
        value
    };
    let created = tool("createDesign", json!({ "name": "Sheet latency benchmark" }));
    let design = created["id"].as_str().expect("design id");
    let mut roots = Vec::new();
    for i in 0..SCREENS {
        let frame = tool(
            "createFrame",
            json!({
                "designId": design, "name": format!("Screen {}", i + 1), "width": 960, "height": 680
            }),
        );
        let root = frame["frameId"].as_str().expect("frame id").to_owned();
        let mut markup = format!(
            "<main class='benchmark'><h1>Screen {i}</h1><p>{MARKER} {i}</p><button class='next'>Continue</button>"
        );
        for card in 0..CARDS_PER_SCREEN {
            write!(
                markup,
                "<article><h2>Card {card}</h2><p>Reusable content for screen {i}</p></article>"
            )
            .expect("append fixture markup");
        }
        markup.push_str("</main>");
        if i == 0 {
            markup.push_str("<style>.benchmark{display:grid;grid-template-columns:repeat(3,1fr);gap:16px}.benchmark article{padding:16px;border-radius:12px;background:#efefef}.next:hover{opacity:.75;transition:opacity .15s}</style>");
        }
        tool(
            "writeHtml",
            json!({ "designId": design, "parentId": root, "html": markup }),
        );
        roots.push(root);
    }
    for pair in roots.windows(2) {
        tool(
            "setInteractions",
            json!({
                "designId": design, "nodeId": pair[0],
                "interactions": [{
                    "id": "next", "trigger": { "kind": "click" }, "action": { "kind": "navigate", "frame": pair[1] }
                }]
            }),
        );
    }
    let read = tool("getWebDocument", json!({ "designId": design }));
    let nodes = read["document"]["nodes"]
        .as_object()
        .expect("document layers");
    let (node, _) = nodes
        .iter()
        .find(|(_, value)| value["text"] == format!("{MARKER} 0"))
        .expect("edit target");
    let revision = read["revision"].as_i64().expect("initial revision");
    let link =
        crate::play::url(addr, dir, design, &roots[0]).expect("sign the real Play link");
    let path = link
        .strip_prefix(&format!("http://{addr}"))
        .expect("local preview path");
    (
        session,
        design.to_owned(),
        node.clone(),
        path.to_owned(),
        revision,
        nodes.len(),
    )
}

struct Metric {
    name: &'static str,
    samples: Vec<Duration>,
}

impl Metric {
    fn new(name: &'static str, size: usize) -> Self {
        Self {
            name,
            samples: Vec::with_capacity(size),
        }
    }

    fn report(mut self) {
        self.samples.sort_unstable();
        let at = |percentile: usize| {
            let rank = (self.samples.len() * percentile).div_ceil(100);
            self.samples[rank - 1].as_secs_f64() * 1000.0
        };
        println!(
            "{:<30} {:>8.2} {:>8.2} {:>8.2}",
            self.name,
            at(50),
            at(95),
            at(100)
        );
    }
}

#[test]
#[ignore = "manual latency benchmark"]
fn play_and_mcp_latency() {
    let samples = std::env::var("SHEET_BENCH_SAMPLES")
        .ok()
        .map(|value| {
            value
                .parse::<usize>()
                .expect("SHEET_BENCH_SAMPLES is a number from 10 to 1000")
        })
        .unwrap_or(60);
    assert!(
        (10..=1000).contains(&samples),
        "SHEET_BENCH_SAMPLES must be between 10 and 1000"
    );

    let dir = tempfile::tempdir().expect("temporary benchmark database");
    let addr = crate::spawn(
        "127.0.0.1:0",
        dir.path().join("sheet.db"),
        crate::Presence::default(),
    )
    .expect("start loopback benchmark server");
    let (session, design, node, path, mut revision, layers) = design(addr, dir.path());
    let events = Events::open(addr, &path);
    events.wait(revision);

    let mut shell = Metric::new("Play shell HTTP", samples);
    let mut html = Metric::new("HTML frame HTTP", samples);
    let mut write = Metric::new("MCP write acknowledgment", samples);
    let mut event = Metric::new("MCP write to SSE event", samples);
    let mut updated = Metric::new("MCP write to updated HTML", samples);
    let html_frame = format!("{path}/frame");

    for sample in 0..(samples + WARMUP) {
        let started = Instant::now();
        let shell_body = get(addr, &path);
        let shell_latency = started.elapsed();
        assert!(shell_body.contains("/events"));

        let started = Instant::now();
        let html_body = get(addr, &html_frame);
        let html_latency = started.elapsed();
        assert!(html_body.contains(MARKER));

        let text = format!("{MARKER} revision {sample}");
        let args = json!({
            "designId": design, "expectedRevision": revision,
            "transaction": {
                "id": format!("benchmark:{sample}"), "label": "Benchmark text edit", "operations": [{
                    "type": "node.patch", "id": node, "patch": { "kind": "text", "text": text }
                }]
            }
        });
        let started = Instant::now();
        let (result, error) = call(addr, &session, "applyWebTransaction", args);
        let write_latency = started.elapsed();
        assert!(
            !error && result["applied"] == true,
            "MCP write failed: {result}"
        );
        revision = result["revision"].as_i64().expect("committed revision");
        let event_latency = events.wait(revision).duration_since(started);
        let body = get(addr, &html_frame);
        let updated_latency = started.elapsed();
        assert!(
            body.contains(&text),
            "preview must include the exact committed edit"
        );

        if sample >= WARMUP {
            for (metric, latency) in [
                (&mut shell, shell_latency),
                (&mut html, html_latency),
                (&mut write, write_latency),
                (&mut event, event_latency),
                (&mut updated, updated_latency),
            ] {
                metric.samples.push(latency);
            }
        }
    }

    println!(
        "\nPlay and MCP latency · {samples} samples, {WARMUP} warmups, {layers} layers across {SCREENS} linked frames"
    );
    println!(
        "{:<30} {:>8} {:>8} {:>8}",
        "Request", "p50 ms", "p95 ms", "max ms"
    );
    for metric in [shell, html, write, event, updated] {
        metric.report();
    }
}
