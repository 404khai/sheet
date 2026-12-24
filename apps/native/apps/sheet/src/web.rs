//! The editor as the page an edit link opens. The browser holds a copy of the one design it was
//! given (`remote.rs`); fonts, shaders and pictures come from the owner's desktop as they are needed.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::text::LazyFont;
use rune::{AppHandle, AppSpec, El, Tx};
use sheet_db::comments::Attachment;
use sheet_db::repository::history::{Changes, Commit, History};
use sheet_model::guest::{Git, Update};
use sheet_web::{Access, Trouble, access, decode, listen, pause, picture, post, shader, stored, window};
use wasm_bindgen::{JsCast, prelude::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::editor::Request;
use crate::files::{Exported, Made};
use crate::remote::{Answer, Line, Remote};
use crate::{App, Screen, Startup};

mod status;
pub use status::button;

const TITLE: &str = "Shared design · Sheet";
const ENDED: &str = "This link is no longer active. Ask the owner for a new one.";
const INCOMPLETE: &str = "Ask the owner for the complete link, including everything after #.";
const RETRY_MS: i32 = 1_500;
/// How long an answer may take before the page asks again.
const EDIT_MS: i32 = 30_000;
const UPLOAD_BYTES_PER_MS: usize = 50;
const EXPORT_MS: i32 = 180_000;
/// How long a comment picture that could not be loaded is left alone.
const PICTURE_MS: i32 = 10_000;
const GUEST: &str = "sheet-guest";
const PREFS: &str = "sheet-settings";

type Handle = AppHandle<App>;

static UNSAVED: AtomicBool = AtomicBool::new(false);

/// Where the page is connected, and how it draws again when something arrives.
pub struct Page {
    pub access: Option<Access>,
    pub handle: Handle,
    pub remote: Remote,
    /// Comment pictures asked for once already.
    asked: HashSet<String>,
}

fn keep(key: &str, value: &str) {
    if let Ok(Some(store)) = window().local_storage() { let _ = store.set_item(key, value); }
}

async fn wait(ms: i32) {
    let _ = JsFuture::from(pause(ms)).await;
}

pub fn saved_prefs() -> Option<String> { stored(PREFS) }

pub fn save_prefs(text: &str) { keep(PREFS, text); }

pub fn start() {
    sheet_render::fonts::register();
    let mut access = access("/edit/");
    if let Some(access) = &mut access {
        // The same guest after a reload, so their comments stay theirs.
        match stored(GUEST).filter(|key| key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())) {
            Some(key) => access.guest = key.into(),
            None => keep(GUEST, &access.guest),
        }
    }
    let spec = AppSpec::<App> {
        on_key: Some(crate::on_key),
        poll: Some(poll),
        ..AppSpec::without_init(TITLE, (1280., 800.), view)
    };
    let mut app = crate::with_window_input(rune::App::new(spec))
        .cpu_first(rune::CpuFirst::Off)
        .gpu_loss_policy(rune::GpuLossPolicy::Terminal);
    let (quit, closing) = (app.handle(), access.as_ref().map(|a| a.closed.clone()));
    app = app.on_gpu_fallback(move |_| {
        if let Some(closed) = &closing { closed.store(true, Ordering::Relaxed); }
        quit.quit();
        let _ = window().alert_with_message("Sheet requires WebGPU. Enable graphics acceleration or open this link in a WebGPU browser.");
    });
    for face in sheet_render::fonts::FACE_FILES {
        let url = format!("/font/{}?v={}", face.file, env!("CARGO_PKG_VERSION"));
        app = if matches!(face.family, "Geist" | sheet_render::fonts::CANVAS_INTER) { app.font_url_later(&url) }
            else { app.font_url_on_demand_with(LazyFont::for_family(face.family, url)) };
    }
    let handle = app.handle();
    app.init(move || state(access.clone(), handle.clone())).run();
    let changed = Closure::<dyn Fn()>::new(sheet_web::reload);
    let _ = window().add_event_listener_with_callback("hashchange", changed.as_ref().unchecked_ref());
    changed.forget();
    guard();
}

fn state(access: Option<Access>, handle: Handle) -> App {
    let mut opened = Startup::new(":memory:".into()).open();
    if let Ok(db) = &mut opened.1 { db.record_edits(); }
    let ask = (handle.clone(), access.clone());
    let images = sheet_render::Images::supplied(move |src| {
        let ((handle, Some(access)), src) = (ask.clone(), src.to_owned()) else { return };
        spawn_local(load(handle, access, src));
    });
    let mut app = App::from_startup(opened, true, images);
    app.headless = false;
    let programs = handle.clone();
    app.player.on_missing(move |name| spawn_local(program(programs.clone(), name)));
    let wake = handle.clone();
    app.images.on_ready(move || wake.wake());
    if let Ok(db) = &app.db {
        let edits = handle.clone();
        db.on_edit(move || edits.wake());
    }
    let design = access.as_ref().and_then(|a| a.path.strip_prefix("/design/")).unwrap_or_default().to_owned();
    let mut remote = Remote::new(design);
    match &access {
        Some(access) => spawn_local(follow(handle.clone(), access.clone())),
        None => remote.line = Line::Ended(INCOMPLETE.into()),
    }
    app.page = Some(Page { access, handle: handle.clone(), remote, asked: HashSet::new() });
    reduced_motion(&handle, &app);
    app
}

fn reduced_motion(handle: &Handle, app: &App) {
    let Ok(Some(query)) = window().match_media("(prefers-reduced-motion: reduce)") else { return };
    app.player.set_reduced_motion(query.matches());
    let (handle, media) = (handle.clone(), query.clone());
    let change = Closure::<dyn Fn()>::new(move || {
        let reduced = media.matches();
        handle.update(move |s, _| {
            s.player.set_reduced_motion(reduced);
            if let Some(ed) = s.editor_mut() { ed.redraw_shaders(); }
        });
    });
    let _ = query.add_event_listener_with_callback("change", change.as_ref().unchecked_ref());
    change.forget();
}

async fn program(handle: Handle, name: &'static str) {
    let mut source = None;
    for delay in [0, 250, RETRY_MS] {
        if delay > 0 { wait(delay).await; }
        source = shader(name).await.ok();
        if source.is_some() { break; }
    }
    handle.update(move |s, _| {
        s.player.supply(name, source);
        if let Some(ed) = s.editor_mut() { ed.redraw_shaders(); }
    });
}

/// A picture the page added itself is in its own copy. Any other comes from the owner, who gives
/// one only once the design has it, so an edit on its way there is waited for.
async fn load(handle: Handle, access: Access, src: String) {
    let mut found = None;
    if let Some(id) = sheet_render::images::asset_id(&src).map(str::to_owned) {
        let (send, take) = futures_channel::oneshot::channel();
        handle.update_if(move |s, _| {
            let _ = send.send(s.db.as_ref().ok().and_then(|db| db.asset_bytes(&id).ok().flatten()));
            false
        });
        if let Ok(Some((media, bytes))) = take.await { found = decode(&bytes, &media).await.ok(); }
    }
    for delay in [150, 400, 1_000, 2_500, 0] {
        if found.is_some() { break; }
        match picture(&access, &src).await {
            Ok(None) if delay > 0 => wait(delay).await,
            result => { found = result.ok().flatten(); break; }
        }
    }
    handle.update(move |s, _| s.images.supply(&src, found));
}

async fn follow(handle: Handle, access: Access) {
    let mut failures = 0;
    while !access.closed.load(Ordering::Relaxed) {
        let trouble = listen(&access, |updates| {
            failures = 0;
            handle.update_if(move |s, tx| s.receive(updates, tx));
        }).await;
        let ended = match trouble {
            Trouble::Fatal(message) => Some(message),
            _ => None,
        };
        if ended.is_some() { access.closed.store(true, Ordering::Relaxed); }
        handle.update(move |s, _| if let Some(page) = &mut s.page {
            match ended {
                Some(message) => page.remote.line = Line::Ended(message.into()),
                // An edit that was turned away has already said why.
                None if matches!(page.remote.line, Line::Ended(_)) => {}
                None => page.remote.line = Line::Reconnecting,
            }
        });
        failures += 1;
        // The owner's laptop may be closed for a while. Edits made meanwhile are kept.
        wait(if failures == 1 { 250 } else { RETRY_MS * failures.min(8) }).await;
    }
}

async fn send(handle: Handle, access: Access, body: Vec<u8>) {
    let url = format!("{}/edit", access.path);
    // Long enough for a slow connection to carry a large picture.
    let limit = EDIT_MS + (body.len() / UPLOAD_BYTES_PER_MS) as i32;
    let answer = match post(&access, &url, &body, limit).await.map(|(response, text)| (response.status(), text)) {
        Ok((200, text)) => serde_json::from_slice::<serde_json::Value>(&text).ok()
            .and_then(|v| v["turn"].as_u64()).map_or(Answer::Lost, Answer::Saved),
        Ok((400 | 409 | 413, text)) => Answer::Refused(String::from_utf8_lossy(&text).into_owned()),
        Ok((403 | 410, _)) => {
            access.closed.store(true, Ordering::Relaxed);
            handle.update(|s, _| if let Some(page) = &mut s.page { page.remote.line = Line::Ended(ENDED.into()); });
            Answer::Lost
        }
        _ => Answer::Lost,
    };
    if matches!(answer, Answer::Lost) { wait(RETRY_MS).await; }
    handle.update(move |s, _| s.answered(answer));
}

/// Asks before the page closes over edits the owner doesn't have.
fn guard() {
    let leaving = Closure::<dyn Fn(web_sys::Event)>::new(|event: web_sys::Event| {
        if UNSAVED.load(Ordering::Relaxed) { event.prevent_default(); }
    });
    let _ = window().add_event_listener_with_callback("beforeunload", leaving.as_ref().unchecked_ref());
    leaving.forget();
}

impl App {
    fn receive(&mut self, updates: Vec<Update>, tx: &mut Tx) -> bool {
        let App { page: Some(page), db: Ok(db), images, .. } = self else { return false };
        let opening = !page.remote.open();
        let before = (page.remote.line.clone(), page.remote.guests.clone());
        let assets = !opening && updates.iter().any(|u| u.assets.is_some());
        if updates.is_empty() && page.remote.line == Line::Live { return false; }
        let git = updates.iter().rev().find_map(|u| u.git.clone());
        let result = page.remote.receive(db, updates);
        let mut changed = before != (page.remote.line.clone(), page.remote.guests.clone());
        let opened = page.remote.open().then(|| page.remote.design.clone());
        let retry = assets && images.retry_failed();
        if let Err(error) = result {
            self.tell(error.to_string());
            changed = true;
        }
        if opening && let Some(design) = opened {
            self.open(&design);
            changed = true;
        }
        if let Some(ed) = self.editor_mut() {
            tx.set_title(format!("{} · Sheet", ed.design.name));
            if let Some(git) = git {
                show_git(ed, git);
                changed = true;
            }
            if retry {
                ed.relayout();
                changed = true;
            }
        }
        self.external_edits.invalidate();
        self.refresh_pending = true;
        self.last_home_poll = 0.;
        changed
    }

    fn answered(&mut self, answer: Answer) {
        let App { page: Some(page), db: Ok(db), .. } = self else { return };
        let told = page.remote.answered(db, answer).unwrap_or_else(|e| Some(e.to_string()));
        self.external_edits.invalidate();
        self.refresh_pending = true;
        if let Some(reason) = told { self.tell(format!("An edit was not saved. {reason}")); }
        self.send_edits();
    }

    fn tell(&mut self, message: String) {
        if let Some(ed) = self.editor_mut() {
            ed.status = Some(message);
            ed.status_seen = None;
        }
    }

    fn send_edits(&mut self) {
        let App { page: Some(page), db: Ok(db), .. } = self else { return };
        let next = page.remote.next(db);
        UNSAVED.store(page.remote.unsaved() > 0, Ordering::Relaxed);
        let (Some(next), Some(access)) = (next, page.access.clone()) else { return };
        match next.encode() {
            Ok(body) => spawn_local(send(page.handle.clone(), access, body)),
            Err(e) => self.answered(Answer::Refused(e.to_string())),
        }
    }
}

fn show_git(ed: &mut crate::editor::Editor, git: Git) {
    let known = git != Git::default();
    ed.git.branch.clone_from(&git.branch);
    ed.git.read = known.then(|| Ok(Some(History {
        branch: git.branch,
        changes: if git.uncommitted { Changes::Uncommitted } else { Changes::None },
        commits: git.commits.into_iter().map(|c| Commit { hash: c.id, subject: c.subject, author: c.author, at_ms: c.at_ms }).collect(),
        git_dir: Default::default(),
    })));
}

/// Waits until the owner has every edit made so far.
async fn saved(handle: &Handle) -> Result<(), String> {
    for _ in 0..120 {
        let (send, take) = futures_channel::oneshot::channel();
        handle.update_if(move |s, _| {
            let _ = send.send(s.page.as_ref().map(|p| (p.remote.unsaved(), p.remote.line == Line::Live)));
            false
        });
        match take.await {
            Ok(Some((0, true))) => return Ok(()),
            Ok(Some((_, true))) => wait(250).await,
            _ => break,
        }
    }
    Err("the owner’s Sheet isn’t answering. Try again once this page says Saved".into())
}

async fn drawn(handle: &Handle, access: &Access, files: Vec<(String, Request)>) -> Exported {
    saved(handle).await?;
    let lost = || "the owner’s Sheet stopped answering. Try again".to_owned();
    let url = format!("{}/export", access.path);
    let mut made = Made { files: Vec::with_capacity(files.len()), images_missing: false };
    for (name, file) in files {
        let body = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
        let mut tries = 0;
        let (response, bytes) = loop {
            let (response, bytes) = post(access, &url, &body, EXPORT_MS).await.map_err(|_| lost())?;
            tries += 1;
            // Another guest's export is being drawn.
            if response.status() != 503 || tries > 40 { break (response, bytes); }
            wait(RETRY_MS).await;
        };
        match response.status() {
            200 => {
                made.images_missing |= response.headers().has("X-Sheet-Images").unwrap_or(false);
                made.files.push((name, bytes));
            }
            409 | 503 => return Err(String::from_utf8_lossy(&bytes).trim_end_matches('.').to_owned()),
            _ => return Err(lost()),
        }
    }
    Ok(made)
}

/// Has the owner's desktop make files of the design as it is here.
pub fn export(s: &mut App, _: &mut Tx, files: Vec<(String, Request)>, then: impl FnOnce(&mut App, Exported, &mut Tx) + Send + 'static) {
    let Some((handle, Some(access))) = s.page.as_ref().map(|p| (p.handle.clone(), p.access.clone())) else { return };
    s.tell("Exporting…".into());
    spawn_local(async move {
        let made = drawn(&handle, &access, files).await;
        handle.update(move |s, tx| {
            if let Some(ed) = s.editor_mut() { ed.status = None; }
            then(s, made, tx);
        });
    });
}

async fn comment_picture(handle: Handle, access: Access, thread: String, pic: Attachment, thumbnail: bool) {
    let (bearer, url) = (format!("Bearer {}", access.token), format!("{}/picture", access.path));
    let name = format!("{thread}/{}{}", pic.id, if thumbnail { "/thumb" } else { "" });
    let found = match sheet_web::fetch(&url, &[("Authorization", &bearer), ("X-Sheet-Image", &name)], None).await {
        Ok(response) if response.ok() => sheet_web::bytes(&response).await.ok(),
        _ => None,
    };
    if thumbnail && found.is_none() { wait(PICTURE_MS).await; }
    handle.update(move |s, _| {
        let Some(png) = found else {
            if thumbnail {
                if let Some(page) = &mut s.page { page.asked.remove(&pic.id); }
            } else if s.editor().is_some_and(|ed| ed.opening_picture(&pic.id)) {
                s.tell("The picture could not be opened. Try again once this page is connected.".into());
            }
            return;
        };
        if let Some(ed) = s.editor_mut() { ed.show_picture(thumbnail, pic, &png); }
    });
}

/// Opens a comment's picture from the owner's library. False when this copy has it.
pub fn fetch_picture(s: &mut App, thread: &str, pic: &Attachment) -> bool {
    let (Some(page), Ok(db), Some(ed)) = (&s.page, &s.db, s.editor()) else { return false };
    let held = db.comment_image(&ed.design.id, thread, &pic.id, sheet_db::comments::ImageSize::Full).is_ok_and(|png| !png.is_empty());
    let asking = page.access.clone().filter(|_| !held).map(|access| (page.handle.clone(), access));
    if let Some(ed) = s.editor_mut() { ed.open_picture(asking.is_some().then_some(&pic.id)); }
    let Some((handle, access)) = asking else { return false };
    spawn_local(comment_picture(handle, access, thread.to_owned(), pic.clone(), false));
    true
}

fn fetch_thumbnails(s: &mut App) {
    let Some(missing) = s.editor().map(|ed| ed.missing_pictures()).filter(|m| !m.is_empty()) else { return };
    let Some(Page { access: Some(access), handle, asked, .. }) = &mut s.page else { return };
    if access.closed.load(Ordering::Relaxed) { return; }
    for (thread, pic) in missing {
        if asked.insert(pic.id.clone()) {
            spawn_local(comment_picture(handle.clone(), access.clone(), thread, pic, true));
        }
    }
}

fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let waits = |s: &App| s.page.as_ref().map(|p| p.remote.unsaved() > 0);
    let before = waits(s);
    let changed = crate::poll(s, clock, tx);
    s.send_edits();
    fetch_thumbnails(s);
    changed || before != waits(s)
}

fn view(s: &App, cx: &mut rune::Cx<App>) -> El {
    let t = s.theme(cx);
    let root = match &s.screen {
        Screen::Editor(_) => crate::view(s, cx),
        Screen::Home(_) => rune::el().key("root").w_full().h_full().fill(t.background),
    };
    let Some(page) = &s.page else { return root };
    root.children(status::cover(&t, &page.remote))
}
