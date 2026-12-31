use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;

use sheet_model::{Operation, Transaction, guest::Update, html};

pub(super) const HOST: &str = "sheet.example";

/// A library with one design, "Poster", and a paired browser.
pub(super) struct Rig {
    pub path: std::path::PathBuf,
    pub db: Db,
    pub id: String,
    pub web: Web,
    pub token: String,
    pub dir: tempfile::TempDir,
}

impl Rig {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("sheet.db");
        let db = Db::open(&path).expect("db");
        let id = db.create("Poster").expect("design").id;
        let web = Web::start(&path, HOST.into(), 0).expect("web");
        Self::over(dir, path, db, id, web)
    }

    pub fn over(dir: tempfile::TempDir, path: std::path::PathBuf, db: Db, id: String, web: Web) -> Self {
        let token = pair(&web, "Chrome on macOS");
        Self { path, db, id, web, token, dir }
    }

    pub fn at(&self, action: &str) -> String { format!("/design/{}/{action}", self.id) }

    pub fn get(&self, route: &str, image: &str) -> u16 { request(&self.web, "GET", route, &self.token, 0, image, b"").0 }

    pub fn post(&self, route: &str, body: &[u8]) -> (u16, String) {
        let (status, _, text) = self.post_headers(route, body);
        (status, text)
    }

    pub fn post_headers(&self, route: &str, body: &[u8]) -> (u16, String, String) {
        admitted_headers(|| request_headers(&self.web, HOST, "POST", route, &self.token, 7, "", body))
    }

    pub fn join(&self, guest: usize) -> BufReader<TcpStream> { join(&self.web, &self.token, &self.id, guest) }

    pub fn browser(&self) -> Arc<Browser> { self.web.browsers()[0].clone() }

    pub fn insert(&self, html: &str) {
        let (revision, doc) = self.db.live_document(&self.id).expect("document");
        let plan = doc.import_html(html, html::Target::Append { parent: None }).expect("import");
        self.db.apply(&self.id, revision, &Transaction::new("Insert", plan.operations), "user").expect("insert");
    }
}

#[test]
fn a_page_sees_and_removes_the_kits_the_owner_added() {
    let rig = Rig::new();
    let store = sheet_kits::store::Store::beside(&rig.path);
    let kit = sheet_kits::Kit { id: "acme".into(), name: "Acme".into(), ..Default::default() };
    store.save(&kit, sheet_kits::store::shadcn_sources().expect("sources")).expect("save");
    rig.web.state.refresh_library(&rig.db).expect("refresh");
    assert_eq!(lock(&rig.web.state.library.0).library.kits.iter().map(|k| k.id.as_str()).collect::<Vec<_>>(), ["acme"]);

    let (status, mut reader) = request(&rig.web, "GET", "/kit/acme", &rig.token, 0, "", b"");
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).expect("kit");
    assert_eq!((status, sheet_kits::Kit::unpack(&bytes)), (200, Some(kit)));
    assert_eq!(rig.get("/kit/other", ""), 404);
    assert_eq!(request(&rig.web, "GET", "/kit/acme", "wrong", 0, "", b"").0, 403);
    assert_eq!(request(&rig.web, "POST", "/kit/acme/delete", "wrong", 0, "", b"").0, 403);

    assert_eq!(rig.post("/kit/shadcn/delete", b"").0, 409);
    assert_eq!(rig.post("/kit/acme/delete", b"").0, 200);
    assert_eq!(rig.post("/kit/acme/delete", b"").0, 200);
    assert!(store.ids().is_empty() && lock(&rig.web.state.library.0).library.kits.is_empty());
}

/// The answer to `send`, sent again while the desktop is busy: tests run together and share its limits.
fn admitted(send: impl Fn() -> (u16, BufReader<TcpStream>)) -> (u16, String) {
    for _ in 0..200 {
        let (status, mut reader) = send();
        let mut text = String::new();
        reader.read_to_string(&mut text).expect("text");
        if status != 503 { return (status, text); }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the desktop stayed busy");
}

fn admitted_headers(send: impl Fn() -> (u16, String, BufReader<TcpStream>)) -> (u16, String, String) {
    for _ in 0..200 {
        let (status, headers, mut reader) = send();
        let mut text = String::new();
        reader.read_to_string(&mut text).expect("text");
        if status != 503 { return (status, headers, text); }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the desktop stayed busy");
}

fn redeem(web: &Web, code: &str, name: &str) -> (u16, String) {
    let body = serde_json::json!({ "code": code, "name": name }).to_string();
    admitted(|| request(web, "POST", "/pair", "", 0, "", body.as_bytes()))
}

pub(super) fn pair(web: &Web, name: &str) -> String {
    web.new_code().expect("code");
    let (status, text) = redeem(web, &web.code().expect("on screen").0, name);
    assert_eq!(status, 200, "{text}");
    serde_json::from_str::<serde_json::Value>(&text).expect("json")["token"].as_str().expect("token").to_owned()
}

fn request(web: &Web, method: &str, route: &str, token: &str, guest: usize, image: &str, body: &[u8]) -> (u16, BufReader<TcpStream>) {
    request_to(web, HOST, method, route, token, guest, image, body)
}

#[allow(clippy::too_many_arguments)]
fn request_to(web: &Web, host: &str, method: &str, route: &str, token: &str, guest: usize, image: &str, body: &[u8]) -> (u16, BufReader<TcpStream>) {
    let (status, _, reader) = request_headers(web, host, method, route, token, guest, image, body);
    (status, reader)
}

#[allow(clippy::too_many_arguments)]
fn request_headers(web: &Web, host: &str, method: &str, route: &str, token: &str, guest: usize, image: &str, body: &[u8]) -> (u16, String, BufReader<TcpStream>) {
    let addr = web.server.server_addr().to_ip().expect("loopback");
    assert!(addr.ip().is_loopback());
    let mut stream = TcpStream::connect(addr).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(20))).expect("timeout");
    write!(stream, "{method} {route} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nX-Sheet-Guest: {guest:032x}\r\nX-Sheet-Image: {image}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).expect("request");
    stream.write_all(body).expect("body");
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut headers).expect("header") > 0);
    }
    if route.starts_with("/design/") { assert!(headers.contains("no-store")); }
    (headers.split_whitespace().nth(1).expect("status").parse().expect("number"), headers, reader)
}

fn join(web: &Web, token: &str, design: &str, guest: usize) -> BufReader<TcpStream> {
    let (status, reader) = request(web, "GET", &format!("/design/{design}/live"), token, guest, "", b"");
    assert_eq!(status, 200);
    reader
}

/// The next message of a stream, or `None` once it ends.
fn message(reader: &mut BufReader<TcpStream>, end: Instant) -> Option<String> {
    let mut read = |mut dst: &mut [u8]| {
        while !dst.is_empty() {
            let remaining = end.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "missing update");
            if reader.buffer().is_empty() {
                reader.get_ref().set_read_timeout(Some(remaining)).expect("timeout");
            }
            let n = reader.read(dst).expect("chunk before deadline");
            assert!(n > 0, "truncated chunk");
            dst = &mut dst[n..];
        }
    };
    loop {
        let mut line = String::new();
        while !line.ends_with('\n') {
            let mut byte = [0];
            read(&mut byte);
            line.push(char::from(byte[0]));
        }
        let size = usize::from_str_radix(line.trim(), 16).expect("chunk");
        if size == 0 { return None; }
        let mut bytes = vec![0; size + 2];
        read(&mut bytes);
        assert!(bytes.ends_with(b"\n\n\r\n"));
        if let Some(data) = bytes.strip_prefix(b"data: ") {
            return Some(String::from_utf8(data.to_vec()).expect("text"));
        }
    }
}

fn event_before(reader: &mut BufReader<TcpStream>, end: Instant) -> Option<Update> {
    message(reader, end).map(|text| serde_json::from_str(&text).expect("update"))
}

fn event(reader: &mut BufReader<TcpStream>) -> Option<Update> {
    event_before(reader, Instant::now() + Duration::from_secs(5))
}

fn until(reader: &mut BufReader<TcpStream>, accept: impl Fn(&Update) -> bool) -> Update {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let update = event_before(reader, end).expect("open stream");
        if accept(&update) { return update; }
        assert!(Instant::now() < end, "missing update");
    }
}

#[test]
fn phone_status_only_reaches_public_viewers_when_the_layer_draws_a_box() {
    use sheet_model::{frames::status, ops::NodePatch};
    let rig = Rig::new();
    rig.insert("<style>.flat {display:contents}</style>
        <div class='flat' data-sheet-device='pixel-11' data-sheet-status-time='7:23'>
            <div style='height:120px'>Visible child</div>
        </div>");
    let (_, doc) = rig.db.live_document(&rig.id).expect("document");
    let id = doc.ordered_roots()[0].clone();
    assert_eq!(doc.element(&id).unwrap().attributes[status::TIME], "7:23");
    rig.db.set_public(&rig.id, true).expect("publish");
    let (_, mut stream) = request(&rig.web, "GET", &format!("/public/{}/live", rig.id), "", 0, "", b"");
    let mut public = event(&mut stream).expect("initial").document.expect("document");
    assert!(public.to_json().contains("Visible child"));
    assert!(!public.to_json().contains("7:23"));
    for (class, time, visible) in [("box", "8:24", true), ("flat", "9:25", false)] {
        let (revision, _) = rig.db.live_document(&rig.id).expect("document");
        let attributes = [("class".into(), Some(class.into())), (status::TIME.into(), Some(time.into()))].into();
        let patch = NodePatch::Element { tag: None, attributes, styles: Default::default() };
        let edit = Transaction::new("Change display", vec![Operation::NodePatch { id: id.clone(), patch }]);
        rig.db.apply(&rig.id, revision, &edit, "user").expect("save");
        let update = event(&mut stream).expect("live");
        assert_eq!(serde_json::to_string(&update).unwrap().contains(time), visible);
        update.change.expect("change").apply(&mut public);
        assert_eq!(public.element(&id).unwrap().attributes.contains_key(status::TIME), visible);
    }
}

#[test]
fn public_streams_follow_only_visible_edits_and_close_when_access_ends() {
    let rig = Rig::new();
    let public = |action: &str| format!("/public/{}/{action}", rig.id);
    let get = |action: &str| request(&rig.web, "GET", &public(action), "", 0, "", b"");
    assert_eq!(get("live").0, 410);
    rig.insert("<div title='secret-note'>Shared</div><div>secret-text</div>");
    let (revision, doc) = rig.db.live_document(&rig.id).expect("document");
    let hide = Operation::LayerSetState { id: doc.ordered_roots()[1].clone(), state: sheet_model::LayerState { hidden: true, locked: false } };
    rig.db.apply(&rig.id, revision, &Transaction::new("Hide", vec![hide]), "user").expect("hide");
    rig.db.set_public(&rig.id, true).expect("publish");
    assert_eq!(request_to(&rig.web, "other.example", "GET", &public("live"), "", 0, "", b"").0, 404);
    for action in ["edit", "delete", "export", "picture", "thumbnail", "library"] {
        assert_eq!(get(action).0, 404);
        assert_eq!(request(&rig.web, "POST", &public(action), &rig.token, 0, "", b"").0, 404);
    }
    let rename = sheet_db::remote::Outgoing::new(sheet_db::remote::Edit::Rename { name: "Changed".into() }, Vec::new())
        .encode().expect("valid edit");
    let other_library = Rig::new();
    for token in ["", &other_library.token] {
        for (action, data) in [("edit", rename.as_slice()), ("delete", b"".as_slice()), ("visibility", b"false".as_slice())] {
            assert_eq!(request(&rig.web, "POST", &public(action), token, 0, "", data).0, 404);
            assert_eq!(request(&rig.web, "POST", &rig.at(action), token, 0, "", data).0, 403);
        }
    }
    assert_eq!(rig.db.design_name(&rig.id).expect("unchanged"), "Poster");
    let (status, mut stream) = get("live");
    assert_eq!(status, 200);
    let first = event(&mut stream).expect("public design");
    let mut doc = first.document.expect("document");
    assert_eq!(Update { document: None, ..first }, Update::default());
    assert!(doc.to_json().contains("Shared"));
    assert!(!doc.to_json().contains("secret-"));
    assert!(!rig.browser().connected());
    rig.insert("<div>Live</div>");
    let update = event(&mut stream).expect("delta");
    update.change.expect("change").apply(&mut doc);
    assert_eq!(Update { change: None, ..update }, Update::default());
    assert!(doc.to_json().contains("Live"));
    assert!(!doc.to_json().contains("secret-"));
    rig.db.set_public(&rig.id, false).expect("private");
    assert_eq!(event(&mut stream), None);
    assert_eq!(get("live").0, 410);
    rig.db.set_public(&rig.id, true).expect("publish again");
    let (_, mut stream) = get("live");
    event(&mut stream).expect("reopened");
    rig.db.set_archived(&rig.id, true).expect("archive");
    assert_eq!(event(&mut stream), None);
    assert_eq!(get("live").0, 410);
    rig.db.delete(&rig.id).expect("delete");
    assert_eq!(get("live").0, 410);
}

#[test]
fn making_a_design_private_finishes_the_stream_on_a_reusable_connection() {
    let rig = Rig::new();
    rig.db.set_public(&rig.id, true).expect("publish");
    let addr = rig.web.server.server_addr().to_ip().expect("loopback");
    let mut socket = TcpStream::connect(addr).expect("connect");
    socket.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    write!(socket, "GET /public/{}/live HTTP/1.1\r\nHost: {HOST}\r\nConnection: keep-alive\r\n\r\n", rig.id).expect("request");
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut headers).expect("headers") > 0);
    }
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert!(event(&mut reader).expect("first event").document.is_some());
    rig.db.set_public(&rig.id, false).expect("private");
    assert_eq!(event(&mut reader), None);
}

#[test]
fn public_images_need_a_current_visible_reference_and_design_ownership() {
    let rig = Rig::new();
    let picture = include_bytes!("../../../sheet-shaders/data/noise.png");
    let asset = |design: &str| rig.db.create_asset(Some(design), "Photo", "image/png", picture).expect("asset");
    let (shown, hidden, unused) = (asset(&rig.id), asset(&rig.id), asset(&rig.id));
    let other = asset(&rig.db.create("Other").expect("design").id);
    let global = rig.db.create_asset(None, "Legacy", "image/png", picture).expect("global");
    rig.insert(&format!("<style>.unused, .visible {{background-image:url(asset:{unused})}}\
        .visible {{background-image:var(--photo)}}</style>\
        <div class='visible' style='--photo:url(asset:{shown})'></div><img src='asset:{other}'><img src='asset:{global}'>\
        <div style='opacity:0'><img src='asset:{hidden}'></div>"));
    let path = format!("/public/{}/image", rig.id);
    let get = |id: &str| request(&rig.web, "GET", &path, "", 0, &format!("asset%3A{id}"), b"").0;
    assert_eq!(get(&shown), 410);
    rig.db.set_public(&rig.id, true).expect("publish");
    assert_eq!(get(&shown), 200);
    for id in [&hidden, &other, &unused, &global] { assert_eq!(get(id), 404); }
    let (_, mut stream) = request(&rig.web, "GET", &format!("/public/{}/live", rig.id), "", 0, "", b"");
    let sent = event(&mut stream).expect("open").document.expect("document").to_json();
    assert!(sent.contains(&shown) && !sent.contains(&other) && !sent.contains(&global));
    assert_eq!(request(&rig.web, "GET", &path, "", 0, "/etc/passwd", b"").0, 404);
    let (revision, doc) = rig.db.live_document(&rig.id).expect("doc");
    let hide = Operation::LayerSetState { id: doc.ordered_roots()[0].clone(), state: sheet_model::LayerState { hidden: true, locked: false } };
    rig.db.apply(&rig.id, revision, &Transaction::new("Hide", vec![hide]), "user").expect("hide");
    assert_eq!(get(&shown), 404);
    rig.db.set_public(&rig.id, false).expect("private");
    assert_eq!(get(&shown), 410);
}

#[test]
fn open_streams_keep_their_slot_until_the_writer_leaves() {
    let mut room = Room::default();
    let now = Instant::now();
    let streams: Vec<_> = (0..MAX_STREAMS).map(|_| Arc::new(Subscription::default())).collect();
    let first = room.join("guest", "Chrome", now, &streams[0]).expect("join");
    let later = now + GUEST_TTL * 2;
    assert!(room.active(later).is_empty());
    for stream in &streams[1..] { assert_eq!(room.join("guest", "Chrome", later, stream), Some(first.clone())); }
    assert_eq!(room.active(later), [first]);
    assert!(room.join("guest", "Chrome", later, &Arc::default()).is_none());
    for stream in streams { room.leave("guest", &stream); }
    assert!(room.active(later).is_empty());
}

#[test]
fn a_reconnecting_tab_replaces_only_its_own_stream_even_at_capacity() {
    let rig = Rig::new();
    let state = &rig.web.state;
    let design = state.design(&rig.db, &rig.id).expect("design");
    let admit = |tab: usize| state.admit(design.clone(), rig.browser(), "guest", &format!("{tab:032x}"));
    let mut tabs: Vec<_> = (0..MAX_STREAMS).map(|id| admit(id).expect("open")).collect();
    assert_eq!(admit(MAX_STREAMS).err(), Some(429));
    for _ in 0..MAX_STREAMS * 2 {
        let next = admit(0).expect("reconnect");
        tabs[0] = next;
        assert_eq!(admit(MAX_STREAMS).err(), Some(429), "a late close can't remove the replacement");
    }
    tabs.pop();
    assert!(admit(MAX_STREAMS).is_ok());
}

#[test]
fn fetching_a_design_ahead_ends_after_the_first_event() {
    let rig = Rig::new();
    let addr = rig.web.server.server_addr().to_ip().expect("loopback");
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).timeout_read(Duration::from_secs(2)).build();
    let response = agent.get(&format!("http://{addr}{}", rig.at("live")))
        .set("Host", HOST).set("Authorization", &format!("Bearer {}", rig.token))
        .set("X-Sheet-Guest", &"1".repeat(32)).set("X-Sheet-Stream", "once")
        .set("Accept-Encoding", "identity").call().expect("preview");
    let body = response.into_string().expect("stream ends before the next heartbeat");
    assert!(body.starts_with("data: ") && body.contains("\"document\""));
    assert_eq!(body.matches("\n\n").count(), 1);
}

#[test]
fn only_a_paired_browser_can_publish_and_archiving_revokes_the_link() {
    let rig = Rig::new();
    let route = rig.at("visibility");
    let public = || rig.db.is_public(&rig.id).expect("visibility");
    assert!(!public());
    let device = device_id(&rig.db).expect("device");
    assert_eq!(device.len(), 64);
    assert_eq!(device, device_id(&Db::open_worker(&rig.path).expect("reopen")).expect("same library"));
    assert_ne!(device, device_id(&Db::in_memory().expect("another library")).expect("another device"));
    assert_eq!(request(&rig.web, "POST", &route, "", 0, "", b"true").0, 403);
    assert_eq!(rig.post(&route, b"1").0, 400);
    assert!(!public());
    assert_eq!(rig.post(&route, b"true").0, 200);
    assert!(public());
    assert_eq!(lock(&rig.web.state.library.0).library.public, [rig.id.clone()]);
    assert!(Db::open(&rig.path).expect("reopen").is_public(&rig.id).expect("saved"));
    assert_eq!(rig.post(&route, b"false").0, 200);
    assert!(!public());
    assert!(lock(&rig.web.state.library.0).library.public.is_empty());
    rig.db.set_public(&rig.id, true).expect("publish");
    rig.db.set_archived(&rig.id, true).expect("archive");
    assert!(!public());
    assert_eq!(rig.post(&route, b"true").0, 410);
    rig.db.set_archived(&rig.id, false).expect("restore");
    assert!(!public());
    rig.web.remove(&rig.browser().id).expect("remove");
    assert_eq!(rig.post(&route, b"true").0, 403);
    assert!(!public());
}

#[test]
fn a_code_pairs_one_browser_once_and_nothing_opens_without_it() {
    let rig = Rig::new();
    assert_eq!(redeem(&rig.web, "", "Safari").0, 403, "no code is on screen");
    rig.web.new_code().expect("code");
    let (code, left) = rig.web.code().expect("shown");
    assert!(code.len() == 9 && left <= CODE_TTL);
    assert_eq!(redeem(&rig.web, "AAAA-AAAA", "Safari").0, 403);
    let typed = code.to_lowercase().replace('-', " ");
    let (status, text) = redeem(&rig.web, &typed, "Safari on iOS");
    assert_eq!(status, 200, "{text}");
    assert!(rig.web.code().is_none(), "used up");
    assert_eq!(redeem(&rig.web, &code, "Again").0, 403);
    assert_eq!(rig.web.browsers().iter().map(|b| b.name.clone()).collect::<Vec<_>>(), ["Safari on iOS", "Chrome on macOS"]);
    let kept = rig.db.paired_browsers().expect("saved");
    assert!(kept.iter().all(|b| b.token_hash.len() == 32 && b.token_hash != rig.token.as_bytes()));

    rig.web.new_code().expect("code");
    rig.web.state.age_code();
    assert!(rig.web.code().is_none());
    assert_eq!(redeem(&rig.web, &code, "Late").0, 403);
    rig.web.new_code().expect("code");
    let (code, _) = rig.web.code().expect("shown");
    for _ in 0..10 { assert_eq!(redeem(&rig.web, "AAAA-AAAA", "Guess").0, 403); }
    assert_eq!(redeem(&rig.web, &code, "Guess").0, 403, "too many wrong ones end it");

    let before = rig.db.live_document(&rig.id).expect("document");
    for token in ["", "wrong", &rig.id, rig.web.probe()] {
        for route in ["/library", "/image", &rig.at("live"), &rig.at("picture"), &rig.at("thumbnail")] {
            assert_eq!(request(&rig.web, "GET", route, token, 0, "", b"").0, 403, "{route}");
        }
        for route in ["/designs", &rig.at("edit"), &rig.at("export"), &rig.at("delete")] {
            assert_eq!(request(&rig.web, "POST", route, token, 0, "", b"{\"name\":\"Taken\"}").0, 403, "{route}");
        }
    }
    assert_eq!(rig.db.live_document(&rig.id).expect("document"), before);
    assert_eq!(rig.db.design_heads(sheet_db::Listing::Active).expect("list").len(), 1);
}

#[test]
fn the_relay_can_only_confirm_the_current_pairing_code() {
    let dir = tempfile::tempdir().expect("data");
    let path = dir.path().join("sheet.db");
    let _db = Db::open(&path).expect("db");
    let web = Web::start(&path, relay::HOST.into(), 0).expect("host");
    let (wake, updates) = std::sync::mpsc::channel();
    web.on_pairing_change(Arc::new(move || wake.send(()).expect("listener")));
    let pending = || lock(&web.state.code).as_mut().and_then(pair::Code::registration);
    web.new_code().expect("first");
    let old = pending().expect("register");
    assert!(pending().is_none(), "don't repeat a pending request immediately");
    web.new_code().expect("second");
    let code = web.code().expect("issued").0;
    let current = pending().expect("register replacement");
    web.state.registration_result(&old, true);
    web.state.registration_result(&old, false);
    assert!(web.ready_code().is_none());
    assert!(updates.try_recv().is_err());
    web.set_code_sync(true);
    web.state.registration_result(&current, true);
    updates.try_recv().expect("redraw on confirmation");
    web.state.registration_result(&old, true);
    assert_eq!(web.ready_code().expect("confirmed").0, code);
    assert!(web.code_sync() && pending().is_none());
    lock(&web.state.code).as_mut().expect("code").disconnected();
    assert!(web.ready_code().is_none());
    assert_eq!(pending(), Some(current.clone()));
    web.state.registration_result(&current, true);
    assert_eq!(web.ready_code().expect("reconfirmed").0, code);
    web.end_code();
    web.state.registration_result(&current, true);
    assert!(web.ready_code().is_none());
}

#[test]
fn only_the_desktop_can_opt_a_seven_day_session_into_sync() {
    let rig = Rig::new();
    rig.web.new_code().expect("default code");
    let code = rig.web.code().expect("shown").0;
    let body = serde_json::json!({"code": code, "name": "Phone", "sync": true}).to_string();
    let (status, text) = admitted(|| request(&rig.web, "POST", "/pair", "", 0, "", body.as_bytes()));
    assert_eq!(status, 200);
    let credentials: serde_json::Value = serde_json::from_str(&text).expect("credentials");
    assert_eq!(credentials["sync"], false);
    assert!(!rig.browser().sync);

    rig.web.new_code().expect("code");
    let (code, left) = rig.web.ready_code().expect("shown");
    rig.web.set_code_sync(true);
    assert!(rig.web.ready_code().is_some_and(|(active, remaining)| active == code && remaining <= left));
    let (status, json) = redeem(&rig.web, &code, "Laptop");
    assert_eq!(status, 200);
    let credentials: serde_json::Value = serde_json::from_str(&json).expect("credentials");
    let saved = rig.db.paired_browsers().expect("saved").remove(0);
    assert!(saved.sync);
    assert_eq!(credentials["sync"], true);
    assert_eq!(credentials["browserId"], saved.id);
    assert_eq!(credentials["expiresAt"], saved.created_at + 7 * 86_400_000);
    rig.web.set_code_sync(true);
    assert!(!rig.web.code_sync());
    assert!(rig.web.ready_code().is_none());
    assert_eq!(redeem(&rig.web, &code, "Again").0, 403);
}

#[test]
fn expired_sessions_lose_access_and_open_streams_end() {
    let rig = Rig::new();
    let mut saved = rig.db.paired_browsers().expect("saved").remove(0);
    saved.created_at = sheet_db::now_ms() - sheet_db::PairedBrowser::SESSION_MS + 1500;
    lock(&rig.web.state.browsers)[0] = Arc::new(saved.into());
    let browser = rig.browser();
    let mut stream = rig.join(1);
    event(&mut stream).expect("open");
    let end = Instant::now() + Duration::from_secs(8);
    while message(&mut stream, end).is_some() {}
    assert!(rig.web.browsers().is_empty());
    assert!(browser.allowed().is_none());
    assert_eq!(rig.get("/library", ""), 403);
    assert_eq!(rig.post(&rig.at("edit"), b"").0, 403);
}

#[test]
fn a_paired_browser_survives_a_restart_and_a_removed_one_loses_everything() {
    let rig = Rig::new();
    let Rig { path, db, id, web, token, dir } = rig;
    drop(web);
    let web = Web::start(&path, HOST.into(), 0).expect("restart");
    let other = pair(&web, "Safari on iOS");
    let mut mine = join(&web, &token, &id, 1);
    let mut theirs = join(&web, &other, &id, 2);
    event(&mut mine).expect("open");
    event(&mut theirs).expect("open");
    let (status, mut list) = request(&web, "GET", "/library", &token, 1, "", b"");
    assert_eq!(status, 200);
    message(&mut list, Instant::now() + Duration::from_secs(5)).expect("list");
    let removed = web.browsers().into_iter().find(|b| b.name == "Chrome on macOS").expect("listed");
    assert!(removed.connected());
    web.remove(&removed.id).expect("remove");
    let end = || Instant::now() + Duration::from_secs(5);
    while message(&mut mine, end()).is_some() {}
    while message(&mut list, end()).is_some() {}
    let name = sheet_db::remote::Outgoing::new(sheet_db::remote::Edit::Rename { name: "Taken".into() }, vec![]).encode().expect("encode");
    assert_eq!(request(&web, "POST", &format!("/design/{id}/edit"), &token, 1, "", &name).0, 403);
    assert_eq!(db.design_name(&id).expect("name"), "Poster");
    assert_eq!(db.paired_browsers().expect("saved").len(), 1);
    assert_eq!(request(&web, "POST", &format!("/design/{id}/edit"), &other, 2, "", &name).0, 200);
    drop((web, dir));
}

#[test]
fn cloud_mirror_sends_unopened_active_designs_without_a_browser_stream() {
    let rig = Rig::new();
    rig.insert("<div>After reopening</div>");
    let expected = rig.db.live_document(&rig.id).expect("design").1;
    let archived = rig.db.create("Archived").expect("second").id;
    rig.db.set_archived(&archived, true).expect("archive");
    let (send, receive) = std::sync::mpsc::sync_channel(2);
    let cancelled = AtomicBool::new(false);
    rig.web.state.mirror(send.clone(), &cancelled, whole());
    assert!(receive.try_recv().is_err());
    rig.web.set_appearance("blue", "ko");
    rig.web.new_code_with_sync(true).expect("sync code");
    assert_eq!(redeem(&rig.web, &rig.web.code().expect("shown").0, "Tablet").0, 200);
    let state = &rig.web.state;
    let frames = std::thread::scope(|scope| {
        scope.spawn(|| state.mirror(send, &cancelled, whole()));
        let frames = [(); 2].map(|_| receive.recv_timeout(Duration::from_secs(5)));
        cancelled.store(true, Ordering::Release);
        drop(receive);
        rig.db.rename(&rig.id, "Done").expect("wake");
        frames
    });
    let [list, snapshot] = frames.map(|msg| {
        let snapshot::Copy::Whole(msg) = msg.expect("mirror") else { panic!("an older relay takes no parts") };
        serde_json::from_str::<serde_json::Value>(msg.to_text().expect("text")).expect("json")
    });
    assert_eq!(list["copy"], "/library");
    let list: Library = serde_json::from_value(list["data"].clone()).expect("library");
    assert_eq!(list.language, "ko");
    assert_eq!(list.designs.len(), 1);
    assert_eq!(list.designs[0].id, rig.id);
    assert_eq!(snapshot["copy"], rig.at("live"));
    let event: Update = serde_json::from_value(snapshot["data"].clone()).expect("browser update");
    assert_eq!(*event.document.expect("document"), *expected);
    assert!(event.guests.is_none() && event.git.is_none());
}

/// What a relay from before copies came in parts asks for.
fn whole() -> snapshot::Wanted {
    snapshot::Wanted { parts: false, have: HashMap::new(), receipts: HashMap::new(), room: 0, answers: std::sync::mpsc::channel().1 }
}

/// What the relay is sent when it holds `have`. It answers each list of pictures with the next of `rooms`.
fn mirrored(rig: &Rig, have: HashMap<String, String>, rooms: &[usize], during: impl FnOnce()) -> Vec<(String, String, usize)> {
    let (send, receive) = std::sync::mpsc::sync_channel(4);
    let (answer, answers) = std::sync::mpsc::channel();
    let cancelled = AtomicBool::new(false);
    let state = &rig.web.state;
    let mut stored: HashMap<_, _> = have.iter().filter(|(key, _)| key.starts_with("asset:")).map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut rooms = rooms.iter().copied();
    let mut room = rooms.next().expect("room");
    std::thread::scope(|scope| {
        let (wanted, cancelled) = (snapshot::Wanted { parts: true, have, receipts: HashMap::new(), room, answers }, &cancelled);
        scope.spawn(move || state.mirror(send, cancelled, wanted));
        during();
        let mut got = Vec::new();
        while let Ok(copy) = receive.recv_timeout(Duration::from_millis(3_500)) {
            let bytes = match copy {
                snapshot::Copy::Part(bytes) => bytes,
                snapshot::Copy::Whole(message) => {
                    let head: serde_json::Value = serde_json::from_str(message.to_text().expect("text")).expect("json");
                    if let Some(settlement) = head["settlement"].as_u64() {
                        let _ = answer.send(snapshot::Stored { settlement, assets: stored.clone(), room });
                        room = rooms.next().unwrap_or(room);
                    }
                    continue;
                }
            };
            let end = bytes.iter().position(|b| *b == b'\n').expect("head");
            let head: serde_json::Value = serde_json::from_slice(&bytes[4..end]).expect("json");
            let size = head["size"].as_u64().expect("size") as usize;
            if head["at"].as_u64().expect("at") as usize + bytes.len() - end - 1 < size { continue; }
            let name = head["copy"].as_str().map_or_else(|| format!("asset:{}", head["asset"].as_str().expect("asset")), str::to_owned);
            if name.starts_with("asset:") { stored.insert(name.clone(), head["tag"].as_str().expect("version").to_owned()); }
            got.push((name, head["tag"].as_str().unwrap_or_default().to_owned(), size));
        }
        cancelled.store(true, Ordering::Release);
        drop(receive);
        got
    })
}

#[test]
fn matching_copies_confirm_replay_without_sending_the_bytes_again() {
    let rig = Rig::new();
    rig.web.new_code_with_sync(true).expect("sync code");
    assert_eq!(redeem(&rig.web, &rig.web.code().expect("shown").0, "Tablet").0, 200);
    let have: HashMap<_, _> = mirrored(&rig, HashMap::new(), &[1024], || {})
        .into_iter().map(|(path, tag, _)| (path, tag)).collect();
    let receipts = HashMap::from([("/library".to_owned(), 5), (rig.at("live"), 3)]);
    let (send, receive) = std::sync::mpsc::sync_channel(4);
    let (_answer, answers) = std::sync::mpsc::channel();
    let wanted = snapshot::Wanted { parts: true, have: have.clone(), receipts: receipts.clone(), room: 1024, answers };
    let cancelled = &AtomicBool::new(false);
    let state = &rig.web.state;
    std::thread::scope(|scope| {
        scope.spawn(move || state.mirror(send, cancelled, wanted));
        let mut got = HashMap::new();
        while let Ok(snapshot::Copy::Whole(message)) = receive.recv_timeout(Duration::from_secs(3)) {
            let head: serde_json::Value = serde_json::from_str(message.to_text().expect("text")).expect("json");
            let Some(copy) = head["copy"].as_str() else { break };
            assert_eq!(head["tag"], have[copy]);
            assert!(head.get("data").is_none());
            got.insert(copy.to_owned(), head["through"].as_i64().expect("receipt"));
        }
        cancelled.store(true, Ordering::Release);
        drop(receive);
        assert_eq!(got, receipts);
    });
}

#[test]
fn full_copies_carry_the_replay_sequences_known_before_the_read() {
    let rig = Rig::new();
    rig.web.new_code_with_sync(true).expect("sync code");
    assert_eq!(redeem(&rig.web, &rig.web.code().expect("shown").0, "Tablet").0, 200);
    let receipts = HashMap::from([("/library".to_owned(), 5), (rig.at("live"), 3)]);
    let (send, receive) = std::sync::mpsc::sync_channel(4);
    let (_answer, answers) = std::sync::mpsc::channel();
    let wanted = snapshot::Wanted { parts: true, receipts: receipts.clone(), answers, ..whole() };
    let cancelled = &AtomicBool::new(false);
    let state = &rig.web.state;
    std::thread::scope(|scope| {
        scope.spawn(move || state.mirror(send, cancelled, wanted));
        let mut got = HashMap::new();
        while let Ok(snapshot::Copy::Part(frame)) = receive.recv_timeout(Duration::from_secs(3)) {
            let end = frame.iter().position(|b| *b == b'\n').expect("header");
            let head: serde_json::Value = serde_json::from_slice(&frame[4..end]).expect("json");
            let copy = head["copy"].as_str().expect("copy");
            got.insert(copy.to_owned(), head["through"].as_i64().expect("receipt"));
        }
        cancelled.store(true, Ordering::Release);
        drop(receive);
        assert_eq!(got, receipts);
    });
}

#[test]
fn an_incomplete_pass_withholds_picture_references_until_the_design_can_be_read() {
    let rig = Rig::new();
    let hero = rig.db.create_asset(Some(&rig.id), "hero.png", "image/png", b"picture").expect("asset");
    rig.web.new_code_with_sync(true).expect("sync code");
    assert_eq!(redeem(&rig.web, &rig.web.code().expect("shown").0, "Tablet").0, 200);
    let state = &rig.web.state;
    // Simulate a design disappearing between the library listing and its refresh.
    lock(&state.designs).insert(rig.id.clone(), Arc::new(Design::new("gone")));
    let (send, receive) = std::sync::mpsc::sync_channel(4);
    let (answer, answers) = std::sync::mpsc::channel();
    let wanted = snapshot::Wanted { parts: true, answers, ..whole() };
    let cancelled = &AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(move || state.mirror(send, cancelled, wanted));
        let mut inventories = Vec::new();
        while let Ok(copy) = receive.recv_timeout(Duration::from_secs(5)) {
            let snapshot::Copy::Whole(message) = copy else { continue };
            let head: serde_json::Value = serde_json::from_str(message.to_text().expect("text")).expect("json");
            let Some(settlement) = head["settlement"].as_u64() else { continue };
            inventories.push(head);
            if inventories.len() == 2 { break; }
            lock(&state.designs).remove(&rig.id);
            let _ = answer.send(snapshot::Stored { settlement, assets: HashMap::new(), room: 1024 });
        }
        cancelled.store(true, Ordering::Release);
        drop(receive);
        assert_eq!(inventories.len(), 2);
        assert_eq!(inventories[0]["complete"], false);
        assert!(inventories[0].get("shown").is_none());
        assert_eq!(inventories[1]["complete"], true);
        assert_eq!(inventories[1]["shown"], serde_json::json!([hero]));
    });
}

#[test]
fn a_late_reply_cannot_settle_the_next_list_of_pictures() {
    let rig = Rig::new();
    let hero = rig.db.create_asset(Some(&rig.id), "hero.png", "image/png", b"picture").expect("asset");
    rig.web.new_code_with_sync(true).expect("sync code");
    assert_eq!(redeem(&rig.web, &rig.web.code().expect("shown").0, "Tablet").0, 200);
    let (send, receive) = std::sync::mpsc::sync_channel(4);
    let (answer, answers) = std::sync::mpsc::channel();
    let cancelled = &AtomicBool::new(false);
    let state = &rig.web.state;
    std::thread::scope(|scope| {
        let wanted = snapshot::Wanted { parts: true, have: HashMap::new(), receipts: HashMap::new(), room: 0, answers };
        scope.spawn(move || state.mirror(send, cancelled, wanted));
        let mut requests = Vec::new();
        let asset = loop {
            let Ok(copy) = receive.recv_timeout(Duration::from_secs(16)) else { break None };
            match copy {
                snapshot::Copy::Whole(message) => {
                    let head: serde_json::Value = serde_json::from_str(message.to_text().expect("text")).expect("json");
                    let settlement = head["settlement"].as_u64().expect("settlement");
                    requests.push(settlement);
                    if requests.len() == 1 { continue; }
                    if requests.len() > 2 { break None; }
                    for (settlement, room) in [(requests[0], 0), (settlement, 1024)] {
                        assert!(answer.send(snapshot::Stored { settlement, assets: HashMap::new(), room }).is_ok());
                    }
                }
                snapshot::Copy::Part(bytes) => {
                    let end = bytes.iter().position(|b| *b == b'\n').expect("header");
                    let head: serde_json::Value = serde_json::from_slice(&bytes[4..end]).expect("json");
                    if let Some(id) = head["asset"].as_str() { break Some(id.to_owned()); }
                }
            }
        };
        cancelled.store(true, Ordering::Release);
        drop(receive);
        assert_eq!(requests.len(), 2, "retry without another edit");
        assert_ne!(requests[0], requests[1]);
        assert_eq!(asset, Some(hero));
    });
}

#[test]
fn the_cloud_is_sent_only_what_it_lacks() {
    let rig = Rig::new();
    let png = |shade: u8| {
        let mut bytes = Cursor::new(Vec::new());
        ::image::RgbImage::from_pixel(8, 8, ::image::Rgb([shade, 0, 0])).write_to(&mut bytes, ::image::ImageFormat::Png).expect("png");
        bytes.into_inner()
    };
    let hero = rig.db.create_asset(None, "hero.png", "image/png", &png(1)).expect("asset");
    rig.insert(&format!("<img src='/api/asset/{hero}' style='width:100px;height:100px'>"));
    let other = rig.db.create("Other").expect("second").id;
    rig.web.new_code_with_sync(true).expect("sync code");
    assert_eq!(redeem(&rig.web, &rig.web.code().expect("shown").0, "Tablet").0, 200);

    let first = mirrored(&rig, HashMap::new(), &[1 << 20], || {});
    let mut names: Vec<_> = first.iter().map(|(name, ..)| name.clone()).collect();
    names.sort();
    let (thumb, live) = (rig.at("thumbnail"), rig.at("live"));
    let mut expected = vec![format!("/design/{other}/live"), format!("/design/{other}/thumbnail"), live, thumb.clone(), "/library".into(), format!("asset:{hero}")];
    expected.sort();
    assert_eq!(names, expected);
    assert!(first.iter().any(|(name, tag, size)| *name == thumb && tag.starts_with("1.") && *size > 0));

    // The relay keeps them, so the next connection sends only the design that got a picture, and that picture.
    let mut have: HashMap<_, _> = first.into_iter().map(|(name, tag, _)| (name, tag)).collect();
    let mut added = String::new();
    let again = mirrored(&rig, have.clone(), &[1 << 20], || {
        std::thread::sleep(Duration::from_millis(300));
        added = rig.db.create_asset(Some(&other), "added.png", "image/png", &png(2)).expect("added");
    });
    let mut names: Vec<_> = again.iter().map(|(name, ..)| name.clone()).collect();
    have.extend(again.into_iter().map(|(name, tag, _)| (name, tag)));
    names.sort();
    assert_eq!(names, [format!("/design/{other}/live"), format!("asset:{added}")]);

    // One changed design is all that goes.
    let changed = mirrored(&rig, have, &[1 << 20], || rig.insert("<div style='width:50px;height:50px;background:red'></div>"));
    assert!(changed.iter().all(|(name, ..)| name == "/library" || name.starts_with(&format!("/design/{}/", rig.id))), "{changed:?}");
    assert!(changed.iter().any(|(name, tag, _)| *name == thumb && tag.starts_with("2.")));
}

#[test]
fn a_replaced_picture_is_sent_again_and_one_without_room_waits_for_it() {
    let rig = Rig::new();
    let png = |shade: u8, size| {
        let mut bytes = Cursor::new(Vec::new());
        ::image::RgbImage::from_pixel(size, size, ::image::Rgb([shade, 0, 0])).write_to(&mut bytes, ::image::ImageFormat::Png).expect("png");
        bytes.into_inner()
    };
    let hero = rig.db.create_asset(None, "hero.png", "image/png", &png(1, 8)).expect("asset");
    rig.insert(&format!("<img src='/api/asset/{hero}' style='width:100px;height:100px'>"));
    rig.web.new_code_with_sync(true).expect("sync code");
    assert_eq!(redeem(&rig.web, &rig.web.code().expect("shown").0, "Tablet").0, 200);
    let (picture, thumb) = (format!("asset:{hero}"), rig.at("thumbnail"));
    let folder = tempfile::tempdir().expect("folder");
    rig.db.open_project(folder.path()).expect("project");
    rig.db.add_to_project(&rig.id, folder.path()).expect("move");
    rig.db.sync_projects(sheet_db::repository::projects::Scope::Everything).expect("write");

    // It doesn't fit at first. The next word on the room comes with the next change.
    let first = mirrored(&rig, HashMap::new(), &[0, 1 << 20], || {
        std::thread::sleep(Duration::from_millis(300));
        rig.db.rename(&rig.id, "Renamed").expect("rename");
    });
    let sent = |copies: &[(String, String, usize)], name: &str| copies.iter().filter(|(n, ..)| n == name).count();
    assert_eq!(sent(&first, &picture), 1, "{first:?}");
    let have: HashMap<_, _> = first.into_iter().map(|(name, tag, _)| (name, tag)).collect();

    // Loading a project's files puts other bytes under the same ID, and leaves the design's revision as it was.
    rig.db.sync_projects(sheet_db::repository::projects::Scope::Everything).expect("write the name");
    let version = rig.db.asset_version(&hero).expect("read").expect("stored");
    let revision = rig.db.live_design_revision(&rig.id).expect("read");
    let link = rig.db.design_files(&rig.id).expect("read").expect("linked");
    let assets = link.root.join("designs").join(link.folder.expect("folder")).join("assets");
    let file = std::fs::read_dir(&assets).expect("assets").next().expect("one").expect("file").path();
    std::fs::remove_file(&file).expect("old file");
    let name = format!("sha256-{:x}", <sha2::Sha256 as sha2::Digest>::digest(png(200, 9)));
    std::fs::write(assets.join(&name), png(200, 9)).expect("replace");
    let header = assets.with_file_name("document.json");
    let old = file.file_name().expect("name").to_string_lossy().replace('-', "=");
    std::fs::write(&header, std::fs::read_to_string(&header).expect("header").replace(&old, &name.replace('-', "="))).expect("list it");
    rig.db.sync_projects(sheet_db::repository::projects::Scope::Everything).expect("load");
    assert_eq!(rig.db.live_design_revision(&rig.id).expect("read"), revision);
    let replaced = rig.db.asset_version(&hero).expect("read").expect("stored");
    assert_ne!(replaced, version);
    let old_thumb = have[&thumb].clone();
    let extra = rig.db.create_asset(Some(&rig.id), "extra.png", "image/png", b"more").expect("additional picture");
    // Four bytes remain after the replacement. They fit the new picture exactly.
    let again = mirrored(&rig, have, &[4, 4], || {});
    assert_eq!(sent(&again, &format!("asset:{extra}")), 1);
    let mut names: Vec<_> = again.iter().map(|(name, ..)| name.as_str()).filter(|name| **name == picture || **name == thumb).collect();
    names.sort_unstable();
    assert_eq!(names, [thumb.as_str(), picture.as_str()]);

    // The relay hears whether its copy still holds without being sent it.
    let ask = |have: &str| {
        let src = format!("asset%3A{hero}");
        ureq::get(&format!("http://{}/image", rig.web.server.server_addr())).set("Host", HOST).set("Authorization", &format!("Bearer {}", rig.token))
            .set("X-Sheet-Image", &src).set("X-Sheet-Have", have).call().expect("answer")
    };
    assert_eq!(ask(&replaced).status(), 304);
    let fresh = ask(&version);
    assert_eq!((fresh.status(), fresh.header("X-Sheet-Version")), (200, Some(replaced.as_str())));

    let thumbnail = |have: &str| ureq::get(&format!("http://{}{thumb}", rig.web.server.server_addr()))
        .set("Host", HOST).set("Authorization", &format!("Bearer {}", rig.token)).set("X-Sheet-Have", have).call().expect("answer");
    let fresh = thumbnail(&old_thumb);
    assert_eq!(fresh.status(), 200);
    let version = fresh.header("X-Sheet-Version").expect("thumbnail tag");
    assert_ne!(version, old_thumb);
    assert_eq!(thumbnail(version).status(), 304);
}

#[test]
fn brotli_is_sent_only_to_browsers_that_take_it() {
    for (accepts, takes) in [("gzip, br", true), ("br;q=0.5", true), ("BR", true), ("", false), ("gzip", false), ("br;q=0, identity;q=1", false), ("br; q=0.0", false)] {
        assert_eq!(takes_brotli(accepts), takes, "{accepts}");
    }
}

#[test]
fn a_browser_can_log_itself_out() {
    let rig = Rig::new();
    let other = pair(&rig.web, "Phone");
    let mut open = rig.join(1);
    event(&mut open).expect("open");
    assert_eq!(rig.post("/logout", b"").0, 200);
    while event(&mut open).is_some() {}
    assert_eq!(rig.get("/library", ""), 403);
    assert_eq!(rig.post("/logout", b"").0, 403);
    assert_eq!(rig.web.browsers().iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Phone"]);
    // The relay names one that logged out while this computer was off.
    let hash = rig.browser().hex();
    rig.web.state.end(&["0".repeat(64), hash]).expect("end");
    assert!(rig.web.browsers().is_empty() && rig.db.paired_browsers().expect("saved").is_empty());
    assert_eq!(request(&rig.web, "GET", &rig.at("thumbnail"), &other, 0, "", b"").0, 403);
}

#[test]
fn paired_pages_receive_language_changes_without_a_design_edit() {
    let rig = Rig::new();
    rig.web.set_appearance("blue", "en");
    let (status, mut list) = request(&rig.web, "GET", "/library", &rig.token, 1, "", b"");
    assert_eq!(status, 200);
    let mut receive = || {
        let text = message(&mut list, Instant::now() + Duration::from_secs(5)).expect("list");
        serde_json::from_str::<Library>(&text).expect("library").language
    };
    assert_eq!(receive(), "en");
    for language in ["ja", "ko", "zh-Hans", "en"] {
        rig.web.set_appearance("blue", language);
        assert_eq!(receive(), language);
    }
}

#[test]
fn create_accepts_a_bounded_browser_preview_but_creates_an_empty_design() {
    let rig = Rig::new();
    let create = |n| serde_json::json!({"id":"design_preview","name":"New","document":{"preview":"x".repeat(n)}}).to_string();
    assert_eq!(rig.post("/designs", create(33 * 1024).as_bytes()).0, 413);
    assert_eq!(rig.post("/designs", create(25 * 1024).as_bytes()).0, 200);
    let (_, doc) = rig.db.live_document("design_preview").expect("design");
    assert_eq!(doc.node_count(), 0);
}

#[test]
fn the_list_follows_designs_made_renamed_and_deleted_on_either_side() {
    let rig = Rig::new();
    let (status, mut list) = request(&rig.web, "GET", "/library", &rig.token, 1, "", b"");
    assert_eq!(status, 200);
    let mut names = || {
        let text = message(&mut list, Instant::now() + Duration::from_secs(5)).expect("list");
        let mut names: Vec<_> = serde_json::from_str::<Library>(&text).expect("library").designs.into_iter().map(|d| d.name).collect();
        names.sort();
        names
    };
    assert_eq!(names(), ["Poster"]);
    let made = "design_web";
    for _ in 0..2 { assert_eq!(rig.post("/designs", b"{\"id\":\"design_web\",\"name\":\"Web\"}").0, 200, "asking twice makes one"); }
    assert_eq!(names(), ["Poster", "Web"]);
    rig.db.rename(made, "Desktop").expect("rename");
    assert_eq!(names(), ["Desktop", "Poster"]);
    let mut open = join(&rig.web, &rig.token, made, 1);
    event(&mut open).expect("open");
    assert_eq!(rig.post(&format!("/design/{made}/delete"), b"").0, 200);
    assert_eq!(names(), ["Poster"]);
    while event(&mut open).is_some() {}
    assert_eq!(rig.get(&format!("/design/{made}/live"), ""), 410);
    assert_eq!(rig.post(&format!("/design/{made}/delete"), b"").0, 200, "deleting it again changes nothing");
}

#[test]
fn a_thumbnail_is_drawn_once_for_each_revision() {
    let rig = Rig::new();
    assert_eq!(rig.get(&rig.at("thumbnail"), ""), 204, "nothing to draw");
    rig.insert("<div style='width:200px;height:100px;background:#123456'></div>");
    let (status, mut reader) = request(&rig.web, "GET", &rig.at("thumbnail"), &rig.token, 0, "", b"");
    let mut png = Vec::new();
    reader.read_to_end(&mut png).expect("png");
    assert_eq!(status, 200);
    assert!(png.starts_with(b"\x89PNG"));
    let kept = lock(&rig.web.state.thumbnails)[&rig.id].png.clone();
    assert_eq!(rig.get(&rig.at("thumbnail"), ""), 200);
    assert!(Arc::ptr_eq(&kept, &lock(&rig.web.state.thumbnails)[&rig.id].png));
}

#[test]
fn streams_are_limited_and_released_on_drop() {
    let rig = Rig::new();
    let other = Rig::new();
    let state = &rig.web.state;
    let design = |id: &str| state.design(&rig.db, id).expect("design");
    let ids = [rig.id.clone(), rig.db.create("B").expect("b").id, rig.db.create("C").expect("c").id, rig.db.create("D").expect("d").id];
    let admit = |n: usize, key: usize| state.admit(design(&ids[n]), rig.browser(), &format!("{key:032x}"), "");
    let mut streams: Vec<_> = (0..DESIGN_STREAMS).map(|i| admit(0, i).ok().expect("first")).collect();
    assert_eq!(admit(0, 100).err(), Some(429));
    assert_eq!(request(&rig.web, "GET", &rig.at("live"), &rig.token, 101, "", b"").0, 429);
    streams.extend((DESIGN_STREAMS..LISTENER_STREAMS).map(|i| admit(i / DESIGN_STREAMS, i).ok().expect("more")));
    assert_eq!(admit(3, 200).err(), Some(503));
    assert!(rig.browser().connected());
    drop(streams);
    assert!(!rig.browser().connected());
    assert!(admit(3, 200).is_ok());
    drop(other);
}

#[test]
fn pictures_only_connect_to_public_addresses() {
    let public = |address: &str| image::public_address(address.parse().expect("IP address"));
    for address in [
        "0.0.0.0", "127.5.4.3", "10.1.2.3", "172.16.0.1", "192.168.0.1", "100.64.2.5", "169.254.169.254",
        "192.0.2.8", "224.0.0.1", "255.255.255.255", "::", "::1", "fc00::1", "fe80::1", "ff02::1",
        "::ffff:127.0.0.1", "::ffff:10.0.0.1", "64:ff9b::a00:1", "2002:7f00:1::1", "2001:db8::1",
    ] {
        assert!(!public(address), "{address}");
    }
    assert!(public("1.1.1.1") && public("2606:4700:4700::1111"));
    let upstream = Server::http("127.0.0.1:0").expect("local server");
    let rig = Rig::new();
    assert_eq!(rig.get("/image", &format!("http://{}/private.png", upstream.server_addr())), 404);
    assert_eq!(rig.get("/image", "/etc/passwd"), 404);
    assert!(upstream.try_recv().expect("no connection").is_none());
}

#[test]
fn picture_delivery_enforces_one_deadline_and_stops_on_removal() {
    use std::io::ErrorKind;
    let rig = Rig::new();
    let browser = rig.browser();
    let mut body = image::Delivery { data: Cursor::new(Arc::from(&b"example"[..])), deadline: Instant::now() + GUEST_TTL, browser: &browser };
    assert_eq!(body.read(&mut [0]).expect("first byte"), 1);
    body.deadline = Instant::now();
    assert_eq!(body.read(&mut [0]).expect_err("deadline").kind(), ErrorKind::TimedOut);
    body.deadline = Instant::now() + GUEST_TTL;
    rig.web.remove(&browser.id).expect("remove");
    assert_eq!(body.read(&mut [0]).expect_err("removed").kind(), ErrorKind::ConnectionAborted);
}

#[test]
fn slow_pictures_share_a_download_without_holding_http_workers_or_stale_access() {
    let upstream = Server::http("127.0.0.1:0").expect("image host");
    let src = format!("http://{}/image.png", upstream.server_addr());
    let picture = include_bytes!("../../../sheet-shaders/data/noise.png");
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let id = db.create("Poster").expect("design").id;
    let fixture = ureq::AgentBuilder::new().try_proxy_from_env(false).timeout(Duration::from_secs(4)).build();
    let web = Web::with_agent(&path, HOST.into(), 0, fixture).expect("web");
    let rig = Rig::over(dir, path, db, id, web);
    let receive = || upstream.recv_timeout(Duration::from_secs(2)).expect("receive").expect("download");
    let send = |req: Request| req.respond(Response::from_data(picture.to_vec())).expect("picture");
    let get = |src: &str| request(&rig.web, "GET", "/image", &rig.token, 0, src, b"");
    std::thread::scope(|scope| {
        let waiting: Vec<_> = (0..=WORKERS).map(|_| scope.spawn(|| get(&src))).collect();
        let download = receive();
        let deadline = Instant::now() + Duration::from_secs(2);
        while lock(&rig.web.state.pictures).waiting.get(&src).map(Vec::len) != Some(waiting.len()) {
            assert!(Instant::now() < deadline, "all requests coalesced");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(event(&mut rig.join(1)).is_some());
        send(download);
        for task in waiting {
            let (status, mut body) = task.join().expect("response");
            let mut bytes = Vec::new();
            body.read_to_end(&mut bytes).expect("read");
            assert_eq!(status, 200);
            assert_eq!(bytes, picture);
        }
        assert!(upstream.try_recv().expect("single request").is_none());
        let second = format!("{src}?2");
        let get = &get;
        let pending = scope.spawn(move || get(&second).0);
        let download = receive();
        rig.web.remove(&rig.browser().id).expect("remove");
        send(download);
        assert_eq!(pending.join().expect("response"), 403);
    });
}

#[test]
fn waiting_pages_leave_workers_free_and_wake_on_the_shared_commit() {
    let rig = Rig::new();
    let other = rig.db.create("Other").expect("design").id;
    let mut streams: Vec<_> = (0..=WORKERS).map(|i| {
        let mut stream = rig.join(i);
        let first = event(&mut stream).expect("first");
        assert_eq!(first.document.expect("document").name, "Poster");
        assert_eq!(first.you.as_deref(), Some("Chrome on macOS"));
        stream
    }).collect();
    until(&mut streams[0], |u| u.guests.as_ref().is_some_and(|g| g.len() == WORKERS + 1));
    let edit = Transaction::new("Agent", vec![Operation::PageSetName { name: Some("Live".into()) }]);
    rig.db.apply(&other, 0, &edit, "agent").expect("unrelated commit");
    Db::open_worker(&rig.path).expect("agent connection").apply(&rig.id, 0, &edit, "agent").expect("commit");
    for stream in &mut streams {
        let u = until(stream, |u| u.change.is_some());
        assert!(u.document.is_none());
        assert_eq!(u.change.expect("delta").rest.expect("page").pages()[0].name, "Live");
    }
    rig.web.remove(&rig.browser().id).expect("remove");
    for stream in &mut streams { while event(stream).is_some() {} }
}

#[test]
fn cache_keys_match_the_published_files() {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(include_bytes!("../../web/app.js.gz").as_slice());
    hash.update(include_bytes!("../../web/app.wasm.br").as_slice());
    let digest = format!("{:x}", hash.finalize());
    let html = include_str!("../../web/index.html");
    for path in ["/app.js", "/app.wasm"] {
        assert!(html.contains(&format!("{path}?v={}", &digest[..16])));
    }
}

#[test]
fn only_the_owners_address_and_the_apps_own_files_are_served() {
    let rig = Rig::new();
    let check = "/.well-known/sheet-viewer";
    let (status, mut probe) = request(&rig.web, "GET", check, "", 0, "", b"");
    let mut body = String::new();
    probe.read_to_string(&mut body).expect("probe");
    assert_eq!((status, body.as_str()), (200, rig.web.probe()));
    for route in [check, "/", "/library", &rig.at("live")] {
        assert_eq!(request_to(&rig.web, "other.example", "GET", route, &rig.token, 0, "", b"").0, 404);
    }
    for page in ["/", &format!("/design/{}", rig.id)] {
        let (status, mut root) = request(&rig.web, "GET", page, "", 0, "", b"");
        let mut html = String::new();
        root.read_to_string(&mut html).expect("page");
        assert_eq!(status, 200);
        assert!(html.contains("/app.wasm?v=") && !html.contains("Poster"));
    }
    let (status, script) = request(&rig.web, "GET", "/app.js", "", 0, "", b"");
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(script).read_to_end(&mut bytes).expect("valid gzip");
    assert!(status == 200 && !bytes.is_empty());
    // This browser doesn't say it reads Brotli, so it gets the program as it is.
    let (status, mut program) = request(&rig.web, "GET", "/app.wasm", "", 0, "", b"");
    let mut bytes = Vec::new();
    program.read_to_end(&mut bytes).expect("program");
    assert!(status == 200 && bytes.starts_with(b"\0asm"));
    assert!(include_str!("../../web/index.html").contains(&format!("data-size=\"{}\"", bytes.len())));
    for name in sheet_icons::FILES { assert_eq!(rig.get(&format!("/icons/{name}"), ""), 200, "{name}"); }
    assert_eq!(rig.get("/icons/other.json.z", ""), 404);
    for route in ["/mcp", "/api/asset/1", "/api/handoff/foo", "/session", "/pair", &rig.at("edit"), &rig.at("mcp")] {
        assert_eq!(rig.get(route, ""), 404, "{route}");
    }
    assert_eq!(rig.post("/library", b"").0, 404);
}

#[test]
fn a_picture_not_stored_yet_is_worth_asking_for_again() {
    let rig = Rig::new();
    let picture = include_bytes!("../../../sheet-shaders/data/noise.png");
    let stored = rig.db.create_asset(Some(&rig.id), "one", "image/png", picture).expect("asset");
    assert_eq!(rig.get("/image", &format!("asset%3A{stored}")), 200);
    let mut stream = TcpStream::connect(rig.web.server.server_addr().to_ip().expect("loopback")).expect("connect");
    write!(stream, "GET /image HTTP/1.1\r\nHost: {HOST}\r\nAuthorization: Bearer {}\r\nX-Sheet-Image: asset:missing\r\nConnection: close\r\n\r\n", rig.token).expect("request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("response");
    assert!(response.starts_with("HTTP/1.1 404 ") && response.to_ascii_lowercase().contains("x-sheet-stale: 1"));
}

fn git_project(root: &std::path::Path) -> (Db, String, Web) {
    use sheet_db::repository::projects::Scope;
    let git = |args: &[&str]| run_git(root, args);
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Sheet Test"]);
    git(&["config", "user.email", "sheet@example.test"]);
    git(&["config", "commit.gpgsign", "false"]);
    git(&["config", "core.hooksPath", ".git/no-hooks"]);
    let path = root.join("sheet.db");
    let db = Db::open(&path).expect("db");
    db.open_project(root).expect("open");
    let id = db.create_in_project("Shared", Some(root)).expect("design").id;
    db.sync_projects(Scope::Everything).expect("write");
    let web = Web::start(&path, HOST.into(), 0).expect("web");
    (db, id, web)
}

fn run_git(root: &std::path::Path, args: &[&str]) {
    let result = std::process::Command::new("git").current_dir(root).args(args).output().expect("git");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}

#[test]
fn history_leaves_out_previous_occupants_of_the_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("project");
    let (db, id, web) = git_project(&root);
    let files = db.design_files(&id).expect("files").expect("project");
    let header = root.join("designs").join(files.folder.expect("folder")).join("document.json");
    let saved = std::fs::read(&header).expect("shared header");
    std::fs::write(&header, r#"{"id":"design_other"}"#).expect("old header");
    run_git(&root, &["add", "designs"]);
    run_git(&root, &["commit", "-qm", "Other subject"]);
    std::fs::write(&header, saved).expect("replace");
    run_git(&root, &["commit", "-qam", "Shared subject"]);
    let token = pair(&web, "Chrome");
    let mut stream = join(&web, &token, &id, 1);
    let update = until(&mut stream, |u| u.git.as_ref().is_some_and(|g| !g.commits.is_empty()));
    let commits = update.git.expect("history").commits;
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].subject, "Shared subject");
}

#[test]
fn an_unstaged_rename_of_a_user_file_changes_the_live_git_status() {
    use sheet_db::repository::projects::FOLDER;
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("project");
    let (db, id, web) = git_project(&root);
    let files = db.design_files(&id).expect("files").expect("project");
    let folder = root.join(FOLDER).join(files.folder.expect("folder"));
    let note = folder.join("notes.txt");
    let moved = folder.join("renamed.txt");
    std::fs::write(&note, "local note").expect("write note");
    run_git(&root, &["add", "designs"]);
    run_git(&root, &["commit", "-qm", "Add notes"]);
    let token = pair(&web, "Chrome");
    let mut stream = join(&web, &token, &id, 1);
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| !g.uncommitted && !g.commits.is_empty()));
    std::fs::rename(&note, &moved).expect("rename");
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| g.uncommitted));
    std::fs::rename(&moved, &note).expect("undo rename");
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| !g.uncommitted));
    assert_eq!(std::fs::read_to_string(note).expect("preserved"), "local note");
}

#[test]
fn a_soft_reset_without_reflogs_invalidates_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("project");
    let (_db, id, web) = git_project(&root);
    let git = |args: &[&str]| run_git(&root, args);
    git(&["config", "core.logAllRefUpdates", "false"]);
    git(&["commit", "--allow-empty", "-qm", "Before design"]);
    git(&["add", "designs"]);
    git(&["commit", "-qm", "Add design"]);
    let token = pair(&web, "Chrome");
    let mut stream = join(&web, &token, &id, 1);
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| !g.uncommitted && g.commits.len() == 1));
    git(&["reset", "--soft", "HEAD^"]);
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| g.uncommitted && g.commits.is_empty()));
}

#[test]
fn history_follows_git_without_a_design_save() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("project");
    let git = |args: &[&str]| run_git(&root, args);
    let (_db, id, web) = git_project(&root);
    let token = pair(&web, "Chrome");
    let mut stream = join(&web, &token, &id, 1);
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| g.uncommitted && g.branch.as_deref() == Some("main")));
    git(&["add", "designs"]);
    git(&["commit", "-qm", "Add poster"]);
    let u = until(&mut stream, |u| u.git.as_ref().is_some_and(|g| !g.uncommitted && !g.commits.is_empty()));
    assert!(u.document.is_none() && u.change.is_none());
    let git_state = u.git.expect("history");
    assert_eq!(git_state.commits[0].subject, "Add poster");
    assert!(!serde_json::to_string(&git_state).expect("json").contains("example.test"));
    git(&["switch", "-qc", "studio/review"]);
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| g.branch.as_deref() == Some("studio/review")));
}

#[test]
fn svg_exports_return_the_selected_art_and_its_notes_without_changing_legacy_downloads() {
    let rig = Rig::new();
    rig.insert("<div style='position:absolute;left:10px;top:10px;width:80px;height:40px;background:red;backdrop-filter:blur(4px)'>Hi</div>\
                <div style='position:absolute;left:110px;top:10px;width:20px;height:40px;background:blue'></div>\
                <div style='position:absolute;left:210px;top:10px;width:20px;height:40px;background:green'></div>");
    let (_, doc) = rig.db.live_document(&rig.id).expect("document");
    let mut request = serde_json::json!({"format":"svg", "scale":2, "root":doc.roots[0]});
    let export = |request: &serde_json::Value| {
        let (status, body) = rig.post(&rig.at("export"), request.to_string().as_bytes());
        assert_eq!(status, 200, "{body}");
        body
    };
    let legacy = export(&request);
    assert!(legacy.contains("<svg") && legacy.contains("<text"), "{legacy}");
    request["svg"] = serde_json::json!({"additionalRoots":[doc.roots[1]], "outlineText":true});
    let file: serde_json::Value = serde_json::from_str(&export(&request)).expect("SVG and notes");
    let svg = file["svg"].as_str().expect("markup");
    assert!(svg.contains("viewBox=\"0 0 120 40\"") && !svg.contains("<text") && svg.contains("<path"), "{svg}");
    assert!(file["notes"].as_array().expect("notes").iter().any(|note| note.as_str().is_some_and(|s| s.contains("Backdrop blur"))));
    request["root"] = serde_json::Value::Null;
    assert_eq!(rig.post(&rig.at("export"), request.to_string().as_bytes()).0, 400);
    request["root"] = serde_json::json!(doc.roots[0]);
    request["format"] = serde_json::json!("png");
    assert_eq!(rig.post(&rig.at("export"), request.to_string().as_bytes()).0, 400);

    // SVG 409 refusals include X-Sheet-Svg only when SVG options were requested.
    let tagged_body = serde_json::json!({"format":"svg", "scale":1, "root":"no_such_node", "svg":{"additionalRoots":[],"outlineText":false}}).to_string();
    let (status, headers, _) = rig.post_headers(&rig.at("export"), tagged_body.as_bytes());
    assert_eq!(status, 409, "{headers}");
    assert!(headers.to_ascii_lowercase().contains("x-sheet-svg: 1"), "{headers}");
    let legacy_body = serde_json::json!({"format":"svg", "scale":1, "root":"no_such_node"}).to_string();
    let (status, headers, _) = rig.post_headers(&rig.at("export"), legacy_body.as_bytes());
    assert_eq!(status, 409, "{headers}");
    assert!(!headers.to_ascii_lowercase().contains("x-sheet-svg:"), "{headers}");
}

#[test]
fn disabled_relay_never_starts_even_with_saved_browser_state() {
    if Web::relay_enabled() { return; }
    let dir = tempfile::tempdir().expect("library");
    let path = dir.path().join("sheet.db");
    assert!(matches!(Web::hosted(&path), Err(e) if e.contains("disabled")));
    assert!(!path.exists(), "check before starting a server or opening a database");
    let db = Db::open(&path).expect("db");
    let browser = db.pair_browser_with_sync("Laptop", &[3; 32], true).expect("pair");
    assert!(!Web::needed(&db));
    db.unpair_browser(&browser.id).expect("unpair");
    assert!(db.pending_web_removal().expect("pending").is_some());
    assert!(!Web::needed(&db));
    let id = db.create("Shared").expect("design").id;
    db.set_public(&id, true).expect("public");
    assert!(!Web::needed(&db));
}
