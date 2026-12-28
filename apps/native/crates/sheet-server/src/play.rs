//! Read-only, expiring browser previews of frames on the loopback server.

use std::collections::{BTreeSet, VecDeque};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use sheet_db::{Db, b64, now_ms};
use sheet_model::interactions::{Action, PreviewDevice};
use sheet_model::{Document, Node};
use tiny_http::{Request, Response};

pub(crate) const TTL: i64 = 8 * 60 * 60;
const MAX_FRAMES: usize = 128;
const MAX_STREAMS: usize = 8;
static STREAMS: AtomicUsize = AtomicUsize::new(0);
const FRAME_ATTR: &str = "data-sheet-play-frame";
const SIZE_ATTR: &str = "data-sheet-play-size";
const STILL_ATTR: &str = "data-sheet-play-still";
const HIT_ATTR: &str = "data-sheet-play-hit";
static CAPTURE: Mutex<()> = Mutex::new(());

#[derive(Deserialize, Serialize)]
struct Claims {
    design: String,
    /// Links made for a draft by older releases. They must not open the design.
    #[serde(default, skip_serializing)]
    draft: Option<String>,
    root: String,
    expires: i64,
}

fn sign(secret: &str, claims: &Claims) -> Result<String, String> {
    let payload = b64::encode_url(&serde_json::to_vec(claims).map_err(|e| e.to_string())?);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|e| e.to_string())?;
    mac.update(b"sheet-play:");
    mac.update(payload.as_bytes());
    Ok(format!(
        "{payload}.{}",
        b64::encode_url(&mac.finalize().into_bytes())
    ))
}

fn read(secret: &str, token: &str) -> Option<Claims> {
    if token.len() > 1800 {
        return None;
    }
    let (payload, signature) = token.split_once('.')?;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(b"sheet-play:");
    mac.update(payload.as_bytes());
    mac.verify_slice(&b64::decode(signature)?).ok()?;
    let claims: Claims = serde_json::from_slice(&b64::decode(payload)?).ok()?;
    (claims.draft.is_none() && claims.expires > now_ms() / 1000).then_some(claims)
}

pub fn url(
    addr: SocketAddr,
    data_dir: &Path,
    design: &str,
    root: &str,
) -> Result<String, String> {
    url_until(addr, data_dir, design, root, now_ms() / 1000 + TTL)
}

/// [`url`] with the signed expiry, in seconds since the epoch, chosen by the caller.
pub(crate) fn url_until(
    addr: SocketAddr,
    data_dir: &Path,
    design: &str,
    root: &str,
    expires: i64,
) -> Result<String, String> {
    if !addr.ip().is_loopback() {
        return Err(
            "Play in browser requires Sheet's loopback server. Use 127.0.0.1 for SHEET_MCP_ADDR."
                .into(),
        );
    }
    let claims = Claims {
        design: design.into(),
        draft: None,
        root: root.into(),
        expires,
    };
    let token = sign(&crate::handoff::secret(data_dir)?, &claims)?;
    Ok(format!("http://{addr}/api/play/{token}"))
}

pub(crate) fn is_frame(doc: &Document, id: &str) -> bool {
    doc.element(id).is_some_and(|element| {
        !doc.is_page_node(id)
            && element
                .parent_id
                .as_ref()
                .is_none_or(|p| doc.is_page_node(p))
    })
}

fn scope(doc: &Document, index: &sheet_model::Index, root: &str) -> Option<Document> {
    if !is_frame(doc, root) {
        return None;
    }
    let page = sheet_render::page_of(doc, root);
    let stage = doc.stage_color(&page).map(str::to_owned);
    let mut frames = BTreeSet::new();
    let mut nodes = BTreeSet::new();
    let mut pending = VecDeque::from([root.to_owned()]);
    while let Some(frame) = pending.pop_front() {
        if frames.len() == MAX_FRAMES {
            break;
        }
        if !frames.insert(frame.clone()) {
            continue;
        }
        for id in std::iter::once(frame.clone()).chain(doc.descendants(index, &frame)) {
            for interaction in doc.interactions(&id) {
                if let Action::Navigate { frame, .. } = interaction.action
                    && is_frame(doc, &frame)
                    && !frames.contains(&frame)
                {
                    pending.push_back(frame);
                }
            }
            nodes.insert(id);
        }
    }
    let roots = std::iter::once(root.to_owned()).chain(frames.iter().filter(|id| id.as_str() != root).cloned()).collect();
    let mut doc = doc.project(roots, nodes);
    if let Some(stage) = stage {
        doc.metadata.stage_colors.get_or_insert_with(Default::default).insert(sheet_model::STAGE_MAIN_KEY.into(), stage);
    }
    let unsafe_nodes: BTreeSet<_> = doc
        .nodes
        .values()
        .filter_map(|node| {
            let e = node.as_element()?;
            let tag = e.tag.to_ascii_lowercase();
            let allowed = !tag.is_empty()
                && tag
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && !matches!(
                    tag.as_str(),
                    "base"
                        | "embed"
                        | "frame"
                        | "iframe"
                        | "link"
                        | "meta"
                        | "object"
                        | "script"
                        | "style"
                );
            (!allowed).then_some(e.id.clone())
        })
        .flat_map(|id| {
            doc.descendants(index, &id)
                .into_iter()
                .chain(std::iter::once(id))
        })
        .collect();
    doc.nodes.retain(|id, _| !unsafe_nodes.contains(id));
    if !doc.nodes.contains_key(root) {
        return None;
    }
    for (id, node) in doc.nodes.iter_mut() {
        let Node::Element(element) = node else {
            continue;
        };
        element.attributes.retain(|name, _| {
            let lower = name.to_ascii_lowercase();
            !lower.starts_with("on")
                && !matches!(
                    lower.as_str(),
                    "srcdoc"
                        | "nonce"
                        | FRAME_ATTR
                        | SIZE_ATTR
                        | STILL_ATTR
                        | HIT_ATTR
                )
                && name.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':' | b'.')
                })
        });
        if frames.contains(id) {
            element.parent_id = None;
            element.attributes.insert(FRAME_ATTR.into(), String::new());
            for key in ["position", "inset", "left", "top", "right", "bottom"] {
                element.styles.remove(key);
            }
            element.styles.insert("position".into(), "relative".into());
            if id != root {
                element.attributes.insert("hidden".into(), String::new());
            }
        }
    }
    let index = doc.index();
    let unscoped = doc.stylesheets.iter().flat_map(|(sheet, style)| {
        let doc = &doc;
        let index = &index;
        style.rules.iter().filter_map(move |(id, rule)| {
            let has_assets = rule.declarations.values().any(|v| sheet_model::assets::css_references(v).next().is_some());
            (has_assets && !sheet_css::rules::preview_selector_matches(doc, index, &rule.selector))
                .then_some((sheet.clone(), id.clone()))
        })
    }).collect::<BTreeSet<_>>();
    for (sheet_id, sheet) in doc.stylesheets.iter_mut() {
        for (rule_id, rule) in &mut sheet.rules {
            if unscoped.contains(&(sheet_id.clone(), rule_id.clone())) {
                rule.declarations.retain(|_, value| sheet_model::assets::css_references(value).next().is_none());
            }
        }
    }
    Some(doc)
}

fn browser_frame(doc: &Arc<Document>, root: &str, db: &Db, device: PreviewDevice, token: &str) -> Option<Document> {
    let mut frame = scope(doc, &doc.index(), root)?;
    configure_frames(&mut frame, device, &format!("/api/play/{token}/still/"));
    // Measure container queries while stored image URLs still resolve. The
    // browser's token-scoped URLs only belong in the delivered preview.
    let images = crate::tools::design_images(db, doc);
    crate::web_export::materials::for_browser(&mut frame, Some(&images));
    let asset_root = format!("/api/play/{token}/asset/");
    let rewrite = |value: &mut String| {
        if value.contains("asset:") || value.contains("/api/asset/") {
            *value = value.replace("/api/asset/", &asset_root).replace("asset:", &asset_root);
        }
    };
    for (_, node) in frame.nodes.iter_mut() {
        if let Node::Element(e) = node {
            e.attributes.values_mut().chain(e.styles.values_mut()).for_each(rewrite);
        }
    }
    for rule in frame.stylesheets.values_mut().flat_map(|sheet| sheet.rules.values_mut()) {
        rule.declarations.values_mut().for_each(rewrite);
    }
    Some(frame)
}

fn html(request: Request, body: String, policy: &str) {
    let mut response = Response::from_string(body).with_chunked_threshold(usize::MAX);
    for (key, value) in [
        ("Content-Type", "text/html; charset=utf-8"),
        ("Cache-Control", "no-store"),
        ("Content-Security-Policy", policy),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
    ] {
        if let Some(header) = crate::header(key, value) {
            response.add_header(header);
        }
    }
    let _ = request.respond(response);
}

fn viewport(doc: &Document, root: &str, device: PreviewDevice) -> (f32, f32) {
    device.viewport(doc.element(root))
}

fn query<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    url.split_once('?')?
        .1
        .split('&')
        .filter_map(|entry| entry.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
}

fn decode_id(encoded: &str) -> Option<String> {
    (encoded.len() <= 700)
        .then(|| String::from_utf8(b64::decode(encoded)?).ok())
        .flatten()
}

fn configure_frames(doc: &mut Document, device: PreviewDevice, still_root: &str) {
    let frames: Vec<_> = doc
        .roots
        .iter()
        .map(|id| (id.clone(), viewport(doc, id, device)))
        .collect();
    for (id, (w, h)) in frames {
        if let Some(Node::Element(root)) = doc.nodes.get_mut(&id) {
            device.apply_viewport(root, (w, h));
            root.attributes.insert(SIZE_ATTR.into(), format!("{w},{h}"));
        }
    }
    let hotspots: Vec<_> = doc
        .nodes
        .keys()
        .filter(|id| {
            doc.interactions(id)
                .iter()
                .any(|interaction| interaction.trigger == sheet_model::interactions::Trigger::Click)
        })
        .cloned()
        .collect();
    for id in hotspots {
        if let Some(Node::Element(element)) = doc.nodes.get_mut(&id) {
            element.attributes.insert(HIT_ATTR.into(), String::new());
            element
                .attributes
                .entry("tabindex".into())
                .or_insert_with(|| "0".into());
        }
    }
    for (id, node) in doc.nodes.iter_mut() {
        if sheet_shaders::info(Some(node)).is_some()
            && let Node::Element(element) = node
        {
            let key = b64::encode_url(id.as_bytes());
            element.attributes.insert(
                STILL_ATTR.into(),
                format!("{still_root}{key}?device={}", device.key()),
            );
        }
    }
}

#[derive(Clone, Copy)]
enum CaptureKind {
    Reference,
    Material,
}

fn capture_preview(
    request: Request,
    mut doc: Document,
    root: &str,
    material: Option<&str>,
    db: &Db,
    device: PreviewDevice,
) {
    let Some(element) = doc.nodes.get(root).and_then(Node::as_element) else {
        return crate::respond(request, 404, "null".into(), Vec::new());
    };
    if !element.attributes.contains_key(FRAME_ATTR) {
        return crate::respond(request, 404, "null".into(), Vec::new());
    }
    let size = viewport(&doc, root, device);
    let mut nodes = doc
        .descendants(&doc.index(), root)
        .into_iter()
        .collect::<BTreeSet<_>>();
    nodes.insert(root.to_owned());
    doc.nodes.retain(|id, _| nodes.contains(id));
    doc.roots = vec![root.to_owned()];
    if let Some(Node::Element(element)) = doc.nodes.get_mut(root) {
        device.apply_viewport(element, size);
        element.attributes.remove("hidden");
    }
    let kind = match material {
        Some(id) if sheet_shaders::info(doc.nodes.get(id)).is_some() => CaptureKind::Material,
        Some(_) => return crate::respond(request, 404, "null".into(), Vec::new()),
        None => CaptureKind::Reference,
    };
    let Ok(_capture) = CAPTURE.try_lock() else {
        return crate::respond(request, 503, "null".into(), Vec::new());
    };
    // Resolve only the authorized design's stored assets. Preview screenshots never read file
    // paths or fetch URLs on the server's behalf.
    let doc = Arc::new(doc);
    let assets =
        sheet_render::Images::embedded(crate::tools::design_images(db, &doc).asset_source());
    let captured = match (kind, material) {
        (CaptureKind::Material, Some(id)) => {
            sheet_render::capture::capture_surface(&doc, id, size, &assets)
        }
        _ => sheet_render::capture::capture_play(doc, root, size, &assets),
    };
    drop(_capture);
    let Ok(captured) = captured else {
        return crate::respond(request, 422, "null".into(), Vec::new());
    };
    let mut response = Response::from_data(captured.bytes).with_chunked_threshold(usize::MAX);
    for (key, value) in [
        ("Content-Type", "image/png"),
        ("Cache-Control", "private, no-store"),
        ("X-Content-Type-Options", "nosniff"),
    ] {
        if let Some(header) = crate::header(key, value) {
            response.add_header(header);
        }
    }
    let _ = request.respond(response);
}

struct StreamSlot;

impl StreamSlot {
    fn claim() -> Option<Self> {
        STREAMS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_STREAMS).then_some(count + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        STREAMS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn chunk(stream: &mut dyn Write, body: &str) -> io::Result<()> {
    write!(stream, "{:x}\r\n{body}\r\n", body.len())?;
    stream.flush()
}

fn events(request: Request, db_path: PathBuf, claims: Claims) {
    let Some(slot) = StreamSlot::claim() else {
        return crate::respond(request, 503, "null".into(), Vec::new());
    };
    // Streaming responses run outside the request workers, which stay available for
    // MCP calls and assets even when several prototypes are open.
    std::thread::spawn(move || {
        let _slot = slot;
        let Ok(db) = Db::open_worker(&db_path) else {
            return crate::respond(request, 503, "null".into(), Vec::new());
        };
        let mut stream = request.into_writer();
        let headers = concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/event-stream; charset=utf-8\r\n",
            "Cache-Control: no-store\r\n",
            "Transfer-Encoding: chunked\r\n",
            "X-Content-Type-Options: nosniff\r\n\r\n",
        );
        if stream.write_all(headers.as_bytes()).is_err() {
            return;
        }
        let mut last = None;
        let mut heartbeat = Instant::now();
        loop {
            let seen = db.edit_generation();
            let next = if claims.expires <= now_ms() / 1000 {
                Ok(None)
            } else {
                db.live_design_revision(&claims.design)
            };
            let sent = match next {
                Ok(None) => {
                    let _ = chunk(&mut stream, "event: expired\ndata: null\n\n");
                    let _ = stream.write_all(b"0\r\n\r\n").and_then(|_| stream.flush());
                    break;
                }
                Ok(Some(next)) if last != Some(next) => {
                    last = Some(next);
                    chunk(&mut stream, &format!("event: revision\ndata: {next}\n\n"))
                }
                _ if heartbeat.elapsed() >= Duration::from_secs(3) => {
                    heartbeat = Instant::now();
                    chunk(&mut stream, ": keepalive\n\n")
                }
                _ => Ok(()),
            };
            if sent.is_err() {
                break;
            }
            db.wait_for_edit(seen, Duration::from_millis(100));
        }
    });
}

pub(super) fn serve(request: Request, db: &Db, db_path: &Path, bound: SocketAddr, path: &str) {
    let (token, route) = path.split_once('/').unwrap_or((path, ""));
    let missing = |request| {
        crate::respond(
            request,
            404,
            serde_json::json!({
                "error": "This preview is unavailable. Open Play in browser again from Sheet."
            })
            .to_string(),
            Vec::new(),
        )
    };
    let dir = db_path.parent().unwrap_or(Path::new("."));
    let Some(claims) = bound
        .ip()
        .is_loopback()
        .then(|| crate::handoff::existing_secret(dir))
        .flatten()
        .and_then(|key| read(&key, token))
    else {
        return missing(request);
    };
    if matches!(route, "revision" | "events") {
        let revision = match db.live_design_revision(&claims.design) {
            Ok(Some(revision)) => revision,
            Ok(None) => return missing(request),
            Err(_) => return crate::respond(request, 503, "null".into(), Vec::new()),
        };
        if route == "events" {
            return events(request, db_path.to_owned(), claims);
        }
        return crate::respond(
            request,
            200,
            revision.to_string(),
            crate::header("Cache-Control", "no-store")
                .into_iter()
                .collect(),
        );
    }
    let (revision, doc) = match db.live_document(&claims.design) {
        Ok(snapshot) => snapshot,
        Err(sheet_db::DbError::NotFound { .. }) => return missing(request),
        Err(_) => return crate::respond(request, 503, "null".into(), Vec::new()),
    };
    let asset_path = format!("/api/play/{token}/asset/");
    if let Some(asset) = route.strip_prefix("asset/") {
        if scope(&doc, &doc.index(), &claims.root).is_some_and(|doc| {
            sheet_render::asset_ids_in(&doc)
                .iter()
                .any(|id| id == asset)
        }) {
            return crate::serve_asset(request, db, asset, true);
        }
        return missing(request);
    }
    let device = query(request.url(), "device")
        .and_then(PreviewDevice::from_key)
        .unwrap_or_default();
    if route == "native" || route.starts_with("still/") {
        let selected = match route.strip_prefix("still/") {
            Some(ref id) => {
                let Some(material) = decode_id(id) else {
                    return missing(request);
                };
                Some(material)
            }
            None => None,
        };
        let Some(doc) = scope(&doc, &doc.index(), &claims.root) else {
            return missing(request);
        };
        let frame = if let Some(material) = selected.as_deref() {
            let mut at = material;
            loop {
                let Some(node) = doc.nodes.get(at) else {
                    return missing(request);
                };
                if let Some(parent) = node.parent_id() {
                    at = parent;
                } else {
                    break at.to_owned();
                }
            }
        } else {
            query(request.url(), "frame")
                .and_then(decode_id)
                .unwrap_or_else(|| claims.root.clone())
        };
        return capture_preview(request, doc, &frame, selected.as_deref(), db, device);
    }
    let mut bytes = [0; 24];
    if getrandom::getrandom(&mut bytes).is_err() {
        return missing(request);
    }
    let nonce = b64::encode_url(&bytes);
    match route {
        "" | "compare" if is_frame(&doc, &claims.root) => {
            let base = format!("/api/play/{token}");
            let (width, height) = viewport(&doc, &claims.root, device);
            let page = include_str!("play_shell.html")
                .replace("@NONCE@", &nonce)
                .replace("@WIDTH@", &width.to_string())
                .replace("@HEIGHT@", &height.to_string())
                .replace("@DEVICE@", device.key())
                .replace(
                    "@COMPARE@",
                    if route == "compare" { "true" } else { "false" },
                )
                .replace("@BASE@", &base)
                .replace("@FRAME@", "frame")
                .replace("@REVISION@", &revision.to_string());
            html(
                request,
                page,
                &format!(
                    "default-src 'none'; frame-src 'self'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; connect-src 'self'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
                ),
            );
        }
        "frame" => {
            let Some(doc) = browser_frame(&doc, &claims.root, db, device, token) else {
                return missing(request);
            };
            let still_root = format!("/api/play/{token}/still/");
            let mut page = doc.preview_page(&nonce);
            let script = include_str!("play_frame.js");
            let end = page.len() - "</body></html>".len();
            page.insert_str(end, &format!(
                "<style nonce=\"{nonce}\">[{FRAME_ATTR}][hidden]{{display:none!important}}                .sheet-play-still{{position:absolute;inset:0;width:100%;height:100%;border-radius:inherit;pointer-events:none}}                [data-sheet-play-hotspots] :is(a[href],button,input,textarea,select,summary,[{HIT_ATTR}]){{outline:2px solid #467cff!important;outline-offset:2px}}</style>                <script nonce=\"{nonce}\">{script}</script>"
            ));
            html(
                request,
                page,
                &format!(
                    "sandbox allow-scripts allow-popups allow-popups-to-escape-sandbox; default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'; img-src http://{bound}{asset_path} http://{bound}{still_root} data: https:; media-src http://{bound}{asset_path} data: https:; font-src http://{bound}{asset_path} data: https:; base-uri 'none'; form-action 'none'; frame-ancestors http://{bound}"
                ),
            );
        }
        _ => missing(request),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_play_preserves_the_preset_aspect_for_scrolling_frames() {
        use sheet_model::frames::{FrameSpec, IPHONE_18_PRO, PIXEL_11, frame_node_with_device};
        use sheet_model::{Operation, Transaction};
        for (device, authored, width, height) in [
            (IPHONE_18_PRO.device(), 402., 402., 874.),
            (PIXEL_11.device(), 412., 412., 924.),
            (PIXEL_11.device(), 206., 206., 462.),
            (IPHONE_18_PRO.device(), 393.5, 394., 857.),
            (IPHONE_18_PRO.device(), 2400., 1884., 4096.),
            (None, 390., 390., 848.),
            (None, 1440., 402., 874.),
        ] {
            let frame = frame_node_with_device(FrameSpec {
                name: "Scroll", parent: None, order: 1., width: authored, height: 1600., left: 0., top: 0.,
            }, device);
            let id = frame.id().to_owned();
            let doc = Document::empty("d", "Mobile", 0.).apply(&Transaction::new("Insert", vec![Operation::NodeInsert { node: frame }])).unwrap().document;
            let mut scoped = scope(&doc, &doc.index(), &id).expect("preview");
            assert_eq!(viewport(&scoped, &id, PreviewDevice::Frame), (authored.round() as f32, 1600.));
            assert_eq!(viewport(&scoped, &id, PreviewDevice::Phone), (width, height));
            configure_frames(&mut scoped, PreviewDevice::Phone, "/still/");
            let screen = scoped.element(&id).unwrap();
            assert_eq!(screen.attributes[SIZE_ATTR], format!("{width},{height}"));
            assert_eq!(screen.styles["width"], format!("{width}px !important"));
            assert_eq!(screen.styles["height"], format!("{height}px !important"));
            assert_eq!(screen.styles["overflow-x"], "hidden !important");
            assert_eq!(screen.styles["overflow-y"], "scroll !important");
            assert_eq!(viewport(&scoped, &id, PreviewDevice::Phone), (width, height));
        }
    }

    #[test]
    fn browser_materials_measure_stored_images_before_rewriting_asset_urls() {
        let db = Db::in_memory().expect("db");
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(300, 60).write_to(&mut png, image::ImageFormat::Png).expect("PNG");
        let asset = db.create_asset(None, "photo.png", "image/png", &png.into_inner()).expect("store");
        for (src, width, active) in [("asset:", "", true), ("/api/asset/", "", true), ("asset:", "width:100px", false)] {
            let empty = Document::empty("design", "Photo", 1.);
            let html = format!("<style>@container (max-width:300px){{.panel{{-sheet-material:vibrancy}}}}</style>\
                <main style='display:flex;width:500px;height:60px'><img src='{src}{asset}' style='flex-shrink:0;{width}'>\
                <section style='container-type:inline-size;flex:1'><nav class='panel'>Library</nav></section></main>");
            let import = empty.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("import");
            let doc = empty.apply(&sheet_model::Transaction::new("Photo", import.operations)).expect("document").document;
            let frame = browser_frame(&Arc::new(doc), &import.roots[0], &db, PreviewDevice::default(), "example").expect("frame");
            let panel = frame.nodes.values().filter_map(Node::as_element).find(|e| e.tag == "nav").expect("panel");
            assert_eq!(panel.attributes.contains_key("data-ui-surface"), active, "{src} {width}");
            let page = frame.preview_page("test");
            assert!(page.contains(&format!("/api/play/example/asset/{asset}")));
            assert!(!page.contains("/api/asset/") && !page.contains("asset:"));
        }
    }

    #[test]
    fn preview_asset_references_follow_reachable_frame_selectors() {
        let empty = Document::empty("design", "Preview", 1.0);
        let html = r#"<style>.shared:hover{background-image:url(asset:visible)}.hidden{background-image:url(/api/asset/private)}</style>
            <div class="shared" title="asset:note"></div><div class="hidden"></div>"#;
        let import = empty.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import");
        let frame = import.roots[0].clone();
        let doc = empty.apply(&sheet_model::Transaction::new("Import", import.operations)).expect("document").document;
        let preview = scope(&doc, &doc.index(), &frame).expect("scope");
        assert_eq!(sheet_render::asset_ids_in(&preview), ["visible"]);
        assert!(!preview.to_css().contains("/api/asset/private"));
    }

    #[test]
    fn refuses_expired_and_cross_purpose_preview_tokens() {
        let secret = "a-test-signing-secret-long-enough";
        let claims = Claims {
            design: "d".into(),
            draft: None,
            root: "f".into(),
            expires: now_ms() / 1000 - 1,
        };
        let expired = sign(secret, &claims).expect("sign old claim");
        assert!(read(secret, &expired).is_none());
        let handoff = crate::handoff::create(secret, "d")
            .expect("handoff token")
            .0;
        assert!(read(secret, &handoff).is_none());
        let preview = sign(
            secret,
            &Claims {
                expires: now_ms() / 1000 + TTL,
                ..claims
            },
        )
        .expect("preview token");
        assert!(crate::handoff::read(secret, &preview).is_none());
        assert!(read(secret, &preview).is_some());
    }
}
