use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};

use serde_json::{Value, json};
use sheet_db::Db;

use crate::tools::Ctx;
use crate::{Agent, AgentKind};

fn get(addr: SocketAddr, url: &str) -> String {
    let path = &url[url.find("/api/").expect("path")..];
    let mut stream = TcpStream::connect(addr).expect("connect");
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").expect("request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read");
    raw
}

fn call(db: &Db, addr: Option<SocketAddr>, name: &str, args: Value) -> Result<Value, String> {
    let agent = Agent { session: String::new(), kind: AgentKind::Other, name: "Agent".into() };
    Ctx { db, addr, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() }
        .call(name, &args)
        .map_err(|e| e.0)
}

fn library() -> (tempfile::TempDir, Db, SocketAddr, String, String) {
    let dir = tempfile::tempdir().expect("data dir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("database");
    let addr = crate::spawn("127.0.0.1:0", path, crate::Presence::default()).expect("server");
    let design = db.create("Linked").expect("design").id;
    let frame = call(&db, None, "createFrame", json!({ "designId": design, "preset": "Desktop" })).expect("frame");
    let frame = frame["frameId"].as_str().expect("frame id").to_owned();
    (dir, db, addr, design, frame)
}

#[test]
fn handoff_links_open_on_the_bound_server() {
    let (_dir, db, addr, design, _) = library();
    let link = call(&db, Some(addr), "createHandOffLink", json!({ "designId": design })).expect("link");
    let url = link["url"].as_str().expect("url");
    assert!(url.starts_with(&format!("http://{addr}/api/handoff/")));
    assert_eq!(link["localOnly"], true);
    assert!(link["expiresAt"].as_str().is_some());
    let served = get(addr, url);
    assert!(served.starts_with("HTTP/1.1 200") && served.contains("sheet.design-handoff"), "{served}");

    let branch = db.create_draft(&design, "Branch").expect("branch");
    let link = call(&db, Some(addr), "createHandOffLink", json!({ "designId": design, "draftId": branch.id })).expect("branch link");
    assert!(get(addr, link["url"].as_str().expect("url")).starts_with("HTTP/1.1 200"));
}

#[test]
fn play_links_open_with_device_and_compare() {
    let (_dir, db, addr, design, frame) = library();
    let link = call(&db, Some(addr), "getPlayUrl", json!({ "designId": design, "rootId": frame })).expect("link");
    assert!(get(addr, link["url"].as_str().expect("url")).starts_with("HTTP/1.1 200"));

    let link = call(&db, Some(addr), "getPlayUrl", json!({ "designId": design, "rootId": frame, "compare": true, "device": "phone" })).expect("link");
    let url = link["url"].as_str().expect("url");
    assert!(url.ends_with("/compare?device=phone"), "{url}");
    assert!(get(addr, url).starts_with("HTTP/1.1 200"));
}

#[test]
fn links_are_refused_with_a_next_step() {
    let (dir, db, addr, design, frame) = library();
    let refused = |name: &str, args: Value| call(&db, Some(addr), name, args).expect_err("refused");
    refused("createHandOffLink", json!({ "designId": "missing" }));
    refused("createHandOffLink", json!({ "designId": design, "draftId": "missing" }));
    assert!(refused("getPlayUrl", json!({ "designId": design, "rootId": "missing" })).contains("top-level frame"));
    assert!(refused("getPlayUrl", json!({ "designId": design, "rootId": frame, "device": "watch" })).contains("device"));
    assert!(refused("getPlayUrl", json!({ "designId": design, "rootId": frame, "compare": "yes" })).contains("compare"));
    let open: SocketAddr = "0.0.0.0:4100".parse().expect("address");
    assert!(call(&db, Some(open), "createHandOffLink", json!({ "designId": design })).expect_err("public").contains("loopback"));
    assert!(!dir.path().join("handoff.key").exists(), "a refused link writes no key");
}

#[test]
fn a_stdio_link_is_checked_against_the_running_server() {
    let (_dir, db, addr, design, _) = library();
    let url = call(&db, Some(addr), "createHandOffLink", json!({ "designId": design })).expect("link")["url"]
        .as_str()
        .expect("url")
        .to_owned();
    let ctx_url = |server: SocketAddr| {
        let agent = Agent { session: String::new(), kind: AgentKind::Other, name: "Agent".into() };
        let ctx = Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
        let secret = crate::handoff::secret(_dir.path()).expect("key");
        super::check_served(&ctx, server, &secret, &url).map_err(|e| e.0)
    };
    assert_eq!(ctx_url(addr), Ok(()));

    // Another library's server holds a different key, so it cannot open the link.
    let other = tempfile::tempdir().expect("other data dir");
    let other = crate::spawn("127.0.0.1:0", other.path().join("sheet.db"), crate::Presence::default()).expect("other server");
    assert!(ctx_url(other).expect_err("wrong library").contains("then retry"));
}

#[test]
fn a_stdio_link_is_never_sent_to_an_unproven_listener() {
    let (dir, db, _, design, _) = library();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let server = listener.local_addr().expect("address");
    // Answers 200 to anything, as an unrelated local server might.
    let seen = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).expect("timeout");
        // One read can return part of a request, so read to the end of its headers.
        let mut request = Vec::new();
        let mut chunk = [0; 512];
        while !request.ends_with(b"\r\n\r\n") && request.len() < 4096 {
            let read = stream.read(&mut chunk).expect("request");
            assert!(read > 0, "the request ended early");
            request.extend_from_slice(&chunk[..read]);
        }
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").expect("reply");
        String::from_utf8_lossy(&request).into_owned()
    });
    let secret = crate::handoff::secret(dir.path()).expect("key");
    let agent = Agent { session: String::new(), kind: AgentKind::Other, name: "Agent".into() };
    let ctx = Ctx { db: &db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() };
    let url = format!("http://{server}/api/handoff/{}", crate::handoff::create(&secret, &design, None).expect("token").0);
    assert!(super::check_served(&ctx, server, &secret, &url).is_err());
    let request = seen.join().expect("listener thread");
    assert!(request.starts_with("GET /ready?challenge=") && !request.contains("/api/"), "{request}");
}

#[test]
fn finished_branches_get_no_preview_link() {
    let (_dir, db, addr, design, frame) = library();
    let branch = db.create_draft(&design, "Branch").expect("branch");
    let args = json!({ "designId": design, "draftId": branch.id, "rootId": frame });
    call(&db, Some(addr), "getPlayUrl", args.clone()).expect("open branch");
    call(&db, Some(addr), "closeBranch", json!({ "designId": design, "draftId": branch.id, "confirmed": true })).expect("close");
    assert!(call(&db, Some(addr), "getPlayUrl", args).expect_err("closed").contains("closed"));
}
