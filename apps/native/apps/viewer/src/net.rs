//! The page's connection to the owner's desktop.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use js_sys::{Promise, Uint8Array};
use rune::text::LazyFont;
use rune::{App, AppHandle, AppSpec, Pixels, ShaderSpec};
use sheet_model::guest::Update;
use sheet_render::Images;
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{AbortController, Response};

use crate::page::Program;
use crate::state::{Phase, Shown, Viewer};

/// The desktop writes at least every four seconds.
const SILENCE_MS: i32 = 12_000;
const RETRY_MS: i32 = 1_500;
const MAX_SIDE: f64 = 2048.0;
const ACCENT: &str = "sheet-accent";
const TITLE: &str = "Shared design · Sheet";

type Handle = AppHandle<Viewer>;

/// The part of a link that grants access, which stays out of every request's address.
#[derive(Clone)]
struct Access {
    path: Arc<str>,
    token: Arc<str>,
    guest: Arc<str>,
    closed: Arc<AtomicBool>,
}

enum Trouble {
    /// Asking again won't help.
    Fatal(&'static str),
    Busy,
    Lost,
}

impl From<JsValue> for Trouble {
    fn from(_: JsValue) -> Self {
        Trouble::Lost
    }
}

fn window() -> web_sys::Window {
    web_sys::window().expect("the viewer runs in a page")
}

pub fn reload() {
    let _ = window().location().reload();
}

fn stored(key: &str) -> Option<String> {
    window().local_storage().ok()??.get_item(key).ok()?
}

fn access() -> Option<Access> {
    let place = window().location();
    let (path, hash) = (place.pathname().ok()?, place.hash().ok()?);
    let token = hash.strip_prefix('#')?;
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if token.len() != 43 || !plain(token) || !path.strip_prefix("/design/").is_some_and(|id| !id.is_empty() && plain(id)) { return None; }
    let mut key = [0u8; 16];
    window().crypto().ok()?.get_random_values_with_u8_array(&mut key).ok()?;
    let guest: String = key.iter().map(|b| format!("{b:02x}")).collect();
    Some(Access { path: path.into(), token: token.into(), guest: guest.into(), closed: Arc::default() })
}

pub fn start() {
    let version = env!("CARGO_PKG_VERSION");
    let mut spec = AppSpec::without_init(TITLE, (1280.0, 800.0), crate::view);
    spec.poll = Some(crate::poll);
    spec.on_key = Some(crate::on_key);
    let mut app = App::new(spec).cpu_first(rune::CpuFirst::Off).gpu_loss_policy(rune::GpuLossPolicy::Terminal);
    let quit = app.handle();
    let access = access();
    let closing = access.as_ref().map(|a| a.closed.clone());
    app = app.on_gpu_fallback(move |_| {
        if let Some(closed) = &closing { closed.store(true, Ordering::Relaxed); }
        quit.quit();
        let _ = window().alert_with_message("Sheet requires WebGPU. Enable graphics acceleration or open this link in a WebGPU browser.");
    });
    for face in sheet_render::fonts::FACE_FILES {
        let url = format!("/font/{}?v={version}", face.file);
        // Text a design doesn't name a font for, and the interface, open in the right one.
        app = if matches!(face.family, "Geist" | sheet_render::fonts::CANVAS_INTER) { app.font_url_later(&url) }
            else { app.font_url_on_demand_with(LazyFont::for_family(face.family, url)) };
    }
    let handle = app.handle();
    let (ask, wgsl) = ((handle.clone(), access.clone()), handle.clone());
    app.init(move || {
        let images = Images::supplied(move |src| {
            let ((handle, Some(access)), src) = (ask.clone(), src.to_owned()) else { return };
            spawn_local(async move {
                match picture(&access, &src).await {
                    Ok(None) => {
                        let _ = JsFuture::from(pause(150)).await;
                        handle.update(move |s, _| s.stale_image(src));
                    }
                    result => handle.update(move |s, _| s.supply_image(&src, result.ok().flatten())),
                }
            });
        });
        let mut viewer = Viewer::new(images, move |name| {
            let handle = wgsl.clone();
            spawn_local(async move {
                for delay in [0, 250, RETRY_MS] {
                    if delay > 0 { let _ = JsFuture::from(pause(delay)).await; }
                    if let Ok(source) = shader(name).await {
                        handle.update(move |s, _| {
                            s.shaders.sources.insert(name, Program::Ready(ShaderSpec::new(source)));
                            s.sync_shaders();
                            s.repaint();
                        });
                        return;
                    }
                }
                handle.update_if(move |s, _| {
                    s.shaders.sources.insert(name, Program::Failed);
                    false
                });
            });
        }, stored(ACCENT).unwrap_or_else(|| "mono".into()));
        if access.is_none() {
            viewer.phase = Phase::Failed("Ask the owner for the complete link, including everything after #.".into());
        }
        if let Ok(Some(query)) = window().match_media("(prefers-reduced-motion: reduce)") {
            viewer.shaders.reduced = query.matches();
            let h = handle.clone();
            let media = query.clone();
            let change = Closure::<dyn Fn()>::new(move || {
                let reduced = media.matches();
                h.update(move |s, _| {
                    s.shaders.reduced = reduced;
                    s.sync_shaders();
                    s.repaint();
                });
            });
            let _ = query.add_event_listener_with_callback("change", change.as_ref().unchecked_ref());
            change.forget();
        }
        if let Some(access) = access.clone() { spawn_local(follow(handle.clone(), access)); }
        viewer
    }).run();
    let changed = Closure::<dyn Fn()>::new(reload);
    let _ = window().add_event_listener_with_callback("hashchange", changed.as_ref().unchecked_ref());
    changed.forget();
}

fn pause(ms: i32) -> Promise {
    Promise::new(&mut |done, _| { let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms); })
}

async fn fetch(url: &str, headers: &[(&str, &str)], signal: Option<&web_sys::AbortSignal>) -> Result<Response, JsValue> {
    let init = web_sys::RequestInit::new();
    let list = web_sys::Headers::new()?;
    for (name, value) in headers { list.set(name, value)?; }
    init.set_headers(&list);
    init.set_redirect(web_sys::RequestRedirect::Error);
    if !headers.is_empty() { init.set_cache(web_sys::RequestCache::NoStore); }
    init.set_signal(signal);
    JsFuture::from(window().fetch_with_str_and_init(url, &init)).await?.dyn_into()
}

async fn follow(handle: Handle, access: Access) {
    let slow = handle.clone();
    spawn_local(async move {
        let _ = JsFuture::from(pause(3_500)).await;
        slow.update_if(|s, _| {
            let opening = matches!(s.phase, Phase::Opening { .. });
            if opening { s.phase = Phase::Opening { slow: true }; }
            opening
        });
    });
    let mut failures = 0;
    while !access.closed.load(Ordering::Relaxed) {
        let message = match listen(&handle, &access, &mut failures).await {
            Trouble::Fatal(message) => message,
            Trouble::Busy => {
                handle.update(|s, _| s.reconnecting = true);
                let _ = JsFuture::from(pause(2_000 + (js_sys::Math::random() * 500.) as i32)).await;
                continue;
            }
            Trouble::Lost => {
                failures += 1;
                if failures < 3 {
                    handle.update(|s, _| s.reconnecting = true);
                    let _ = JsFuture::from(pause(if failures == 1 { 250 } else { RETRY_MS })).await;
                    continue;
                }
                "The owner may have stopped sharing or gone offline. Check your connection and try again."
            }
        };
        access.closed.store(true, Ordering::Relaxed);
        handle.update(move |s, tx| {
            s.phase = Phase::Failed(message.into());
            tx.set_title(TITLE);
        });
        return;
    }
}

async fn listen(handle: &Handle, access: &Access, failures: &mut u32) -> Trouble {
    let Ok(stop) = AbortController::new() else { return Trouble::Lost };
    let trouble = read(handle, access, failures, &stop).await.err().unwrap_or(Trouble::Lost);
    stop.abort();
    trouble
}

async fn timed<T>(work: impl Future<Output = Result<T, JsValue>>, stop: &AbortController) -> Result<T, JsValue> {
    let stop = stop.clone();
    let abort = Closure::once(move || stop.abort());
    let timer = window().set_timeout_with_callback_and_timeout_and_arguments_0(abort.as_ref().unchecked_ref(), SILENCE_MS)?;
    let result = work.await;
    window().clear_timeout_with_handle(timer);
    result
}

async fn read(handle: &Handle, access: &Access, failures: &mut u32, stop: &AbortController) -> Result<(), Trouble> {
    let bearer = format!("Bearer {}", access.token);
    let url = format!("{}/live", access.path);
    let response = timed(fetch(&url, &[("Authorization", &bearer), ("X-Sheet-Guest", &access.guest)], Some(&stop.signal())), stop).await?;
    match response.status() {
        200 => {}
        403 | 410 => return Err(Trouble::Fatal("This link is no longer active. Ask the owner for a new one.")),
        429 => return Err(Trouble::Fatal("This design has reached its guest limit. Try again in a moment.")),
        503 if response.headers().has("Retry-After")? => return Err(Trouble::Busy),
        _ => return Err(Trouble::Lost),
    }
    let reader: web_sys::ReadableStreamDefaultReader = response.body().ok_or(Trouble::Lost)?.get_reader().unchecked_into();
    let mut text: Vec<u8> = Vec::new();
    let mut searched = 0;
    loop {
        let next = timed(JsFuture::from(reader.read()), stop).await?;
        if access.closed.load(Ordering::Relaxed) { return Ok(()); }
        if js_sys::Reflect::get(&next, &"done".into())?.is_truthy() { return Ok(()); }
        text.extend(js_sys::Reflect::get(&next, &"value".into())?.unchecked_into::<Uint8Array>().to_vec());
        // Everything that has arrived is shown in one frame.
        let mut updates = Vec::new();
        while let Some(end) = text[searched..].windows(2).position(|w| w == b"\n\n").map(|i| searched + i) {
            if let Some(data) = text[..end].strip_prefix(b"data: ") {
                updates.push(serde_json::from_slice::<Update>(data).map_err(|_| Trouble::Fatal("Sheet sent an unreadable design. Reload the page to reconnect."))?);
            }
            text.drain(..end + 2);
            searched = 0;
        }
        searched = text.len().saturating_sub(1);
        *failures = 0;
        if updates.is_empty() {
            handle.update_if(|s, _| std::mem::take(&mut s.reconnecting));
            continue;
        }
        handle.update(move |s, tx| {
            let accent = updates.iter().rev().find_map(|u| u.accent.clone());
            let shown = s.apply_updates(updates);
            let steady = !std::mem::take(&mut s.reconnecting);
            if shown == Shown::Moved && steady { tx.live_only(); return; }
            tx.set_title(format!("{} · Sheet", s.doc.name));
            if let Some(accent) = accent && let Ok(Some(store)) = window().local_storage() { let _ = store.set_item(ACCENT, &accent); }
        });
    }
}

async fn shader(name: &str) -> Result<String, JsValue> {
    let stop = AbortController::new()?;
    timed(async {
        let response = fetch(&format!("/shader/{name}?v={}", env!("CARGO_PKG_VERSION")), &[], Some(&stop.signal())).await?;
        if !response.ok() { return Err(JsValue::NULL); }
        JsFuture::from(response.text()?).await?.as_string().ok_or(JsValue::NULL)
    }, &stop).await
}

/// Fetches and decodes a picture. The browser's own decoders do the work, on an image and a
/// canvas that are never part of the page.
async fn picture(access: &Access, src: &str) -> Result<Option<(Pixels, (f32, f32))>, JsValue> {
    let image = web_sys::HtmlImageElement::new()?;
    let blob = if src.starts_with("data:") {
        image.set_src(src);
        None
    } else {
        let bearer = format!("Bearer {}", access.token);
        let name = String::from(js_sys::encode_uri_component(src));
        let url = format!("{}/image", access.path);
        let headers = [("Authorization", bearer.as_str()), ("X-Sheet-Image", name.as_str())];
        let mut delay = 250;
        let response = loop {
            if access.closed.load(Ordering::Relaxed) { return Err(JsValue::NULL); }
            let response = fetch(&url, &headers, None).await?;
            if response.status() != 503 { break response; }
            let jitter = (js_sys::Math::random() * f64::from(delay) * 0.25) as i32;
            let _ = JsFuture::from(pause(delay + jitter)).await?;
            delay = (delay * 2).min(8_000);
        };
        if response.status() == 404 && response.headers().has("X-Sheet-Stale")? { return Ok(None); }
        if !response.ok() { return Err(JsValue::NULL); }
        let blob = JsFuture::from(response.blob()?).await?.unchecked_into::<web_sys::Blob>();
        let vector = blob.type_() == "image/svg+xml";
        let url = web_sys::Url::create_object_url_with_blob(&blob)?;
        image.set_src(&url);
        Some((url, vector))
    };
    let decoded = JsFuture::from(image.decode()).await;
    let vector = blob.as_ref().map_or_else(|| src.starts_with("data:image/svg"), |(_, vector)| *vector);
    let out = decoded.and_then(|_| pixels(&image, vector));
    if let Some((url, _)) = blob { let _ = web_sys::Url::revoke_object_url(&url); }
    out.map(Some)
}

fn pixels(image: &web_sys::HtmlImageElement, vector: bool) -> Result<(Pixels, (f32, f32)), JsValue> {
    let (w, h) = (f64::from(image.natural_width()), f64::from(image.natural_height()));
    if w < 1.0 || h < 1.0 { return Err(JsValue::NULL); }
    // A drawing keeps its edges when zoomed in, as on the desktop.
    let scale = (MAX_SIDE / w.max(h)).min(if vector { 4.0 } else { 1.0 });
    let (pw, ph) = ((w * scale).round().max(1.0), (h * scale).round().max(1.0));
    let canvas = web_sys::OffscreenCanvas::new(pw as u32, ph as u32)?;
    let context: web_sys::OffscreenCanvasRenderingContext2d = canvas.get_context("2d")?.ok_or(JsValue::NULL)?.dyn_into()?;
    context.draw_image_with_html_image_element_and_dw_and_dh(image, 0.0, 0.0, pw, ph)?;
    let rgba = context.get_image_data(0.0, 0.0, pw, ph)?.data().0;
    Ok((Pixels::from_rgba(pw as u32, ph as u32, rgba), (w as f32, h as f32)))
}
