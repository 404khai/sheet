//! The page's connection to the owner's desktop.
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

use rune::text::LazyFont;
use rune::{App, AppHandle, AppSpec, ShaderSpec};
use sheet_model::guest::Update;
use sheet_render::Images;
use sheet_web::{Trouble, listen_public, pause, picture_public, shader, window};
use wasm_bindgen::{JsCast, prelude::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use super::page::Program;
use super::state::{Phase, Viewer};
use super::view;

const RETRY_MS: i32 = 1_500;
const TITLE: &str = "Shared design · Sheet";

type Handle = AppHandle<Viewer>;

pub fn start(base: String) {
    if !base.strip_prefix("/public/").and_then(|path| path.split_once('/')).is_some_and(|(device, id)| {
        device.len() == 64 && device.bytes().all(|b| b.is_ascii_hexdigit())
            && !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    }) { return sheet_web::fail("Ask the owner for the complete public link."); }
    sheet_render::fonts::register();
    let version = env!("CARGO_PKG_VERSION");
    let mut spec = AppSpec::without_init(TITLE, (1280.0, 800.0), view::view);
    spec.poll = Some(view::poll);
    spec.on_key = Some(view::on_key);
    let mut app = App::new(spec).compositor(sheet_render::glass::GlassCompositor::default())
        .cpu_first(rune::CpuFirst::Off).gpu_loss_policy(rune::GpuLossPolicy::Terminal);
    let quit = app.handle();
    let closed = Arc::new(AtomicBool::new(false));
    let closing = closed.clone();
    app = app.on_gpu_fallback(move |_| {
        closing.store(true, Ordering::Relaxed);
        quit.quit();
        sheet_web::fail("Sheet requires WebGPU. Enable graphics acceleration or open this link in a WebGPU browser.");
    });
    app = app.font_url(sheet_web::INTERFACE_FONT);
    for face in sheet_render::fonts::FACE_FILES {
        let url = format!("/font/{}?v={version}", face.file);
        // Text a design doesn't name a font for, and the interface, open in the right one.
        app = if matches!(face.family, "Geist" | sheet_render::fonts::CANVAS_INTER) { app.font_url_later(&url) }
            else { app.font_url_on_demand_with(LazyFont::for_family(face.family, url)) };
    }
    let handle = app.handle();
    let (ask, wgsl) = ((handle.clone(), format!("{base}/image"), closed.clone()), handle.clone());
    app.init(move || {
        let images = Images::supplied(move |src| {
            let (handle, url, closed) = ask.clone();
            if closed.load(Ordering::Relaxed) { return; }
            let src = src.to_owned();
            spawn_local(async move {
                match picture_public(&url, &src).await {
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
        });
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
        spawn_local(follow(handle.clone(), format!("{base}/live"), closed.clone()));
        viewer
    }).run();
}

async fn follow(handle: Handle, url: String, closed: Arc<AtomicBool>) {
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
    while !closed.load(Ordering::Relaxed) {
        let message = match listen_public(&url, |updates| {
            if closed.load(Ordering::Relaxed) { return false; }
            failures = 0;
            show(&handle, updates);
            true
        }).await {
            Trouble::Fatal(message) => message,
            Trouble::Removed | Trouble::Gone => "This design is no longer public. Ask the owner for access.",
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
        closed.store(true, Ordering::Relaxed);
        handle.update(move |s, tx| {
            s.page = None;
            s.doc = Arc::new(sheet_model::Document::empty("", "", 0.));
            s.phase = Phase::Failed(message.into());
            tx.set_title(TITLE);
        });
        return;
    }
}

fn show(handle: &Handle, updates: Vec<Update>) {
    if updates.is_empty() {
        handle.update_if(|s, _| std::mem::take(&mut s.reconnecting));
        return;
    }
    handle.update(move |s, tx| {
        s.apply_updates(updates);
        s.reconnecting = false;
        tx.set_title(format!("{} · Sheet", s.doc.name));
    });
}
