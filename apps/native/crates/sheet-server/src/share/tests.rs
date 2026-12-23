use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;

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

#[test]
fn waiting_guests_leave_render_workers_free_and_wake_on_the_shared_commit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("Shared").expect("design").id;
    let other = db.create("Private").expect("design").id;
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = viewer.share(Target {
        design: design.clone(), branch: None, branch_name: "Main".into(), page: None,
    }).expect("link");
    let address = viewer.server.server_addr().to_ip().expect("loopback");
    let request = |route: &str, version: &str, guest: usize| {
        let mut stream = TcpStream::connect(address).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(2))).expect("timeout");
        write!(stream, "GET /design/{design}/{route} HTTP/1.1\r\nHost: viewer.example\r\nAuthorization: Bearer {}\r\nX-Sheet-Guest: {guest:032x}\r\nX-Sheet-Version: {version}\r\nConnection: close\r\n\r\n", link.token).expect("request");
        stream
    };
    let read = |mut stream: TcpStream| {
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).expect("timely reply");
        let split = bytes.windows(4).position(|s| s == b"\r\n\r\n").expect("headers");
        let (head, body) = bytes.split_at(split + 4);
        assert!(head.starts_with(b"HTTP/1.1 200"));
        let meta = body.split(|&b| b == b'\n').next().expect("metadata");
        serde_json::from_slice::<serde_json::Value>(meta).expect("valid metadata")
    };
    let initial = read(request("session", "", 1));
    let version = initial["version"].as_str().expect("version");
    let waiting: Vec<_> = (1..=WORKERS + 1).map(|i| request("session", version, i)).collect();
    let edit = sheet_model::Transaction::new("Agent", vec![sheet_model::Operation::PageSetName { name: Some("Live".into()) }]);
    db.apply(&other, 0, &edit, "agent").expect("unrelated commit");
    assert_eq!(read(request("fast/0", "", 1))["version"], version);
    waiting[0].set_read_timeout(Some(Duration::from_millis(100))).expect("short timeout");
    assert!(waiting[0].peek(&mut [0]).is_err_and(|e| matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)));
    waiting[0].set_read_timeout(Some(Duration::from_secs(2))).expect("timeout");
    Db::open_worker(&path).expect("agent connection").apply(&design, 0, &edit, "agent").expect("commit");
    let updated = read(request("fast/0", "", 1));
    assert_ne!(updated["version"], version);
    assert_eq!(updated["pages"][0], "Live");
    for stream in waiting {
        assert_eq!(read(stream)["version"], updated["version"]);
    }
    let mut pending = request("session", updated["version"].as_str().expect("new version"), 1);
    drop(link);
    let mut revoked = Vec::new();
    pending.read_to_end(&mut revoked).expect("revocation response");
    assert!(revoked.starts_with(b"HTTP/1.1 403") || revoked.starts_with(b"HTTP/1.1 410"));
}

#[test]
fn viewer_bootstrap_has_one_rendered_crop_per_page_and_follows_saves() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("Album").expect("design").id;
    let tx = serde_json::from_value(json!({
        "id":"album", "label":"Add artwork", "operations":[
            {"type":"node.insert","node":{"id":"private-first","kind":"element","namespace":"html","tag":"div","parentId":null,
                "order":1,"attributes":{"data-name":"Landscape"},"styles":{"width":"3600px","height":"1800px","background":"red"}}},
            {"type":"node.insert","node":{"id":"private-page","kind":"element","namespace":"html","tag":"div","parentId":null,
                "order":2,"attributes":{"data-sheet-page":"Second"},"styles":{"position":"relative"}}},
            {"type":"node.insert","node":{"id":"private-card","kind":"element","namespace":"html","tag":"div","parentId":"private-page",
                "order":1,"attributes":{"data-name":"Portrait"},"styles":{"width":"80px","height":"160px","background":"blue"}}}
        ]
    })).expect("transaction");
    db.apply(&design, 0, &tx, "test").expect("apply");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = viewer.share(Target {
        design: design.clone(), branch: None, branch_name: "Main".into(), page: Some("private-page".into()),
    }).expect("link");
    let load = || {
        let response = link.design.page(&viewer.state, &db, None, Artwork::Atlas, None);
        assert_eq!(response.status_code().0, 200);
        let bytes = response.into_reader().into_inner();
        let split = bytes.iter().position(|&b| b == b'\n').expect("metadata");
        assert!(!std::str::from_utf8(&bytes[..split]).expect("json").contains("private-"));
        let meta: serde_json::Value = serde_json::from_slice(&bytes[..split]).expect("metadata");
        let image = image::load_from_memory(&bytes[split + 1..]).expect("atlas").into_rgba8();
        (meta, image)
    };
    let (meta, image) = load();
    assert_eq!(meta["index"], 1);
    assert_eq!(meta["pages"], json!(["Page 1", "Second"]));
    assert_eq!(meta["previews"][0]["layers"][0][0], "Landscape");
    assert_eq!(meta["previews"][1]["layers"][0][0], "Portrait");
    let primary = link.design.page(&viewer.state, &db, None, Artwork::FastOverview, None);
    let data = primary.into_reader().into_inner();
    let split = data.iter().position(|&b| b == b'\n').expect("page metadata");
    let sharp = image::load_from_memory(&data[split + 1..]).expect("first image");
    assert_eq!((sharp.width(), sharp.height()), (160, 320), "open the chosen page at 2×");
    for (i, channel) in [(0, 0), (1, 2)] {
        let [x, y, w, h]: [u32; 4] = serde_json::from_value(meta["previews"][i]["crop"].clone()).expect("crop");
        assert!(x + w <= image.width() && y + h <= image.height());
        let pixel = image.get_pixel(x + w / 2, y + h / 2);
        assert!(pixel[channel] > 240 && pixel[2 - channel] < 15 && pixel[3] == 255, "{pixel:?}");
    }
    let tx = sheet_model::Transaction::new("Remove second", vec![sheet_model::Operation::NodeDelete { id: "private-page".into() }]);
    db.apply(&design, 1, &tx, "test").expect("delete page");
    let (saved, _) = load();
    assert_ne!(meta["version"], saved["version"]);
    assert_eq!(saved["index"], 0);
    assert_eq!(saved["pages"], json!(["Page 1"]));
    assert!(saved.get("previews").is_none());
    assert_eq!(saved["layers"][0][0], "Landscape");
}

#[test]
fn animated_shader_respects_occlusion_and_exposes_only_versioned_render_inputs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("Animation").expect("design").id;
    let node = |id: &str, order: usize, left: usize, width: usize, attributes: serde_json::Value| json!({
        "type":"node.insert", "node": { "id":id, "kind":"element", "namespace":"html", "tag":"div",
            "parentId":null, "order":order, "attributes":attributes, "styles":{
                "position":"absolute", "left":format!("{left}px"), "top":"0px", "width":format!("{width}px"),
                "height":"60px", "background":"blue"
            }
        }
    });
    let tx = serde_json::from_value(json!({
        "id":"motion", "label":"Add shader", "operations":[
            node("private-moving", 1, 0, 100, json!({"data-shader":"simplex-noise",
                "data-shader-params":r##"{"speed":0.6,"frame":1500,"unused":"private-attr","colors":["#ff0000","#0000ff"]}"##})),
            node("private-still", 2, 110, 100, json!({"data-shader":"mesh-gradient", "data-shader-params": r#"{"speed":0}"#})),
            node("private-cover", 3, 50, 50, json!({"title":"private-overlay"})),
            node("private-shape", 4, 220, 100, json!({"data-shader":"liquid-metal", "data-shader-params": r#"{"speed":1}"#})),
            node("private-picture", 5, 330, 100, json!({"data-shader":"liquid-metal", "data-shader-params": r#"{"speed":1,"image":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNgAAAAAgABSK+kcQAAAABJRU5ErkJggg=="}"#}))
        ]
    })).expect("transaction");
    db.apply(&design, 0, &tx, "test").expect("apply");
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = viewer.share(Target { design, branch: None, branch_name: "Main".into(), page: None }).expect("link");
    let request = |art, version: Option<&str>| link.design.page(&viewer.state, &db, Some(0), art, version);
    let image = request(Artwork::FastOverview, None).into_reader().into_inner();
    let split = image.iter().position(|&b| b == b'\n').expect("header");
    let meta: serde_json::Value = serde_json::from_slice(&image[..split]).expect("metadata");
    assert_eq!(meta["motion"], json!([[0., 0., 100., 60.], [220., 0., 100., 60.]]), "a shape moves, a picture does not");
    let version = meta["version"].as_str();
    assert_eq!(request(Artwork::Shader(0), Some("old")).status_code().0, 409);
    assert_eq!(request(Artwork::Shader(2), version).status_code().0, 404);
    let data = request(Artwork::Shader(0), version).into_reader().into_inner();
    let split = data.iter().position(|&b| b == b'\n').expect("shader header");
    let header = std::str::from_utf8(&data[..split]).expect("utf8");
    assert!(!header.contains("private-") && !header.contains("#ff0000") && !header.contains("void main"));
    let inputs: serde_json::Value = serde_json::from_str(header).expect("uniforms");
    assert_eq!(inputs["program"], "simplex-noise");
    assert_eq!((&inputs["speed"], &inputs["frame"]), (&json!(0.6), &json!(1500.)));
    assert_eq!(inputs["uniforms"]["u_colorsCount"], 2.);
    let mask = image::load_from_memory(&data[split + 1..]).expect("coverage mask").into_rgba8();
    assert_eq!(mask.get_pixel(30, 50).0, [0, 0, 0, 255], "shader animates");
    assert_eq!(mask.get_pixel(155, 50).0, [0, 0, 0, 0], "the foreground remains intact");
}

#[test]
fn viewer_is_pinned_to_one_live_branch_and_serves_only_rendered_content() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("Shared").expect("design").id;
    let draft = db.create_draft(&design, "Review").expect("branch");
    let target = Target { design: design.clone(), branch: Some(draft.id.clone()), branch_name: draft.name, page: None };
    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = viewer.share(target).expect("link");
    let addr = viewer.server.server_addr().to_ip().expect("loopback");
    assert!(addr.ip().is_loopback());
    let fetch = |method: &str, path: &str, host: &str, token: &str, version: &str| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        write!(stream, "{method} {path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nX-Sheet-Version: {version}\r\nX-Sheet-Guest: 0123456789abcdef0123456789abcdef\r\nConnection: close\r\n\r\n").expect("request");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read");
        let split = raw.windows(4).position(|s| s == b"\r\n\r\n").expect("HTTP headers");
        let head = std::str::from_utf8(&raw[..split]).expect("headers");
        assert!(head.contains("no-store"));
        let status: u16 = head.split_whitespace().nth(1).expect("status").parse().expect("number");
        (status, raw.split_off(split + 4))
    };
    let request = |method: &str, path: &str, host: &str, token: &str| fetch(method, path, host, token, "");
    let url = link.url();
    let prefix = format!("/design/{design}");
    let token = url.strip_prefix(&format!("https://viewer.example{prefix}#")).expect("fragment");
    let get = |path: &str| request("GET", path, "viewer.example", token);
    let check = "/.well-known/sheet-viewer";
    assert_eq!(request("GET", check, "viewer.example", ""), (200, viewer.probe().as_bytes().to_vec()));
    assert_eq!(request("GET", check, "elsewhere.example", "").0, 404);
    assert_ne!(viewer.probe(), token);
    assert!(link.guests().is_empty());
    let root = get(&prefix);
    assert_eq!(root.0, 200);
    let html = String::from_utf8(root.1).expect("html");
    assert!(!html.contains(token) && !html.contains("Shared</"));
    assert_eq!(request("GET", &prefix, "elsewhere.example", token).0, 404);
    for action in ["session", "page", "detail/0", "tile/0/4/0/0", "shader/0/0"] {
        let path = format!("{prefix}/{action}");
        assert_eq!(request("GET", &path, "viewer.example", "wrong").0, 403);
        assert_eq!(request("POST", &path, "viewer.example", token).0, 404);
    }
    for route in ["/mcp", "/api/asset/1", "/api/handoff/foo", "/page/0/1", "/session?design=other"] {
        assert_eq!(get(route).0, 404);
        assert_eq!(get(&format!("{prefix}{route}")).0, 404);
    }
    let data = |route: &str| {
        let (status, body) = get(&format!("{prefix}/{route}"));
        assert_eq!(status, 200);
        let (json, image) = if route == "session" { (body.as_slice(), None) } else {
            let split = body.iter().position(|&b| b == b'\n').expect("metadata");
            (&body[..split], Some(&body[split + 1..]))
        };
        let text = std::str::from_utf8(json).expect("metadata");
        assert!(!text.contains(token) && !text.contains("sensitive"));
        let data = serde_json::from_str::<serde_json::Value>(text).expect("json");
        if let Some(bytes) = image {
            assert_eq!(data["mime"], image::guess_format(bytes).expect("image format").to_mime_type());
            let decoded = image::load_from_memory(bytes).expect("page image");
            assert_eq!(decoded.width(), data["region"][2].as_f64().expect("width") as u32 * 2);
            assert_eq!(decoded.height(), data["region"][3].as_f64().expect("height") as u32 * 2);
            assert_eq!(data["more"], false);
        }
        data
    };
    let first = data("page");
    assert_eq!(first["mime"], "image/webp");
    assert_eq!(first["branch"], "Review");
    assert!(link.guests().is_empty(), "a download alone is not a visit");
    let session = data("session");
    assert_eq!(first["version"], session["version"]);
    assert_eq!(link.guests()[0].name, session["you"]);
    assert_eq!(session["accent"], "mono");
    viewer.set_accent("teal");
    viewer.set_accent("Not an accent");
    assert_eq!(data("session")["accent"], "teal", "guests follow the owner's accent");
    let tx = serde_json::from_value(json!({
        "id":"insert", "label":"Insert", "operations":[{"type":"node.insert","node":{
            "id":"sensitive-id", "kind":"element", "namespace":"html", "tag":"div", "parentId":null,
            "order":1, "attributes":{"data-name":"Card", "title":"sensitive"}, "styles":{"width":"80px","height":"60px","background":"blue"}
        }}]
    })).expect("transaction");
    db.apply_draft_tx(&design, &draft.id, 0, &tx).expect("edit");
    // The legacy detail route must also return the latest complete page.
    let page = data("detail/0");
    assert_eq!(page["mime"], "image/png");
    assert_ne!(first["version"], page["version"]);
    assert_eq!(page["version"], data("session")["version"]);
    assert_eq!(page["layers"][0][0], "Card");
    assert_eq!(page["layers"][0][2], "hash");
    assert_eq!(page["more"], false);
    let tile = |route: &str, version: &serde_json::Value| {
        fetch("GET", &format!("{prefix}/tile/{route}"), "viewer.example", token, version.as_str().expect("version"))
    };
    assert_eq!(tile("0/4/0/0", &first["version"]).0, 409, "no mixed revisions");
    assert_eq!(get(&format!("{prefix}/shader/0/0")).0, 409);
    assert_eq!(fetch("GET", &format!("{prefix}/shader/0/0"), "viewer.example", token, page["version"].as_str().expect("version")).0, 404);
    let (status, bytes) = tile("0/4/0/0", &page["version"]);
    assert_eq!(status, 200);
    let rendered = image::load_from_memory(&bytes).expect("4x tile").into_rgba8();
    assert_eq!(rendered.dimensions(), (320, 240));
    assert_eq!(rendered.get_pixel(150, 100).0, [0, 0, 255, 255]);
    let (_, edge) = tile("0/8/1/0", &page["version"]);
    assert_eq!(image::load_from_memory(&edge).expect("16x edge").into_rgba8().dimensions(), (256, 960));
    for bad in ["0/13/0/0", "0/-21/0/0", "0/8/2/0", "1/4/0/0", "0/4/0/0/1", "0/4/4294967295/1"] {
        assert_eq!(tile(bad, &page["version"]).0, 404, "{bad}");
    }
    let other = db.create("Other").expect("second").id;
    let new_link = || viewer.share(Target { design: other.clone(), branch: None, branch_name: "Main".into(), page: None }).expect("second link");
    let second = new_link();
    let other_path = format!("/design/{other}/session");
    assert_eq!(get(&other_path).0, 403);
    assert_eq!(request("GET", &format!("{prefix}/page"), "viewer.example", &second.token).0, 403);
    assert!(second.guests().is_empty());
    assert_eq!(request("GET", &other_path, "viewer.example", &second.token).0, 200);
    let old = second.token.clone();
    drop(second);
    let replacement = new_link();
    assert_ne!(replacement.token, old);
    assert_eq!(request("GET", &other_path, "viewer.example", &old).0, 403);
    assert_eq!(request("GET", &other_path, "viewer.example", &replacement.token).0, 200);
    assert_eq!(data("session")["you"], session["you"]);
    db.set_archived(&design, true).expect("archive");
    assert_eq!(tile("0/4/0/0", &page["version"]).0, 410);
    for action in ["session", "page", "detail/0"] {
        assert_eq!(get(&format!("{prefix}/{action}")).0, 410);
    }
}

#[test]
fn sharing_prewarms_all_pages_for_instant_page_switching() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sheet.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("MultiPage").expect("design").id;
    let tx = serde_json::from_value(json!({
        "id": "add-pages", "label": "Add pages",
        "operations": [
            { "type": "node.insert", "node": {
                "id": "page-2", "kind": "element", "namespace": "html", "tag": "div", "parentId": null,
                "order": 1, "attributes": { "data-sheet-page": "Page 2" }, "styles": {}
            }},
            { "type": "node.insert", "node": {
                "id": "page-3", "kind": "element", "namespace": "html", "tag": "div", "parentId": null,
                "order": 2, "attributes": { "data-sheet-page": "Page 3" }, "styles": {}
            }}
        ]
    })).expect("tx");
    db.apply(&design, 0, &tx, "test").expect("apply");

    let viewer = Viewer::start(&path, "viewer.example".into(), 0).expect("viewer");
    let link = viewer.share(Target { design: design.clone(), branch: None, branch_name: "Main".into(), page: None }).expect("link");

    // Wait up to 10s for background pre-warmer to populate all 3 page overviews in RAM.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let count = {
            let cache = link.design.cache.lock().unwrap_or_else(|e| e.into_inner());
            (0..3).filter(|&i| cache.responses.contains_key(&(i, Artwork::FastOverview))).count()
        };
        if count == 3 { break; }
        assert!(Instant::now() < deadline, "expected all 3 pages pre-warmed, got {count}");
        std::thread::sleep(Duration::from_millis(25));
    }

    let addr = viewer.server.server_addr().to_ip().expect("loopback");
    let url = link.url();
    let prefix = format!("/design/{design}");
    let token = url.strip_prefix(&format!("https://viewer.example{prefix}#")).expect("fragment");
    for i in 0..3 {
        let mut stream = TcpStream::connect(addr).expect("connect");
        write!(stream, "GET {prefix}/fast/{i} HTTP/1.1\r\nHost: viewer.example\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n").expect("req");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read");
        let split = raw.windows(4).position(|s| s == b"\r\n\r\n").expect("headers");
        let head = std::str::from_utf8(&raw[..split]).expect("head");
        assert!(head.contains("200"), "page {i} status: {head}");
        let body = &raw[split + 4..];
        let nl = body.iter().position(|&b| b == b'\n').expect("json line");
        let meta: serde_json::Value = serde_json::from_slice(&body[..nl]).expect("meta");
        assert_eq!(meta["index"], i);
        assert_eq!(meta["pages"].as_array().expect("pages").len(), 3);
    }
}
