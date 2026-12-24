use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;

#[test]
fn open_streams_keep_their_slot_until_the_writer_leaves() {
    let mut room = Room::default();
    let now = Instant::now();
    let first = room.join("guest", now).expect("join");
    let later = now + GUEST_TTL * 2;
    assert!(room.active(later).is_empty());
    for _ in 1..MAX_STREAMS { assert_eq!(room.join("guest", later), Some(first.clone())); }
    assert_eq!(room.active(later), [first]);
    assert!(room.join("guest", later).is_none());
    for _ in 0..MAX_STREAMS { room.leave("guest"); }
    assert!(room.active(later).is_empty());
}

#[test]
fn guest_names_are_unique_stable_bounded_and_expire() {
    let mut room = Room::default();
    let now = Instant::now();
    let first = room.visit("0", now).expect("join");
    for i in 1..64 {
        let guest = room.visit(&i.to_string(), now).expect("join");
        assert_ne!(guest.name, first.name);
    }
    assert_eq!(room.visit("65", now), None);
    assert_eq!(room.visit("0", now + Duration::from_secs(4)), Some(first.clone()));
    assert_eq!(room.active(now + GUEST_TTL), vec![first]);
    assert!(room.active(now + GUEST_TTL * 2).is_empty());
}

use std::io::{BufRead, BufReader};
use sheet_model::{Operation, Transaction, guest::Update, html};

fn request(viewer: &Viewer, method: &str, host: &str, route: &str, token: &str, guest: usize, image: &str) -> (u16, BufReader<TcpStream>) {
    let addr = viewer.server.server_addr().to_ip().expect("loopback");
    assert!(addr.ip().is_loopback());
    let mut stream = TcpStream::connect(addr).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(4))).expect("timeout");
    write!(stream, "{method} {route} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nX-Sheet-Guest: {guest:032x}\r\nX-Sheet-Image: {image}\r\nConnection: close\r\n\r\n").expect("request");
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut headers).expect("header") > 0);
    }
    if route.starts_with("/design/") { assert!(headers.contains("no-store")); }
    (headers.split_whitespace().nth(1).expect("status").parse().expect("number"), reader)
}

fn join(viewer: &Viewer, link: &Link, guest: usize) -> BufReader<TcpStream> {
    let path = format!("/design/{}/live", link.design.target.design);
    let (status, reader) = request(viewer, "GET", viewer.host(), &path, &link.token, guest, "");
    assert_eq!(status, 200);
    reader
}

fn event(reader: &mut BufReader<TcpStream>) -> Option<Update> {
    event_before(reader, Instant::now() + Duration::from_secs(5))
}

fn event_before(reader: &mut BufReader<TcpStream>, end: Instant) -> Option<Update> {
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
            return Some(serde_json::from_slice(data).expect("update"));
        }
    }
}

fn until(reader: &mut BufReader<TcpStream>, accept: impl Fn(&Update) -> bool) -> Update {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let update = event_before(reader, end).expect("open stream");
        if accept(&update) { return update; }
        assert!(Instant::now() < end, "missing update");
    }
}

fn share(viewer: &Viewer, design: &str) -> Link {
    viewer.share(Target { design: design.into(), page: None }).expect("link")
}

#[test]
fn writer_capacity_is_shared_across_links_and_released_on_drop() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let id = Db::open(&path).expect("db").create("Shared").expect("design").id;
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let links = [share(&viewer, &id), share(&viewer, &id), share(&viewer, &id)];
    let admit = |n: usize, key: usize| viewer.state.admit(links[n].design.clone(), &format!("{key:032x}"));
    let mut streams: Vec<_> = (0..LINK_STREAMS).map(|i| admit(0, i).expect("first link")).collect();
    assert_eq!(admit(0, 100).err(), Some(429));
    let route = format!("/design/{id}/live");
    assert_eq!(request(&viewer, "GET", viewer.host(), &route, &links[0].token, 101, "").0, 429);
    assert_eq!(links[0].guests().len(), LINK_STREAMS);
    streams.extend((LINK_STREAMS..LISTENER_STREAMS - 1).map(|i| admit(1, i).expect("second link")));
    let last = std::thread::scope(|scope| {
        let attempts: Vec<_> = (0..WORKERS).map(|i| scope.spawn(move || admit(2, i))).collect();
        attempts.into_iter().filter_map(|a| a.join().expect("admission").ok()).collect::<Vec<_>>()
    });
    assert_eq!(last.len(), 1);
    assert_eq!(links[2].guests().len(), 1);
    assert_eq!(request(&viewer, "GET", viewer.host(), &route, &links[2].token, 101, "").0, 503);
    drop(last);
    assert!(links[2].guests().is_empty());
    assert!(event(&mut join(&viewer, &links[2], 101)).is_some());
}

#[test]
fn a_stale_picture_is_distinct_from_a_missing_file_without_disclosing_either() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let id = db.create("Shared").expect("design").id;
    let empty = db.live_document(&id).expect("initial").1;
    let plan = empty.import_html("<img src='asset:missing'>", html::Target::Append { parent: None }).expect("import");
    db.apply(&id, 0, &Transaction::new("Insert", plan.operations), "test").expect("insert");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = share(&viewer, &id);
    let stale = || {
        let mut stream = TcpStream::connect(viewer.server.server_addr().to_ip().expect("loopback")).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(4))).expect("timeout");
        write!(stream, "GET /design/{id}/image HTTP/1.1\r\nHost: viewer.example\r\nAuthorization: Bearer {}\r\nX-Sheet-Image: asset:missing\r\nConnection: close\r\n\r\n", link.token).expect("request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("response");
        let (head, body) = response.split_once("\r\n\r\n").expect("headers");
        assert!(head.starts_with("HTTP/1.1 404 "));
        assert_eq!(body, "Unavailable");
        head.to_ascii_lowercase().contains("x-sheet-stale: 1")
    };
    assert!(!stale());
    link.show(1, &empty, Vec::new, [0.; 2]);
    assert!(stale());
}

#[test]
fn shared_pictures_only_connect_to_public_addresses() {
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
    let src = format!("http://{}/private.png", upstream.server_addr());
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let id = db.create("Shared").expect("design").id;
    let doc = db.live_document(&id).expect("initial").1;
    let plan = doc.import_html(&format!("<img src='{src}'>"), html::Target::Append { parent: None }).expect("import");
    db.apply(&id, 0, &Transaction::new("Insert", plan.operations), "test").expect("insert");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = share(&viewer, &id);
    assert_eq!(request(&viewer, "GET", viewer.host(), &format!("/design/{id}/image"), &link.token, 0, &src).0, 404);
    assert!(upstream.try_recv().expect("no connection").is_none());
}

#[test]
fn unused_and_hidden_styles_do_not_authorize_picture_bytes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let id = db.create("Shared").expect("design").id;
    let picture = include_bytes!("../../../sheet-shaders/data/noise.png");
    let asset = |name: &str| db.create_asset(Some(&id), name, "image/png", picture).expect("asset");
    let (shown, other) = (asset("shown"), asset("other"));
    assert_ne!(shown, other);
    let html = format!("<style>
        .hidden, .unused {{background-image:url(asset:{other})}}
        .visible {{background-image:url(asset:{other})}}
        .visible {{background-image:var(--photo)}}
        </style><div class='visible' style='--photo:url(asset:{shown})'></div><div class='hidden'></div>");
    let doc = db.live_document(&id).expect("initial").1;
    let plan = doc.import_html(&html, html::Target::Append { parent: None }).expect("import");
    db.apply(&id, 0, &Transaction::new("Insert", plan.operations), "test").expect("insert");
    let (revision, visible) = db.live_document(&id).expect("saved");
    let hide = Operation::LayerSetState { id: visible.roots[1].clone(), state: sheet_model::LayerState { hidden: true, locked: false } };
    let hidden = Arc::new(visible.apply(&Transaction::new("Hide", vec![hide])).expect("hide").document);
    assert!(hidden.for_guests().to_json().contains(&other));
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = share(&viewer, &id);
    let get = |asset: &str| request(&viewer, "GET", viewer.host(), &format!("/design/{id}/image"), &link.token, 0, &format!("asset:{asset}")).0;
    assert_eq!(get(&other), 200);
    link.show(revision, &hidden, Vec::new, [0.; 2]);
    assert_eq!(get(&shown), 200);
    assert_eq!(get(&other), 404);
    link.show(revision, &visible, Vec::new, [0.; 2]);
    assert_eq!(get(&other), 200);
}

#[test]
fn a_boxless_layer_allows_its_painted_children_but_not_its_background() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let id = db.create("Shared").expect("design").id;
    let picture = include_bytes!("../../../sheet-shaders/data/noise.png");
    let child = db.create_asset(Some(&id), "child", "image/png", picture).expect("child");
    let wrapper = db.create_asset(Some(&id), "wrapper", "image/png", picture).expect("wrapper");
    let html = format!("<div style='display:contents;opacity:0;background-image:url(asset:{wrapper})'><img src='asset:{child}' width='40' height='40'></div>");
    let doc = db.live_document(&id).expect("initial").1;
    let plan = doc.import_html(&html, html::Target::Append { parent: None }).expect("import");
    db.apply(&id, 0, &Transaction::new("Insert", plan.operations), "test").expect("insert");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = share(&viewer, &id);
    let get = |asset: &str| request(&viewer, "GET", viewer.host(), &format!("/design/{id}/image"), &link.token, 0, &format!("asset:{asset}")).0;
    assert_eq!(get(&child), 200);
    assert_eq!(get(&wrapper), 404);
}

#[test]
fn guest_container_queries_use_the_intrinsic_height_of_pictures() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let id = db.create("Shared").expect("design").id;
    let picture = include_bytes!("../../../sheet-shaders/data/noise.png");
    let first = db.create_asset(Some(&id), "first", "image/png", picture).expect("first");
    let tall = db.create_asset(Some(&id), "tall", "image/png", picture).expect("tall");
    let short = db.create_asset(Some(&id), "short", "image/png", picture).expect("short");
    let html = format!("<style>
        .caption {{height:1px;background-image:url(asset:{short})}}
        @container (min-height:32px) {{.caption {{background-image:url(asset:{tall})}}}}
        </style><div style='width:300px;height:340px'><div style='container-type:size;width:300px'><img style='display:block' src='asset:{first}'><div class='caption'></div></div></div>");
    let doc = db.live_document(&id).expect("initial").1;
    let plan = doc.import_html(&html, html::Target::Append { parent: None }).expect("import");
    db.apply(&id, 0, &Transaction::new("Insert", plan.operations), "test").expect("insert");
    let doc = db.live_document(&id).expect("saved").1.for_guests();
    let images = sheet_render::Images::supplied(|_| {});
    let height = || {
        let (styled, layout) = sheet_render::lay_out(&doc, &None, &images);
        sheet_render::container_sizes(&styled, &layout)[&doc.index().children(&doc.roots[0])[0]].1
    };
    let before = height();
    assert!(before < 32., "empty height: {before}");
    let decoded = sheet_render::Images::embedded(Arc::new(|_| Some(picture.to_vec())));
    let src = format!("asset:{first}");
    images.supply(&src, decoded.get(&src));
    let after = height();
    assert!(after >= 32., "resolved height: {after}");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = share(&viewer, &id);
    let get = |asset: &str| request(&viewer, "GET", viewer.host(), &format!("/design/{id}/image"), &link.token, 0, &format!("asset:{asset}")).0;
    assert_eq!(get(&first), 200);
    assert_eq!(get(&tall), 200);
    assert_eq!(get(&short), 404);
}

#[test]
fn picture_delivery_enforces_one_deadline_and_stops_on_revocation() {
    use std::io::ErrorKind;
    let revoked = AtomicBool::new(false);
    let mut body = image::Delivery {
        data: Cursor::new(Arc::from(&b"example"[..])), deadline: Instant::now() + GUEST_TTL, revoked: &revoked,
    };
    assert_eq!(body.read(&mut [0]).expect("first byte"), 1);
    body.deadline = Instant::now();
    assert_eq!(body.read(&mut [0]).expect_err("deadline").kind(), ErrorKind::TimedOut);
    body.deadline = Instant::now() + GUEST_TTL;
    revoked.store(true, Ordering::Release);
    assert_eq!(body.read(&mut [0]).expect_err("revocation").kind(), ErrorKind::ConnectionAborted);
}

#[test]
fn slow_pictures_share_a_download_without_holding_http_workers_or_stale_access() {
    let upstream = Server::http("127.0.0.1:0").expect("image host");
    let src = format!("http://{}/image.png", upstream.server_addr());
    let picture = include_bytes!("../../../sheet-shaders/data/noise.png");
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let id = db.create("Shared").expect("design").id;
    let empty = db.live_document(&id).expect("initial").1;
    let plan = empty.import_html(&format!("<img src='{src}'>"), html::Target::Append { parent: None }).expect("import");
    db.apply(&id, 0, &Transaction::new("Insert", plan.operations), "test").expect("insert");
    let (revision, saved) = db.live_document(&id).expect("saved");
    let fixture = ureq::AgentBuilder::new().try_proxy_from_env(false).timeout(Duration::from_secs(4)).build();
    let viewer = Viewer::with_agent(&path, "viewer.example".into(), 0, fixture).expect("viewer");
    let link = share(&viewer, &id);
    let other = share(&viewer, &db.create("Other").expect("design").id);
    let get = |token: &str| request(&viewer, "GET", viewer.host(), &format!("/design/{id}/image"), token, 0, &src);
    let receive = || upstream.recv_timeout(Duration::from_secs(2)).expect("receive").expect("download");
    let send = |req: Request| req.respond(Response::from_data(picture.to_vec())).expect("picture");
    std::thread::scope(|scope| {
        let waiting: Vec<_> = (0..=WORKERS).map(|_| scope.spawn(|| get(&link.token))).collect();
        let download = receive();
        let deadline = Instant::now() + Duration::from_secs(2);
        while lock(&link.design.remote).waiting.get(&src).map(Vec::len) != Some(waiting.len()) {
            assert!(Instant::now() < deadline, "all requests coalesced");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(event(&mut join(&viewer, &other, 1)).is_some());
        send(download);
        for task in waiting {
            let (status, mut body) = task.join().expect("response");
            let mut bytes = Vec::new();
            body.read_to_end(&mut bytes).expect("read");
            assert_eq!(status, 200);
            assert_eq!(bytes, picture);
        }
        assert!(upstream.try_recv().expect("single request").is_none());
        let preview = share(&viewer, &id);
        let token = preview.token.clone();
        let pending = scope.spawn(move || get(&token));
        let download = receive();
        preview.show(revision, &empty, Vec::new, [0.; 2]);
        send(download);
        assert_eq!(pending.join().expect("response").0, 404);
        assert_eq!(get(&preview.token).0, 404);
        preview.show(revision, &saved, Vec::new, [0.; 2]);
        assert_eq!(get(&preview.token).0, 200);
        let revoked = share(&viewer, &id);
        let token = revoked.token.clone();
        let pending = scope.spawn(move || get(&token));
        let download = receive();
        drop(revoked);
        send(download);
        assert_eq!(pending.join().expect("response").0, 410);
    });
}

#[test]
fn waiting_guests_leave_render_workers_free_and_wake_on_the_shared_commit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("Shared").expect("design").id;
    let other = db.create("Private").expect("design").id;
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = share(&viewer, &design);
    let mut streams: Vec<_> = (0..=WORKERS).map(|i| {
        let mut stream = join(&viewer, &link, i);
        let first = event(&mut stream).expect("first");
        assert_eq!(first.document.expect("document").name, "Shared");
        assert_eq!(first.you, Some(link.guests()[i].name.clone()));
        stream
    }).collect();
    until(&mut streams[0], |u| u.guests.as_ref().is_some_and(|g| g.len() == WORKERS + 1));
    let edit = Transaction::new("Agent", vec![Operation::PageSetName { name: Some("Live".into()) }]);
    db.apply(&other, 0, &edit, "agent").expect("unrelated commit");
    viewer.set_accent("teal");
    viewer.set_accent("Not an accent");
    for stream in &mut streams {
        let u = until(stream, |u| u.accent.is_some());
        assert_eq!(u.accent.as_deref(), Some("teal"));
        assert!(u.change.is_none() && u.document.is_none());
    }
    Db::open_worker(&path).expect("agent connection").apply(&design, 0, &edit, "agent").expect("commit");
    for stream in &mut streams {
        let u = until(stream, |u| u.change.is_some());
        assert!(u.document.is_none());
        assert_eq!(u.change.expect("delta").rest.expect("page").pages()[0].name, "Live");
    }
    drop(link);
    for stream in &mut streams { assert_eq!(event(stream), None); }
}

#[test]
fn viewer_cache_keys_match_both_published_assets() {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(include_bytes!("../../viewer/viewer.js.gz").as_slice());
    hash.update(include_bytes!("../../viewer/viewer.wasm.gz").as_slice());
    let digest = format!("{:x}", hash.finalize());
    let html = include_str!("../../viewer/index.html");
    for path in ["/viewer.js", "/viewer.wasm"] {
        assert!(html.contains(&format!("{path}?v={}", &digest[..16])));
    }
}

#[test]
fn viewer_is_pinned_to_one_live_design_and_serves_only_rendered_content() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("Shared").expect("design").id;
    let private = db.create("Private").expect("other design").id;
    let picture = include_bytes!("../../../sheet-shaders/data/noise.png");
    let allowed = db.create_asset(Some(&design), "one", "image/png", picture).expect("asset");
    let secret = db.create_asset(Some(&private), "two", "image/png", b"private").expect("other asset");
    let markup = format!("<img src='asset:{allowed}' title='private-note'><div><img src='asset:{secret}'>private-text</div>");
    let plan = db.get(&design).expect("design").document.import_html(&markup, html::Target::Append { parent: None }).expect("import");
    db.apply(&design, 0, &Transaction::new("Insert", plan.operations), "test").expect("insert");
    let hidden = db.get(&design).expect("design").document.roots[1].clone();
    let hide = Operation::LayerSetState { id: hidden.clone(), state: sheet_model::LayerState { hidden: true, locked: false } };
    db.apply(&design, 1, &Transaction::new("Hide", vec![hide]), "test").expect("hide");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = share(&viewer, &design);
    let second = share(&viewer, &private);
    let base = format!("/design/{design}");
    let url = link.url();
    let token = url.strip_prefix(&format!("https://viewer.example{base}#")).expect("fragment");
    let get = |route: &str, key: &str, image: &str| request(&viewer, "GET", viewer.host(), route, key, 1, image);
    let check = "/.well-known/sheet-viewer";
    let (status, mut probe) = get(check, "", "");
    let mut body = String::new();
    probe.read_to_string(&mut body).expect("probe");
    assert_eq!((status, body.as_str()), (200, viewer.probe()));
    assert_ne!(viewer.probe(), token);
    assert_eq!(request(&viewer, "GET", "other.example", check, "", 0, "").0, 404);
    let (status, mut root) = get(&base, "", "");
    let mut html = String::new();
    root.read_to_string(&mut html).expect("page");
    assert_eq!(status, 200);
    assert!(html.contains("/viewer.wasm?v=") && !html.contains(token) && !html.contains("Shared</"));
    for (path, magic) in [("/viewer.wasm", b"\0asm".as_slice()), ("/viewer.js", &[])] {
        let (status, file) = get(path, "", "");
        assert_eq!(status, 200);
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(file).read_to_end(&mut bytes).expect("valid gzip");
        assert!(!bytes.is_empty() && bytes.starts_with(magic));
    }
    for action in ["live", "image"] {
        let route = format!("{base}/{action}");
        for wrong in ["", "wrong", &second.token, &design] { assert_eq!(get(&route, wrong, "").0, 403); }
        assert_eq!(get(&format!("/design/{private}/{action}"), token, "").0, 403);
        assert_eq!(request(&viewer, "GET", "other.example", &route, token, 0, "").0, 404);
        assert_eq!(request(&viewer, "POST", viewer.host(), &route, token, 0, "").0, 404);
    }
    for route in ["/mcp", "/api/asset/1", "/api/handoff/foo", "/page/0/1", "/session", "/fast/0", "/tile/0/4/0/0"] {
        assert_eq!(get(route, token, "").0, 404);
        assert_eq!(get(&format!("{base}{route}"), token, "").0, 404);
    }
    let old = second.token.clone();
    drop(second);
    let replacement = share(&viewer, &private);
    assert_ne!(replacement.token, old);
    assert_eq!(get(&format!("/design/{private}/live"), &old, "").0, 403);
    assert!(link.guests().is_empty());
    let mut stream = join(&viewer, &link, 1);
    let first = event(&mut stream).expect("open");
    let sent = serde_json::to_string(&first).expect("serialized");
    assert!(!sent.contains("private-") && !sent.contains(&hidden) && !sent.contains(&secret) && !sent.contains(token));
    let image = |src: &str| get(&format!("{base}/image"), token, src);
    for src in [format!("asset:{secret}"), "/etc/passwd".into(), "http://localhost".into()] {
        assert_eq!(image(&src).0, 404);
    }
    let (status, mut response) = image(&format!("asset%3A{allowed}"));
    let mut bytes = Vec::new();
    response.read_to_end(&mut bytes).expect("read");
    assert_eq!(status, 200);
    assert_eq!(bytes, picture);
    db.set_archived(&design, true).expect("archive");
    assert_eq!(image(&format!("asset:{allowed}")).0, 410);
    assert_eq!(get(&format!("{base}/live"), token, "").0, 410);
    assert_eq!(event(&mut stream), None);
}

#[test]
fn unsaved_previews_move_and_resize_without_sending_the_page_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("Shared").expect("design").id;
    let doc = db.get(&design).expect("design").document;
    let plan = doc.import_html("<div style='width:100px;height:60px'></div><div></div>", html::Target::Append { parent: None }).expect("import");
    db.apply(&design, 0, &Transaction::new("Insert", plan.operations), "test").expect("insert");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = share(&viewer, &design);
    let (revision, doc) = db.live_document(&design).expect("saved");
    let id = doc.roots[0].clone();
    let mut stream = join(&viewer, &link, 1);
    let mut page = event(&mut stream).expect("open").document.expect("page");
    for dx in [1., 9., 17.] {
        let by = [dx, 4.];
        link.show(revision, &doc, || vec![id.clone()], by);
        let held = Some(Held { layers: vec![id.clone()], by });
        assert_eq!(event(&mut stream), Some(Update { held, ..Default::default() }));
    }
    let op = serde_json::from_value(serde_json::json!({"type":"node.patch", "id":id, "patch":{"kind":"element", "styles":{"width":"148px"}}})).expect("patch");
    let resized = Arc::new(doc.apply(&Transaction::new("Resize", vec![op])).expect("resize").document);
    link.show(revision, &resized, Vec::new, [0.; 2]);
    let preview = event(&mut stream).expect("preview");
    assert_eq!(preview.held, Some(Held::default()));
    let delta = preview.change.expect("delta");
    assert!(delta.rest.is_none() && delta.nodes.len() == 1);
    delta.apply(&mut page);
    assert_eq!(*page, resized.for_guests());
    link.show(revision, &doc, Vec::new, [0.; 2]);
    event(&mut stream).expect("cancel").change.expect("delta").apply(&mut page);
    assert_eq!(*page, doc.for_guests());
}

fn git_project(root: &std::path::Path) -> (Db, String, Viewer) {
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
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    (db, id, viewer)
}

fn run_git(root: &std::path::Path, args: &[&str]) {
    let result = std::process::Command::new("git").current_dir(root).args(args).output().expect("git");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}

#[test]
fn a_guest_cannot_see_previous_occupants_of_the_shared_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("project");
    let (db, id, viewer) = git_project(&root);
    let files = db.design_files(&id).expect("files").expect("project");
    let header = root.join("designs").join(files.folder.expect("folder")).join("document.json");
    let saved = std::fs::read(&header).expect("shared header");
    std::fs::write(&header, r#"{"id":"design_other"}"#).expect("old header");
    run_git(&root, &["add", "designs"]);
    run_git(&root, &["commit", "-qm", "Private subject"]);
    std::fs::write(&header, saved).expect("replace");
    run_git(&root, &["commit", "-qam", "Shared subject"]);
    let link = share(&viewer, &id);
    let mut stream = join(&viewer, &link, 1);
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
    let (db, id, viewer) = git_project(&root);
    let files = db.design_files(&id).expect("files").expect("project");
    let folder = root.join(FOLDER).join(files.folder.expect("folder"));
    let note = folder.join("notes.txt");
    let moved = folder.join("renamed.txt");
    std::fs::write(&note, "local note").expect("write note");
    run_git(&root, &["add", "designs"]);
    run_git(&root, &["commit", "-qm", "Add notes"]);
    let link = share(&viewer, &id);
    let mut stream = join(&viewer, &link, 1);
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| !g.uncommitted && !g.commits.is_empty()));
    std::fs::rename(&note, &moved).expect("rename");
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| g.uncommitted));
    std::fs::rename(&moved, &note).expect("undo rename");
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| !g.uncommitted));
    assert_eq!(std::fs::read_to_string(note).expect("preserved"), "local note");
}

#[test]
fn a_soft_reset_without_reflogs_invalidates_guest_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("project");
    let (_db, id, viewer) = git_project(&root);
    let git = |args: &[&str]| run_git(&root, args);
    git(&["config", "core.logAllRefUpdates", "false"]);
    git(&["commit", "--allow-empty", "-qm", "Before design"]);
    git(&["add", "designs"]);
    git(&["commit", "-qm", "Add design"]);
    let link = share(&viewer, &id);
    let mut stream = join(&viewer, &link, 1);
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| !g.uncommitted && g.commits.len() == 1));
    git(&["reset", "--soft", "HEAD^"]);
    until(&mut stream, |u| u.git.as_ref().is_some_and(|g| g.uncommitted && g.commits.is_empty()));
}

#[test]
fn history_follows_git_without_a_design_save() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("project");
    let git = |args: &[&str]| run_git(&root, args);
    let (_db, id, viewer) = git_project(&root);
    let link = share(&viewer, &id);
    let mut stream = join(&viewer, &link, 1);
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
