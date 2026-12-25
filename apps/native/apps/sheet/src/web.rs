//! Sheet in a browser: the whole app, working on the library of the desktop it is paired with.
//! The page holds the desktop's list of designs and a copy of each one it has open (`remote.rs`).
//! Fonts, shaders, pictures and thumbnails come from the desktop as they are needed.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use rune::text::LazyFont;
use rune::{AppHandle, AppSpec, El, Tx};
use sheet_db::comments::Attachment;
use sheet_db::remote::{Library, Outgoing};
use sheet_db::repository::history::{Changes, Commit, History};
use sheet_model::Document;
use sheet_model::guest::{Git, Update};
use sheet_web::{Access, Trouble, access, decode, get, keep, listen, pause, picture, post, shader, stored, window};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::editor::{Editor, Request};
use crate::files::{Exported, Made};
use crate::home::Preview;
use crate::remote::{Answer, Line, Remote};
use crate::{App, Screen, Startup};

mod status;
pub use status::{button, connection};

const RETRY_MS: i32 = 1_500;
/// How long an answer may take before the page asks again.
const EDIT_MS: i32 = 30_000;
const UPLOAD_BYTES_PER_MS: usize = 50;
const EXPORT_MS: i32 = 180_000;
/// How long a comment picture that could not be loaded is left alone.
const PICTURE_MS: i32 = 10_000;
const PREFS: &str = "sheet-settings";
const THUMBNAILS: usize = 3;

type Handle = AppHandle<App>;

static UNSAVED: AtomicBool = AtomicBool::new(false);

/// One open design's connection, which ends when `closed` is set.
struct Session {
    remote: Remote,
    creating: bool,
    closed: Arc<AtomicBool>,
}

/// Where the page is connected, and how it draws again when something arrives.
pub struct Page {
    access: Access,
    pub handle: Handle,
    /// The list's connection, which says whether the desktop is there.
    line: Line,
    cloud: bool,
    /// The desktop removed this browser.
    removed: bool,
    sessions: HashMap<String, Session>,
    /// The design to show once it arrives.
    opening: Option<String>,
    /// Comment pictures asked for once already.
    asked: HashSet<String>,
    /// Thumbnails on their way.
    drawing: HashSet<String>,
    /// The address and title the browser shows.
    place: (String, String),
}

impl Page {
    fn unsaved(&self) -> usize { self.sessions.values().map(|s| s.remote.unsaved() + usize::from(s.creating)).sum() }
}

async fn wait(ms: i32) {
    let _ = JsFuture::from(pause(ms)).await;
}

fn backoff(failures: i32) -> i32 { if failures <= 1 { 250 } else { RETRY_MS * failures.min(8) } }

pub fn saved_prefs() -> Option<String> { stored(PREFS) }

pub fn save_prefs(text: &str) { keep(PREFS, text); }

/// The design the page's address names.
fn addressed() -> Option<String> {
    let path = window().location().pathname().ok()?;
    let id = path.strip_prefix("/design/").or_else(|| path.strip_prefix("/d/")?.split_once('/').map(|(_, id)| id))?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))).then(|| id.to_owned())
}

pub fn start() {
    let Some(access) = access() else { return sheet_web::unpair() };
    sheet_render::fonts::register();
    rune::text::add_static_font(include_bytes!("../fonts/SheetInterfaceCJK.otf"));
    let spec = AppSpec::<App> {
        on_key: Some(crate::on_key),
        poll: Some(poll),
        ..AppSpec::without_init("Sheet", (1280., 800.), view)
    };
    let mut app = crate::with_window_input(rune::App::new(spec))
        .cpu_first(rune::CpuFirst::Off)
        .gpu_loss_policy(rune::GpuLossPolicy::Terminal);
    let quit = app.handle();
    app = app.on_gpu_fallback(move |_| {
        quit.quit();
        sheet_web::fail("The browser’s graphics stopped working. Turn on hardware acceleration in its settings, or open this page in a current version of Chrome, Edge or Safari.");
    });
    for face in sheet_render::fonts::FACE_FILES {
        let url = format!("/font/{}?v={}", face.file, env!("CARGO_PKG_VERSION"));
        app = if matches!(face.family, "Geist" | sheet_render::fonts::CANVAS_INTER) { app.font_url_later(&url) }
            else { app.font_url_on_demand_with(LazyFont::for_family(face.family, url)) };
    }
    let handle = app.handle();
    let back = handle.clone();
    app.init(move || state(access.clone(), handle.clone())).run();
    let moved = Closure::<dyn Fn()>::new(move || back.update(|s, _| s.go_to(addressed())));
    let _ = window().add_event_listener_with_callback("popstate", moved.as_ref().unchecked_ref());
    moved.forget();
    guard();
}

fn state(access: Access, handle: Handle) -> App {
    let mut opened = Startup::new(":memory:".into()).open();
    if let Ok(db) = &mut opened.1 { db.record_edits(); }
    let ask = (handle.clone(), access.clone());
    let images = sheet_render::Images::supplied(move |src| spawn_local(load(ask.0.clone(), ask.1.clone(), src.to_owned())));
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
    spawn_local(follow_library(handle.clone(), access.clone()));
    app.page = Some(Page {
        access, handle: handle.clone(), line: Line::Opening, cloud: false, removed: false, sessions: HashMap::new(), opening: None,
        asked: HashSet::new(), drawing: HashSet::new(), place: (window().location().pathname().unwrap_or_default(), String::new()),
    });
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

/// A picture the page added itself is in its own copy. Any other comes from the desktop, which
/// may still be waiting for the edit that brings it.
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

async fn follow_library(handle: Handle, access: Access) {
    let mut failures = 0;
    loop {
        let trouble = listen(&access, "/library", |lists: Vec<Library>, info| {
            failures = 0;
            handle.update_if(move |s, _| s.receive_library(lists, info.cloud));
            true
        }).await;
        match trouble {
            Trouble::Removed => return handle.update(|s, _| s.removed()),
            Trouble::Fatal(message) => return sheet_web::fail(message),
            Trouble::Gone | Trouble::Lost => handle.update(|s, _| if let Some(page) = &mut s.page { page.line = Line::Reconnecting; }),
        }
        failures += 1;
        // The computer may be asleep for a while. Edits made meanwhile are kept.
        wait(backoff(failures)).await;
    }
}

async fn follow_design(handle: Handle, access: Access, design: String, closed: Arc<AtomicBool>) {
    let url = format!("/design/{design}/live");
    let mut failures = 0;
    while !closed.load(Ordering::Relaxed) {
        let trouble = listen(&access, &url, |updates: Vec<Update>, info| {
            failures = 0;
            let going = !closed.load(Ordering::Relaxed);
            if going {
                let design = design.clone();
                handle.update_if(move |s, _| s.receive(&design, updates, info));
            }
            going
        }).await;
        if closed.load(Ordering::Relaxed) { return; }
        let id = design.clone();
        match trouble {
            Trouble::Removed => return handle.update(|s, _| s.removed()),
            Trouble::Gone => return handle.update(move |s, _| s.gone(&id)),
            Trouble::Fatal(message) => return sheet_web::fail(message),
            Trouble::Lost => handle.update(move |s, _| if let Some(session) = s.session(&id) { session.remote.line = Line::Reconnecting; }),
        }
        failures += 1;
        wait(backoff(failures)).await;
    }
}

/// Has the desktop make a design the page already shows, then follows it.
async fn make(handle: Handle, access: Access, design: String, name: String, closed: Arc<AtomicBool>) {
    let body = serde_json::json!({ "id": design, "name": name }).to_string();
    let mut failures = 0;
    loop {
        match post(&access, "/designs", body.as_bytes(), EDIT_MS).await.map(|(response, text)| (response.status(), text)) {
            Ok((200 | 202, _)) => {
                let id = design.clone();
                handle.update(move |s, _| if let Some(session) = s.session(&id) { session.creating = false; });
                return follow_design(handle, access, design, closed).await;
            }
            Ok((507, _)) => {
                handle.update(|s, _| s.show_error(tr!("Cloud storage is full. Keep this page open and reconnect your computer.").into()));
            }
            Ok((403, _)) => return handle.update(|s, _| s.removed()),
            Ok((400..=499, reason)) => {
                let reason = String::from_utf8_lossy(&reason).into_owned();
                return handle.update(move |s, _| {
                    s.drop_design(&design);
                    s.show_error(format!("The design could not be made. {reason}"));
                });
            }
            _ => {}
        }
        failures += 1;
        wait(backoff(failures)).await;
    }
}

async fn send(handle: Handle, access: Access, design: String, body: Vec<u8>) {
    let url = format!("/design/{design}/edit");
    // Long enough for a slow connection to carry a large picture.
    let limit = EDIT_MS + (body.len() / UPLOAD_BYTES_PER_MS) as i32;
    let answer = match post(&access, &url, &body, limit).await.map(|(response, text)| (response.status(), text)) {
        Ok((200, text)) => serde_json::from_slice::<serde_json::Value>(&text).ok()
            .and_then(|v| v["turn"].as_u64()).map_or(Answer::Lost, Answer::Saved),
        Ok((202, text)) if serde_json::from_slice::<serde_json::Value>(&text).is_ok_and(|v| v["queued"] == true) => Answer::Queued,
        Ok((507, _)) => Answer::Full,
        Ok((400 | 409 | 413, text)) => Answer::Refused(String::from_utf8_lossy(&text).into_owned()),
        Ok((403, _)) => return handle.update(|s, _| s.removed()),
        Ok((410, _)) => return handle.update(move |s, _| s.gone(&design)),
        _ => Answer::Lost,
    };
    if matches!(answer, Answer::Lost) { wait(RETRY_MS).await; }
    if matches!(answer, Answer::Full) { wait(8 * RETRY_MS).await; }
    handle.update(move |s, _| s.answered(&design, answer));
}

/// Fetches a kit the owner added. One that never comes is asked for again when the list next arrives.
async fn bring_kit(handle: Handle, access: Access, kit: sheet_kits::Saved) {
    for delay in [RETRY_MS, 4 * RETRY_MS, 0] {
        match get(&access, &format!("/kit/{}", kit.id), None).await {
            Ok((200, bytes)) if let Some(read) = sheet_kits::Kit::unpack(&bytes) => return handle.update(move |s, _| s.kits.supply(&kit, read)),
            Ok((200 | 404, _)) => break,
            _ => wait(delay).await,
        }
    }
    handle.update(move |s, _| s.kits.missed(&kit));
}

const NO_ANSWER: &str = "Sheet on your computer isn’t answering. Check that it is open and try again.";

fn said(answer: Result<(u16, Vec<u8>), JsValue>) -> Result<Vec<u8>, String> {
    match answer {
        Ok((200, bytes)) => Ok(bytes),
        Ok((409 | 502, reason)) if !reason.is_empty() => Err(String::from_utf8_lossy(&reason).into_owned()),
        _ => Err(NO_ANSWER.into()),
    }
}

/// shadcn's directory of kits, as the desktop read it.
pub fn kit_directory(s: &App, send: Sender<Result<&'static [sheet_kits::Listing], String>>) {
    let Some((handle, access)) = s.page.as_ref().map(|p| (p.handle.clone(), p.access.clone())) else { return };
    spawn_local(async move {
        let list = said(get(&access, "/kits", None).await)
            .and_then(|bytes| serde_json::from_slice::<Vec<sheet_kits::Listing>>(&bytes).map_err(|_| NO_ANSWER.into()));
        // Read once while the page is open.
        let _ = send.send(list.map(|list| &*list.leak()));
        handle.wake();
    });
}

/// Has the desktop add the kit `asked` names to the library.
pub fn add_kit(s: &App, asked: String, send: Sender<Result<sheet_kits::Kit, String>>) {
    let Some((handle, access)) = s.page.as_ref().map(|p| (p.handle.clone(), p.access.clone())) else { return };
    spawn_local(async move {
        let answer = post(&access, "/kits", asked.as_bytes(), EXPORT_MS).await.map(|(response, bytes)| (response.status(), bytes));
        let _ = send.send(said(answer).and_then(|bytes| sheet_kits::Kit::unpack(&bytes).ok_or_else(|| NO_ANSWER.into())));
        handle.wake();
    });
}

/// Has the desktop forget a kit, which the list then leaves out.
pub fn remove_kit(s: &App, id: String, done: impl FnOnce(&mut App, Result<(), String>) + Send + 'static) {
    let Some((handle, access)) = s.page.as_ref().map(|p| (p.handle.clone(), p.access.clone())) else { return };
    spawn_local(async move {
        let answer = post(&access, &format!("/kit/{id}/delete"), b"", EDIT_MS).await.map(|(response, bytes)| (response.status(), bytes));
        handle.update(move |s, _| done(s, said(answer).map(drop)));
    });
}

fn recover(s: &mut App, design: &str) {
    let Some(page) = &s.page else { return };
    let (access, handle, id) = (page.access.clone(), page.handle.clone(), design.to_owned());
    spawn_local(async move {
        if let Ok((200, data)) = get(&access, &format!("/design/{id}/recovery"), None).await
            && sheet_web::download(&format!("{id}-recovery.json"), &data).is_ok() { return; }
        handle.update(|s, _| s.show_error(tr!("Could not download your cloud edits. Try again.").into()));
    });
}

async fn thumbnail(handle: Handle, access: Access, design: String, revision: i64) {
    let answer = get(&access, &format!("/design/{design}/thumbnail"), None).await;
    let preview = match answer {
        Ok((200, png)) => Some(sheet_render::capture::decode_png(&png).ok().map(Preview::Image)),
        Ok((203, state)) => {
            handle.update(move |s, _| {
                if let Some(page) = &mut s.page { page.drawing.remove(&design); }
                if let Screen::Home(home) = &mut s.screen { home.supply(design, revision, cloud_preview(&state, &s.images)); }
            });
            return;
        }
        Ok((204, _)) => Some(Some(Preview::Empty)),
        Ok((500, _)) => Some(None),
        _ => { wait(RETRY_MS).await; None }
    };
    handle.update(move |s, _| {
        if let Some(page) = &mut s.page { page.drawing.remove(&design); }
        if let (Some(preview), Screen::Home(home)) = (preview, &mut s.screen) { home.supply(design, revision, preview); }
    });
}

fn cloud_preview(bytes: &[u8], images: &sheet_render::Images) -> Option<Preview> {
    let copy: sheet_web::Snapshot<Update> = serde_json::from_slice(bytes).ok()?;
    let mut document = *copy.state.document?;
    for edit in copy.cloud_edits {
        let out = Outgoing::decode(&sheet_db::b64::decode(&edit)?).ok()?;
        if let sheet_db::remote::Edit::Canvas { transaction, .. } = out.edit
            && let Ok(applied) = document.apply(&transaction) { document = applied.document; }
    }
    let prepared = sheet_render::lay_out_recorded(&document, &None, images);
    sheet_render::capture::thumbnail_prepared(Arc::new(document), prepared, (384., 216.), 16., 1., images)
        .ok().map(|pixels| pixels.map_or(Preview::Empty, Preview::Image))
}

/// Asks before the page closes over edits the desktop doesn't have.
fn guard() {
    let leaving = Closure::<dyn Fn(web_sys::Event)>::new(|event: web_sys::Event| {
        if UNSAVED.load(Ordering::Relaxed) { event.prevent_default(); }
    });
    let _ = window().add_event_listener_with_callback("beforeunload", leaving.as_ref().unchecked_ref());
    leaving.forget();
}

/// Whether `id` can be shown now. If not, it is asked for and shown once it arrives.
pub fn arrived(s: &mut App, id: &str) -> bool {
    let Some(page) = &mut s.page else { return false };
    if page.sessions.get(id).is_some_and(|session| session.remote.open()) {
        page.opening = None;
        return true;
    }
    page.opening = Some(id.to_owned());
    if !page.sessions.contains_key(id) {
        let closed = Arc::new(AtomicBool::new(false));
        page.sessions.insert(id.to_owned(), Session { remote: Remote::new(id.to_owned()), creating: false, closed: closed.clone() });
        spawn_local(follow_design(page.handle.clone(), page.access.clone(), id.to_owned(), closed));
    }
    false
}

/// Makes a design here at once. The desktop gets it, and then its edits, as soon as it can.
pub fn create(s: &mut App, name: &str) -> Result<String, String> {
    let (Some(page), Ok(db)) = (&mut s.page, &s.db) else { return Err("Reload this page and try again.".into()) };
    let id = sheet_model::new_id("design");
    let doc = Document::empty(id.clone(), name, sheet_db::now_ms() as f64);
    db.seed(&id, &doc).map_err(|e| e.to_string())?;
    let closed = Arc::new(AtomicBool::new(false));
    page.sessions.insert(id.clone(), Session { remote: Remote::made(doc), creating: true, closed: closed.clone() });
    spawn_local(make(page.handle.clone(), page.access.clone(), id.clone(), name.to_owned(), closed));
    Ok(id)
}

/// Deletes a design on the desktop, which the list then leaves out.
pub fn delete(s: &mut App, id: &str) {
    s.drop_design(id);
    let Some((handle, access)) = s.page.as_ref().map(|p| (p.handle.clone(), p.access.clone())) else { return };
    let url = format!("/design/{id}/delete");
    spawn_local(async move {
        let failed = match post(&access, &url, b"", EDIT_MS).await {
            Ok((response, _)) if response.ok() => return,
            Ok((response, reason)) if response.status() == 409 => String::from_utf8_lossy(&reason).into_owned(),
            _ => "Sheet on your computer isn’t answering. Check that it is open and try again.".into(),
        };
        handle.update(move |s, _| s.show_error(format!("The design was not deleted. {failed}")));
    });
}

impl App {
    fn design_path(&self, id: &str) -> String {
        match self.page.as_ref().and_then(|p| p.access.token.split_once('.')) {
            Some((device, _)) => format!("/d/{device}/{id}"),
            None => format!("/design/{id}"),
        }
    }

    pub(crate) fn design_link(&self, id: &str) -> Option<String> {
        Some(format!("{}{}", window().location().origin().ok()?, self.design_path(id)))
    }

    pub(crate) fn set_visibility(&mut self, id: &str, public: bool) {
        let Some(page) = &self.page else { return };
        let (handle, access) = (page.handle.clone(), page.access.clone());
        let url = format!("/design/{id}/visibility");
        spawn_local(async move {
            let body: &[u8] = if public { b"true" } else { b"false" };
            if !post(&access, &url, body, EDIT_MS).await.is_ok_and(|(r, _)| r.ok()) {
                handle.update(|s, _| s.show_error("Could not confirm visibility. Check Sheet on your computer before sharing this link.".into()));
            }
        });
    }

    fn session(&mut self, design: &str) -> Option<&mut Session> { self.page.as_mut()?.sessions.get_mut(design) }

    fn editor_of(&mut self, design: &str) -> Option<&mut Editor> {
        let shown = match &mut self.screen { Screen::Editor(ed) => Some(ed), Screen::Home(_) => None };
        shown.into_iter().chain(&mut self.background).find(|ed| ed.design.id == design).map(Box::as_mut)
    }

    /// Shows what the browser's address names, after Back or Forward.
    fn go_to(&mut self, design: Option<String>) {
        match design {
            Some(id) => self.open(&id),
            None => {
                if let Some(page) = &mut self.page { page.opening = None; }
                if self.editor().is_some() { self.close_editor(); }
            }
        }
    }

    fn removed(&mut self) {
        let Some(page) = &mut self.page else { return };
        // Nothing would be lost, so the code screen can come straight back.
        if page.unsaved() == 0 { return sheet_web::unpair(); }
        page.removed = true;
    }

    /// The desktop no longer has this design.
    fn gone(&mut self, design: &str) {
        self.drop_design(design);
        self.show_error("That design was deleted on your computer.".into());
    }

    fn drop_design(&mut self, design: &str) {
        if let Some(page) = &mut self.page {
            if let Some(session) = page.sessions.remove(design) { session.closed.store(true, Ordering::Relaxed); }
            if page.opening.as_deref() == Some(design) { page.opening = None; }
        }
        self.close_tab(design);
        if let Ok(db) = &self.db && let Err(error) = db.drop_copy(design) { self.show_error(error.to_string()); }
    }

    fn receive_library(&mut self, mut lists: Vec<Library>, cloud: bool) -> bool {
        let App { page: Some(page), db: Ok(db), prefs, kits: shelf, .. } = self else { return false };
        let first = page.line == Line::Opening;
        let changed = std::mem::replace(&mut page.line, Line::Live) != Line::Live || page.cloud != cloud;
        page.cloud = cloud;
        let Some(library) = lists.pop() else { return changed };
        if stored(PREFS).is_none() && let Some(accent) = crate::theme::Accent::parse(&library.accent) { prefs.accent = accent; }
        let kits = library.kits.into_iter().map(|k| sheet_kits::Saved { id: k.id, at: k.at }).collect();
        for kit in shelf.follow(kits) { spawn_local(bring_kit(page.handle.clone(), page.access.clone(), kit)); }
        db.take_public(library.public);
        db.take_list(library.designs);
        if let Some(language) = crate::i18n::Language::parse(&library.language) {
            self.choose_language(language);
        }
        self.refresh_pending = true;
        self.last_home_poll = 0.;
        if first && let Some(id) = addressed() { self.open(&id); }
        true
    }

    fn receive(&mut self, design: &str, updates: Vec<Update>, info: sheet_web::StreamInfo) -> bool {
        let App { page: Some(page), db: Ok(db), images, .. } = self else { return false };
        let Some(Session { remote, .. }) = page.sessions.get_mut(design) else { return false };
        if updates.is_empty() && remote.line == Line::Live { return false; }
        let before = (remote.line.clone(), remote.guests.clone(), remote.cloud, remote.conflict);
        remote.conflict = info.conflict;
        let assets = remote.open() && updates.iter().any(|u| u.assets.is_some());
        let git = updates.iter().rev().find_map(|u| u.git.clone());
        let result = if info.cloud {
            let edits = info.edits.iter().map(|s| {
                let bytes = sheet_db::b64::decode(s).ok_or_else(|| sheet_db::DbError::Invalid("Invalid cloud edit.".into()))?;
                Outgoing::decode(&bytes)
            }).collect::<Result<Vec<_>, _>>();
            edits.and_then(|edits| remote.receive_snapshot(db, updates, Some(edits)))
        } else {
            remote.receive(db, updates)
        };
        let mut changed = before != (remote.line.clone(), remote.guests.clone(), remote.cloud, remote.conflict);
        let arrived = remote.open() && page.opening.as_deref() == Some(design);
        let retry = assets && images.retry_failed();
        if let Err(error) = result {
            self.show_error(error.to_string());
            changed = true;
        }
        if arrived {
            self.open(design);
            changed = true;
        }
        if let Some(ed) = self.editor_of(design) {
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

    fn answered(&mut self, design: &str, answer: Answer) {
        let App { page: Some(page), db: Ok(db), .. } = self else { return };
        let Some(Session { remote, .. }) = page.sessions.get_mut(design) else { return };
        let told = remote.answered(db, answer).unwrap_or_else(|e| Some(e.to_string()));
        self.external_edits.invalidate();
        self.refresh_pending = true;
        if let Some(reason) = told { self.show_error(format!("An edit was not saved. {reason}")); }
        self.send_edits();
    }

    fn send_edits(&mut self) {
        let App { page: Some(page), db: Ok(db), .. } = self else { return };
        let mut refused = Vec::new();
        for (design, session) in &mut page.sessions {
            let Some(next) = session.remote.next(db) else { continue };
            match next.encode() {
                Ok(body) => spawn_local(send(page.handle.clone(), page.access.clone(), design.clone(), body)),
                Err(e) => refused.push((design.clone(), e.to_string())),
            }
        }
        UNSAVED.store(page.unsaved() > 0, Ordering::Relaxed);
        for (design, reason) in refused { self.answered(&design, Answer::Refused(reason)); }
    }

    /// Lets go of designs whose tab is closed, once the desktop has all of their edits.
    fn release_closed(&mut self) {
        let App { page: Some(page), db: Ok(db), tab_order, .. } = self else { return };
        let done: Vec<_> = page.sessions.iter()
            .filter(|(id, s)| !s.creating && s.remote.unsaved() == 0 && page.opening.as_ref() != Some(*id) && !tab_order.contains(id))
            .map(|(id, _)| id.clone()).collect();
        for id in done {
            if let Some(session) = page.sessions.remove(&id) { session.closed.store(true, Ordering::Relaxed); }
            if let Err(error) = db.drop_copy(&id) { eprintln!("Sheet could not close its copy of {id} ({error})."); }
        }
    }

    fn fetch_thumbnails(&mut self) {
        let App { page: Some(page), screen: Screen::Home(home), .. } = self else { return };
        if page.line != Line::Live { return; }
        for (id, revision) in home.wanted() {
            if page.drawing.len() >= THUMBNAILS { break; }
            if page.drawing.insert(id.clone()) { spawn_local(thumbnail(page.handle.clone(), page.access.clone(), id, revision)); }
        }
    }

    /// Keeps the browser's address and title on what the page shows.
    fn show_place(&mut self, tx: &mut Tx) {
        let (path, title) = match self.editor() {
            Some(ed) => (self.design_path(&ed.design.id), format!("{} · Sheet", ed.design.name)),
            None => ("/".to_owned(), "Sheet".to_owned()),
        };
        let Some(page) = &mut self.page else { return };
        // The address already names a design that is on its way.
        if page.opening.is_some() || page.line == Line::Opening { return; }
        if page.place.0 != path {
            if window().location().pathname().as_deref() != Ok(path.as_str()) && let Ok(history) = window().history() {
                let _ = history.push_state_with_url(&JsValue::NULL, "", Some(&path));
            }
            page.place.0 = path;
        }
        if page.place.1 != title {
            tx.set_title(title.clone());
            page.place.1 = title;
        }
    }
}

fn show_git(ed: &mut Editor, git: Git) {
    let known = git != Git::default();
    ed.git.branch.clone_from(&git.branch);
    ed.git.read = known.then(|| Ok(Some(History {
        branch: git.branch,
        changes: if git.uncommitted { Changes::Uncommitted } else { Changes::None },
        commits: git.commits.into_iter().map(|c| Commit { hash: c.id, subject: c.subject, author: c.author, at_ms: c.at_ms }).collect(),
        git_dir: Default::default(),
    })));
}

/// Whether the desktop has the version to draw, or this page should draw its own copy.
async fn saved(handle: &Handle, design: &str) -> bool {
    for _ in 0..120 {
        let (send, take) = futures_channel::oneshot::channel();
        let id = design.to_owned();
        handle.update_if(move |s, _| {
            let _ = send.send(s.session(&id).map(|s| (s.remote.unsaved(), s.remote.line == Line::Live && !s.remote.cloud && !s.remote.full)));
            false
        });
        match take.await {
            Ok(Some((0, true))) => return true,
            Ok(Some((_, true))) => wait(250).await,
            _ => break,
        }
    }
    false
}

async fn drawn(handle: &Handle, access: &Access, design: &str, files: &[(String, Request)]) -> Result<Option<Made>, String> {
    if !saved(handle, design).await { return Ok(None); }
    let lost = || "Sheet on your computer stopped answering. Try again".to_owned();
    let url = format!("/design/{design}/export");
    let mut made = Made { files: Vec::with_capacity(files.len()), images_missing: false };
    for (name, file) in files {
        let body = serde_json::to_vec(file).map_err(|e| e.to_string())?;
        let mut tries = 0;
        let (response, bytes) = loop {
            let Ok((response, bytes)) = post(access, &url, &body, EXPORT_MS).await else { return Ok(None) };
            tries += 1;
            // Something else is being drawn.
            if response.status() != 503 || tries > 1 { break (response, bytes); }
            wait(RETRY_MS).await;
        };
        match response.status() {
            200 => {
                made.images_missing |= response.headers().has("X-Sheet-Images").unwrap_or(false);
                made.files.push((name.clone(), bytes));
            }
            409 => return Err(String::from_utf8_lossy(&bytes).trim_end_matches('.').to_owned()),
            502..=504 => return Ok(None),
            _ => return Err(lost()),
        }
    }
    Ok(Some(made))
}

/// Prefer the desktop GPU when it has this version, otherwise draw the browser's copy locally.
pub fn export(s: &mut App, _: &mut Tx, files: Vec<(String, Request)>, then: impl FnOnce(&mut App, Exported, &mut Tx) + Send + 'static) {
    let (Some(page), Some(ed)) = (&s.page, s.editor()) else { return };
    let (design, doc, images) = (ed.design.id.clone(), ed.doc.clone(), ed.images.clone());
    let (handle, access) = (page.handle.clone(), page.access.clone());
    s.show_error("Exporting…".into());
    spawn_local(async move {
        let result = drawn(&handle, &access, &design, &files).await;
        handle.update(move |s, tx| {
            let made = result.and_then(|made| {
                if let Some(made) = made { return Ok(made); }
                let db = s.db.as_ref().map_err(|e| e.to_string())?;
                let ((files, pending), missing) = sheet_render::Images::failing(|| sheet_render::Images::awaiting(|| {
                    files.into_iter().map(|(name, file)| file.run(db, &doc, &images).map(|bytes| (name, bytes))).collect::<Result<Vec<_>, _>>()
                }));
                Ok(Made { files: files?, images_missing: pending || missing })
            });
            if let Some(ed) = s.editor_mut() { ed.status = None; }
            then(s, made, tx);
        });
    });
}

async fn comment_picture(handle: Handle, access: Access, design: String, thread: String, pic: Attachment, thumbnail: bool) {
    let name = format!("{thread}/{}{}", pic.id, if thumbnail { "/thumb" } else { "" });
    let found = match get(&access, &format!("/design/{design}/picture"), Some(&name)).await {
        Ok((200, png)) => Some(png),
        _ => None,
    };
    if thumbnail && found.is_none() { wait(PICTURE_MS).await; }
    handle.update(move |s, _| {
        if thumbnail && let Some(page) = &mut s.page { page.asked.remove(&pic.id); }
        let Some(ed) = s.editor_of(&design) else { return };
        match found {
            Some(png) if thumbnail || ed.opening_picture(&pic.id) => ed.show_picture(thumbnail, pic, &png),
            None if !thumbnail => ed.status = Some("The picture could not be loaded. Check that Sheet is open on your computer and try again.".into()),
            _ => {}
        }
    });
}

/// Opens a comment's picture from the desktop's library. False when this copy has it.
pub fn fetch_picture(s: &mut App, thread: &str, pic: &Attachment) -> bool {
    let (Some(page), Ok(db), Some(ed)) = (&s.page, &s.db, s.editor()) else { return false };
    let design = ed.design.id.clone();
    let held = db.comment_image(&design, thread, &pic.id, sheet_db::comments::ImageSize::Full).is_ok_and(|png| !png.is_empty());
    let (handle, access) = (page.handle.clone(), page.access.clone());
    if let Some(ed) = s.editor_mut() { ed.open_picture((!held).then_some(&pic.id)); }
    if held { return false; }
    spawn_local(comment_picture(handle, access, design, thread.to_owned(), pic.clone(), false));
    true
}

fn fetch_comment_thumbnails(s: &mut App) {
    let Some((design, missing)) = s.editor().map(|ed| (ed.design.id.clone(), ed.missing_pictures())).filter(|(_, m)| !m.is_empty()) else { return };
    let Some(page) = &mut s.page else { return };
    for (thread, pic) in missing {
        if page.asked.insert(pic.id.clone()) {
            spawn_local(comment_picture(page.handle.clone(), page.access.clone(), design.clone(), thread, pic, true));
        }
    }
}

fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let waits = |s: &App| s.page.as_ref().map(|p| p.unsaved() > 0);
    let before = waits(s);
    if clock > 0. { sheet_web::ready(); }
    let changed = crate::poll(s, clock, tx);
    s.send_edits();
    s.release_closed();
    s.fetch_thumbnails();
    fetch_comment_thumbnails(s);
    s.show_place(tx);
    changed || before != waits(s)
}

fn view(s: &App, cx: &mut rune::Cx<App>) -> El {
    let t = s.theme(cx);
    let root = crate::view(s, cx);
    let Some(page) = &s.page else { return root };
    root.children(status::cover(&t, page))
}
