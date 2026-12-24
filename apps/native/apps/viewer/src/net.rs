//! The page's connection to the owner's desktop.
use std::sync::atomic::Ordering;

use rune::text::LazyFont;
use rune::{App, AppHandle, AppSpec, ShaderSpec};
use sheet_model::guest::Update;
use sheet_render::Images;
use sheet_web::{Access, Trouble, access, listen, pause, picture, shader, stored, window};
pub use sheet_web::reload;
use wasm_bindgen::{JsCast, prelude::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::page::Program;
use crate::state::{Phase, Shown, Viewer};

const RETRY_MS: i32 = 1_500;
const ACCENT: &str = "sheet-accent";
const TITLE: &str = "Shared design · Sheet";

type Handle = AppHandle<Viewer>;

pub fn start() {
    let version = env!("CARGO_PKG_VERSION");
    let mut spec = AppSpec::without_init(TITLE, (1280.0, 800.0), crate::view);
    spec.poll = Some(crate::poll);
    spec.on_key = Some(crate::on_key);
    let mut app = App::new(spec).cpu_first(rune::CpuFirst::Off).gpu_loss_policy(rune::GpuLossPolicy::Terminal);
    let quit = app.handle();
    let access = access("/design/");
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
        let message = match listen(&access, |updates| { failures = 0; show(&handle, updates); }).await {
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

fn show(handle: &Handle, updates: Vec<Update>) {
    if updates.is_empty() {
        handle.update_if(|s, _| std::mem::take(&mut s.reconnecting));
        return;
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
