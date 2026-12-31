//! Sheet, native: the design browser and editor on Rune, over the same SQLite file the
//! desktop app keeps.
//!
//! `cargo run -p sheet` opens the window. `-- --snap out.png` renders headless (Rune tooling).

#![forbid(unsafe_code)]

#[macro_use]
mod i18n;
#[cfg(test)]
mod benchmarks;
#[cfg(test)]
mod workflow_tests;
#[cfg(not(target_arch = "wasm32"))]
mod chat;
mod agent_motion;
mod app_icon;
mod breadcrumb;
mod code_clipboard;
mod figma_import;
mod files;
mod paper_import;
mod relink;
mod component_props;
mod comments;
mod snapping;
mod spacing;
mod constraints;
#[cfg(windows)]
mod crash;
mod text_keys;
mod variable_modes;
mod editor;
mod export;
mod git_tour;
#[cfg(not(target_arch = "wasm32"))]
mod whats_new;
mod history;
mod repository;
mod editor_view;
mod frame_cache;
mod frame_grids;
mod frame_nav;
mod guides;
mod frame_picker;
mod home;
mod icons;
mod kits;
mod menu;
mod onboarding;
mod motion;
mod playback;
mod projects;
mod prototype;
mod inspector;
mod palette;
mod tabs;
mod panels;
mod props;
mod settings;
#[cfg(any(test, target_arch = "wasm32"))]
mod remote;
#[cfg(target_arch = "wasm32")]
pub mod web;
#[cfg(any(test, target_arch = "wasm32"))]
pub mod viewer;
#[cfg(not(target_arch = "wasm32"))]
mod background;
#[cfg(not(target_arch = "wasm32"))]
mod pairing;
mod shortcuts;
use shortcuts::Command;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod store_watch;
#[cfg_attr(target_arch = "wasm32", path = "updates_web.rs")]
mod updates;
mod update_toast;
mod sound;
mod lens;
mod theme;
mod variables;
mod web_capture;
mod widgets;
#[cfg(target_os = "macos")]
mod window_haptics;
mod window_material;

/// Whether this is the web version, whose library is on the desktop it is paired with.
pub const LINKED: bool = cfg!(target_arch = "wasm32");

#[cfg(not(target_arch = "wasm32"))]
use rune::AppSpec;
use rune::{Cx, Drag, El, Key, KeyEvent, TextEdit, Tx, el};
use sheet_db::Db;

use crate::editor::Editor;
use crate::home::Home;
use crate::theme::Theme;

pub enum Screen {
    Home(Home),
    Editor(Box<Editor>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    /// The window appearance that matches: the macOS materials behind the panels follow it.
    pub fn scheme(self) -> rune::ColorScheme {
        match self {
            ThemeChoice::System => rune::ColorScheme::System,
            ThemeChoice::Light => rune::ColorScheme::Light,
            ThemeChoice::Dark => rune::ColorScheme::Dark,
        }
    }
}

pub struct App {
    #[cfg(not(target_arch = "wasm32"))]
    providers: chat::Providers,
    pub db: Result<Db, String>,
    /// Agents' presence, shared with the MCP server threads.
    pub presence: sheet_server::Presence,
    /// Where agents reach Sheet, or why the server isn't running here.
    pub server: Result<std::net::SocketAddr, String>,
    last_home_poll: f64,
    store_poll_at: f64,
    refresh_pending: bool,
    agent_working: bool,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    store_watch: Option<store_watch::StoreWatch>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    existing_readers: store_watch::ExistingReaders,
    last_db_stamp: Option<(u64, i64)>,
    external_edits: editor::ExternalEdits,
    git_job: Option<repository::Job>,
    git_home_error: Option<(String, f64)>,
    uncommitted: repository::Uncommitted,
    new_branch: Option<repository::NewBranch>,
    save_wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    /// Rune allows one native file dialog at a time; queued saves wait for it to close.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) save_dialog_open: bool,
    /// Rebuilds the menu bar in the current language.
    #[cfg(target_os = "macos")]
    pub refresh_menu_bar: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    /// With a reliable WAL watch the worker can sleep until a project opens.
    project_sync: Option<sheet_db::repository::projects::SyncWorker>,
    last_press_haptic: Option<f64>,
    pan_key: Option<rune::PhysicalKeyCode>,
    zoom_key: Option<rune::PhysicalKeyCode>,
    /// Live Alt/Option while hold-to-zoom is armed; drives the zoom-out cursor.
    zoom_alt: bool,
    #[cfg(target_os = "macos")]
    editor_corner_hovered: bool,
    pub screen: Screen,
    /// The file browser while a design is open, kept with its laid-out thumbnails so going
    /// back is instant and only changed files lay out again.
    parked_home: Option<Home>,
    /// Where the file list keeps thumbnails between launches (`Home::thumbs`).
    thumbs: Option<std::path::PathBuf>,
    /// The open menu, if any (`menu.rs`).
    pub menu: Option<menu::Menu>,
    pub paint_picker: Option<inspector::PaintPicker>,
    pub theme_choice: ThemeChoice,
    /// Where text inputs bind when the screen they were built for has gone (a stale handler).
    pub scratch: TextEdit,
    pub scratch_text: TextEdit,
    /// Draws live shaders for whichever design is open.
    pub player: sheet_shaders::Player,
    /// Decoded images (assets, data URLs, remote), shared by the browser and the editor.
    pub images: sheet_render::Images,
    pub prefs: settings::Prefs,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    window: Option<rune::WindowHandle>,
    /// Where `prefs` saves: beside the database, or nowhere for an in-memory one (tests).
    pub prefs_file: Option<std::path::PathBuf>,
    /// The Settings sheet, while it is open.
    pub settings: Option<settings::Settings>,
    updates: Option<updates::Updates>,
    update_toast: update_toast::UpdateToast,
    /// Headless scenes opt in to showing the Web Capture reminder.
    web_capture_prompt_enabled: bool,
    web_capture_store: web_capture::Store,
    /// Layers copied with ⌘C, as their subtrees (parents first).
    pub clipboard: sheet_model::clipboard::Layers,
    /// The HTML that copy also put on the system clipboard, so paste can tell its own copy
    /// (pasted as layers, losslessly) from markup copied elsewhere (imported).
    pub clipboard_html: String,
    pub figma_import: figma_import::ImportState,
    /// Paper pastes whose pictures are still on their way.
    pub paper_imports: Vec<paper_import::Job>,
    /// Component libraries and their browser state.
    pub kits: kits::Kits,
    /// The theme the last view was built with, for rows a virtual list builds later.
    pub view_theme: std::cell::Cell<Theme>,
    /// Last measured canvas viewport size so newly opened designs cull off-screen frames on frame 1.
    pub last_canvas_size: [f32; 2],
    /// Designs open in tabs but not on screen. `tab_order` holds the strip's order.
    pub background: Vec<Box<Editor>>,
    #[cfg(not(target_arch = "wasm32"))]
    inactive: std::collections::HashMap<String, editor::inactive::Tab>,
    /// The open tabs' design ids, in the order the strip shows them.
    pub tab_order: Vec<String>,
    /// Adding a tab preserves every existing key. Closing one can shift them.
    #[cfg(not(target_os = "macos"))]
    tab_prefix: u64,
    /// The ⌘K palette, while it is open.
    pub palette: Option<palette::Palette>,
    /// The welcome, while it is up (`onboarding.rs`).
    pub onboarding: Option<onboarding::Onboarding>,
    /// The version control tour, while it is up (`git_tour.rs`).
    git_tour: Option<git_tour::Tour>,
    #[cfg(not(target_arch = "wasm32"))]
    whats_new: whats_new::Dialog,
    /// A snapshot or script run, with no real windows to open.
    headless: bool,
    /// The web version's own address and the browsers that may open it.
    #[cfg(not(target_arch = "wasm32"))]
    pairing: pairing::Pairing,
    /// The connection to the desktop this page is paired with.
    #[cfg(target_arch = "wasm32")]
    page: Option<web::Page>,
}

#[cfg(not(target_arch = "wasm32"))]
/// Asset bytes read from the database at `path`; each read opens its own connection, since
/// remote and asset images also load on worker threads.
fn asset_source(path: std::path::PathBuf) -> sheet_render::AssetSource {
    std::sync::Arc::new(move |id: &str| Db::read_asset_at(&path, id).ok().flatten().map(|(_, b)| b))
}

struct Startup {
    path: std::path::PathBuf,
    prefs_file: Option<std::path::PathBuf>,
    prefs: settings::Prefs,
    /// Thumbnails for the first frame.
    kept: Vec<home::Kept>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    existing_readers: store_watch::ExistingReaders,
}

/// One folder per database file, so a copy (`SHEET_DATA_DIR`, a test db) beside the
/// real one never reads or replaces its thumbnails.
fn thumbs_dir(path: &std::path::Path) -> Option<std::path::PathBuf> {
    (path.as_os_str() != ":memory:").then(|| match path.file_stem().and_then(|s| s.to_str()) {
        Some(stem) if path.file_name().is_some_and(|n| n != "sheet.db") => path.with_file_name(format!("thumbnails-{stem}")),
        _ => path.with_file_name("thumbnails"),
    })
}

impl Startup {
    fn new(path: std::path::PathBuf) -> Self {
        let prefs_file = (path.as_os_str() != ":memory:").then(|| path.with_file_name("settings.json"));
        let prefs = prefs_file.as_deref().map(settings::Prefs::load_at).unwrap_or_default();
        Self {
            path, prefs_file, prefs, kept: Vec::new(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            existing_readers: Default::default(),
        }
    }

    fn open(self) -> (Self, Result<Db, String>) {
        #[cfg(target_os = "macos")]
        let existing_readers = store_watch::ExistingReaders::detect(&self.path);
        let mut startup = Self {
            #[cfg(target_os = "macos")]
            existing_readers,
            ..self
        };
        let db = Db::open(&startup.path).map_err(|e| e.to_string());
        if let (Ok(_), Some(dir)) = (&db, thumbs_dir(&startup.path)) {
            const WAIT: std::time::Duration = std::time::Duration::from_millis(120);
            startup.kept = home::first_screen_within(&startup.path, &dir, WAIT);
        }
        (startup, db)
    }
}

impl App {
    #[cfg(test)]
    fn init_at(path: std::path::PathBuf, headless: bool) -> App {
        let images = Self::images(&path);
        Self::from_startup(Startup::new(path).open(), headless, images)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn images(path: &std::path::Path) -> sheet_render::Images {
        let images = sheet_render::Images::new(asset_source(path.to_owned()), true);
        if path.as_os_str() == ":memory:" { return images; }
        let library = path.to_owned();
        images.guarded(move |src| Db::is_guest_source(&library, src))
    }

    fn from_startup((startup, db): (Startup, Result<Db, String>), headless: bool, images: sheet_render::Images) -> App {
        let Startup { path, prefs_file, prefs, kept, .. } = startup;
        let player = sheet_shaders::Player::spawn();
        let kits_file = (path.as_os_str() != ":memory:").then(|| path.clone());
        let thumbs = thumbs_dir(&path);
        let mut home = Home::new(images.clone(), player.clone(), thumbs.clone());
        match &db {
            Ok(db) => {
                home.show_kept(kept);
                home.refresh(db);
                // The window shows first. A live window schedules thumbnails from poll.
                // A snapshot has no frames after the first, so it lays them all out now and
                // waits (up to a limit) for the images they show to decode.
                if headless {
                    home.settle_previews(db);
                }
            }
            Err(e) => home.error = Some(e.clone()),
        }
        let presence = sheet_server::Presence::default();
        let projects = (!headless && db.is_ok() && !home.projects.is_empty()).then(|| sheet_db::repository::projects::SyncWorker::start(&path)).and_then(|started| {
            started.inspect_err(|e| home.error = Some(format!("Project folders are not syncing ({e}). Reopen Sheet to try again."))).ok()
        });
        #[cfg(target_arch = "wasm32")]
        let server = Err("Agents connect to Sheet on the desktop.".to_owned());
        #[cfg(not(target_arch = "wasm32"))]
        let server = if headless || db.is_err() {
            Err("not started".into())
        } else {
            let addr = std::env::var("SHEET_MCP_ADDR").unwrap_or_else(|_| sheet_server::DEFAULT_ADDR.into());
            sheet_server::background::claim(&addr, path, presence.clone()).map_err(|e| e.to_string())
        };
        let onboarding = (!headless && (onboarding::ALWAYS || !prefs.onboarded))
            .then(|| onboarding::Onboarding::new(prefs.agent_transport.endpoint(&server, &db)));
        let git_tour = (!headless && db.is_ok() && onboarding.is_none() && git_tour::due(&prefs)).then(git_tour::Tour::new);
        #[cfg(not(target_arch = "wasm32"))]
        let whats_new = whats_new::Dialog::startup(&prefs, !headless && db.is_ok());
        App {
            #[cfg(not(target_arch = "wasm32"))]
            providers: Default::default(),
            db,
            presence,
            server,
            last_home_poll: 0.0,
            store_poll_at: 0.0,
            refresh_pending: true,
            agent_working: false,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            store_watch: None,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            existing_readers: startup.existing_readers,
            last_db_stamp: None,
            external_edits: Default::default(),
            git_job: None,
            git_home_error: None,
            uncommitted: Default::default(),
            new_branch: None,
            save_wake: None,
            #[cfg(not(target_arch = "wasm32"))]
            save_dialog_open: false,
            #[cfg(target_os = "macos")]
            refresh_menu_bar: None,
            project_sync: projects,
            last_press_haptic: None,
            pan_key: None,
            zoom_key: None,
            zoom_alt: false,
            #[cfg(target_os = "macos")]
            editor_corner_hovered: false,
            screen: Screen::Home(home),
            parked_home: None,
            thumbs,
            menu: None,
            paint_picker: None,
            theme_choice: prefs.theme,
            scratch: TextEdit::new(""),
            scratch_text: TextEdit::new(""),
            player,
            images,
            prefs,
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            window: None,
            prefs_file,
            settings: None,
            updates: None,
            update_toast: Default::default(),
            web_capture_prompt_enabled: !headless,
            web_capture_store: Default::default(),
            clipboard: Default::default(),
            clipboard_html: String::new(),
            figma_import: figma_import::ImportState::default(),
            paper_imports: Vec::new(),
            kits: kits::Kits::new(kits_file),
            view_theme: std::cell::Cell::new(Theme::dark()),
            last_canvas_size: [0.0, 0.0],
            background: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            inactive: Default::default(),
            tab_order: Vec::new(),
            #[cfg(not(target_os = "macos"))]
            tab_prefix: 0,
            palette: None,
            onboarding,
            git_tour,
            #[cfg(not(target_arch = "wasm32"))]
            whats_new,
            headless,
            #[cfg(not(target_arch = "wasm32"))]
            pairing: Default::default(),
            #[cfg(target_arch = "wasm32")]
            page: None,
        }
    }

    pub fn theme(&self, cx: &Cx<App>) -> Theme {
        let base = match self.theme_choice {
            ThemeChoice::System => Theme::of(cx.system_dark()),
            ThemeChoice::Light => Theme::light(),
            ThemeChoice::Dark => Theme::dark(),
        };
        // No blur on CPU painting or software GPUs (BlurPolicy::Auto): panels go opaque there.
        let vibrancy = cx.blur_allowed() && if cfg!(target_os = "macos") { !cx.system_reduced_transparency() } else { self.prefs.vibrancy };
        base.with_accent(self.prefs.accent).with_materials(vibrancy, self.prefs.glass())
    }

    pub fn open_settings(&mut self) {
        if self.settings.is_none() {
            self.settings = Some(settings::Settings::open(self.agent_endpoint()));
        }
    }

    /// Flips to the other of light and dark from what is on screen now (`dark_now`), so a
    /// System choice flips the way it looks, and makes the window follow.
    pub fn toggle_theme(&mut self, dark_now: bool, tx: &mut rune::Tx) {
        let next = if dark_now { ThemeChoice::Light } else { ThemeChoice::Dark };
        // The web version's settings have no System to go back to, so this goes back to it.
        #[cfg(target_arch = "wasm32")]
        let next = if web::system_dark() == Some(!dark_now) { ThemeChoice::System } else { next };
        self.set_prefs(|p| p.theme = next);
        tx.set_color_scheme(next.scheme());
    }

    pub fn editor(&self) -> Option<&Editor> {
        match &self.screen {
            Screen::Editor(e) => Some(e),
            Screen::Home(_) => None,
        }
    }

    pub fn editor_mut(&mut self) -> Option<&mut Editor> {
        match &mut self.screen {
            Screen::Editor(e) => Some(e),
            Screen::Home(_) => None,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn editor_by_id_mut(&mut self, id: &str) -> Option<&mut Editor> {
        let Self { screen, background, .. } = self;
        if let Screen::Editor(ed) = screen && ed.design.id == id {
            return Some(ed);
        }
        background.iter_mut().find(|e| e.design.id == id).map(Box::as_mut)
    }

    /// The editor's text field `f` names, or a scratch field when the editor has gone.
    pub fn editor_edit(&mut self, f: impl for<'a> FnOnce(&'a mut Editor) -> Option<&'a mut TextEdit>) -> &mut TextEdit {
        let App { screen, scratch, .. } = self;
        match screen {
            Screen::Editor(e) => f(e).unwrap_or(scratch),
            Screen::Home(_) => scratch,
        }
    }

    /// Runs `f` with the open editor and the database, when both are there.
    pub fn with_editor(&mut self, f: impl FnOnce(&mut Editor, &Db)) {
        if self.figma_import.is_importing() { return; }
        let App { db, screen, .. } = self;
        if let (Ok(db), Screen::Editor(e)) = (db, screen) {
            f(e, db);
        }
        self.publish_play();
    }

    fn publish_play(&self) {
        self.presence.publish_play(self.editor().and_then(|ed| {
            let play = ed.prototype.as_ref()?;
            Some(sheet_server::presence::PlayState {
                design_id: ed.design.id.clone(),
                frame_id: play.current.clone(),
                hovered_node_id: play.hovered.clone(),
                focused_node_id: play.focused.clone(),
            })
        }));
    }

    pub(crate) fn with_home(&mut self, f: impl FnOnce(&mut Home, &Db)) {
        if self.figma_import.is_importing() { return; }
        let App { db, screen, .. } = self;
        if let (Ok(db), Screen::Home(h)) = (db, screen) {
            f(h, db);
        }
    }

    /// An external link may select a live design (and optionally a page, node, or frame), never restore a file or edit it.
    fn open_design_link(&mut self, url: &str, tx: &mut Tx) {
        if !url.starts_with(sheet_server::DESIGN_URL_PREFIX) { return }
        let message = match sheet_server::DesignLink::parse(url) {
            None => "This design link is invalid. Open the design by name with the search palette.".to_owned(),
            Some(link) => {
                let Ok(db) = &self.db else { return };
                match db.current_design(&link.design_id) {
                    Ok((summary, _)) if summary.archived_at.is_some() =>
                        format!("“{}” is archived. Choose another design from Home.", summary.name),
                    Err(sheet_db::DbError::NotFound { .. }) =>
                        "This design is missing from the local library. Check the link or open it on the Mac where it was created.".to_owned(),
                    Err(error) => format!("Could not open this design ({error}). Your current tab is unchanged."),
                    Ok(_) => {
                        if self.figma_import.is_importing() { return; }
                        self.onboarding = None;
                        self.settings = None;
                        inspector::close_paint_picker(self, false);
                        let has_target = link.page.is_some() || link.node.is_some();
                        if has_target {
                            if let Screen::Editor(e) = &mut self.screen && e.design.id == link.design_id {
                                e.set_notice(None);
                            } else if let Some(e) = self.background.iter_mut().find(|e| e.design.id == link.design_id) {
                                e.set_notice(None);
                            }
                        }
                        self.open(&link.design_id);
                        if has_target
                            && let Screen::Editor(e) = &mut self.screen
                            && e.design.id == link.design_id
                            && let Some(warning) = e.focus_target(link.page, link.node.as_deref())
                        {
                            e.status = Some(warning);
                            e.status_seen = None;
                        }
                        tabs::reveal_active(self, tx);
                        return;
                    }
                }
            }
        };
        match &mut self.screen {
            Screen::Home(h) => h.error = Some(message),
            Screen::Editor(e) => e.status = Some(message),
        }
    }

    /// Shows design `id` in its tab: the one on screen, a tab behind it brought forward, or a
    /// new tab. The screen it replaces stays open behind it.
    pub fn open(&mut self, id: &str) {
        if self.figma_import.is_importing() { return; }
        self.menu = None;
        self.palette = None;
        if self.editor().is_some_and(|e| e.design.id == id) {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if !web::arrived(self, id) { return; }
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(error) = self.restore_tab(id) {
            self.show_error(format!("That design could not be opened ({error}). This one is unchanged."));
            return;
        }
        self.with_editor(|e, db| e.save_cameras(db));
        let App { db, background, images, player, last_db_stamp, .. } = self;
        let Ok(db) = db else { return };
        let opened = match background.iter().position(|e| e.design.id == id) {
            Some(k) => {
                let mut ed = background.remove(k);
                ed.reactivated();
                // It missed agents' writes and its shaders while it was behind.
                ed.observe_agents(&self.presence, sheet_db::now_ms());
                // A long-parked tab may no longer be in the shared cache.
                // Its own snapshot is valid until either field changes.
                if !db.design_version(id).is_ok_and(|(revision, name)| revision == ed.revision() && name == ed.doc.name) {
                    ed.reload_external(db);
                }
                ed.load_canvas_guides(db);
                // The player drew another screen meanwhile: hand it this one's plan again.
                ed.sync_shaders();
                if !ed.refresh_comments(db) {
                    *last_db_stamp = None;
                }
                Ok(ed)
            }
            None => db.current_design(id).map(|(summary, doc)| {
                // Load folded layers first so Editor::open computes layer rows once.
                let (collapsed, collapsed_err) = match Editor::read_folds(db, &summary.id, &doc) {
                    Ok(ids) => (ids, None),
                    Err(e) => (Default::default(), Some(format!("The folded layers could not be read ({e}); every layer starts open."))),
                };
                // Images only the closed screen used are dropped once the design is laid out.
                let imgs = if self.headless { images.inline_local() } else { images.clone() };
                let mut ed = images.sweep(|| Editor::open_with_collapsed(summary, doc, player.clone(), imgs, collapsed));
                if let Some(msg) = collapsed_err {
                    ed.status = Some(msg);
                }
                if !ed.refresh_comments(db) {
                    *last_db_stamp = None;
                }
                ed.refresh_files(db);
                #[cfg(not(target_arch = "wasm32"))]
                if self.prefs.agent_chat { ed.show_chat(); }
                ed.load_cameras(db);
                ed.load_frame_grids(db);
                ed.load_canvas_guides(db);
                if self.last_canvas_size[0] > 0.0 && self.last_canvas_size[1] > 0.0 {
                    let has_saved_camera = ed.has_saved_camera();
                    ed.viewport = [0.0, 0.0, self.last_canvas_size[0], self.last_canvas_size[1]];
                    ed.fit_or_restore();
                    // Keep an inferred fit provisional until the first real canvas layout measures viewport.
                    if !has_saved_camera {
                        ed.fitted = false;
                    }
                }
                Box::new(ed)
            }),
        };
        match opened {
            Ok(mut ed) => {
                if let Some(wake) = &self.save_wake {
                    ed.on_save_finished(wake.clone());
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        ed.frame_cache.connect(wake.clone());
                        ed.nav.connect(wake);
                    }
                }
                ed.global_assets = self.prefs.global_assets;
                #[cfg(not(target_arch = "wasm32"))]
                {
                    ed.chat.enabled = self.prefs.agent_chat;
                    if !self.prefs.agent_chat && ed.left == editor::LeftTab::Chat { ed.set_left(editor::LeftTab::Layers); }
                }
                // A parked tab can miss uploads while another design consumes the database change.
                if ed.left == editor::LeftTab::Assets && !ed.refresh_assets(db) { *last_db_stamp = None; }
                ed.publish_focus(db);
                if !self.tab_order.iter().any(|t| t == id) {
                    self.tab_order.push(id.to_owned());
                }
                match std::mem::replace(&mut self.screen, Screen::Editor(ed)) {
                    Screen::Home(mut h) => {
                        h.park();
                        self.parked_home = Some(h);
                    }
                    Screen::Editor(mut prev) => {
                        prev.park();
                        self.background.push(prev);
                    }
                }
            }
            Err(e) => match &mut self.screen {
                Screen::Home(h) => h.error = Some(e.to_string()),
                Screen::Editor(ed) => ed.status = Some(format!("That design could not be opened ({e}). This one is unchanged.")),
            },
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.trim_tabs();
        self.publish_play();
    }

    /// Goes to the file browser; the open design stays in its tab.
    pub fn close_editor(&mut self) {
        if self.figma_import.is_importing() { return; }
        #[cfg(target_os = "macos")]
        { self.editor_corner_hovered = false; }
        self.menu = None;
        self.external_edits.park();
        self.with_editor(|e, db| e.save_cameras(db));
        let mut home = self.parked_home.take().unwrap_or_else(|| Home::new(self.images.clone(), self.player.clone(), self.thumbs.clone()));
        if let Ok(db) = &self.db {
            // Retry on the next Home poll if another process holds the writer.
            let _ = db.try_clear_editor_focus();
            home.refresh(db);
            home.build_previews(db, std::time::Duration::from_millis(12));
        }
        // The editor's shader jobs replaced the thumbnails' stills; ask for them again.
        home.sync_shaders();
        if let Screen::Editor(mut ed) = std::mem::replace(&mut self.screen, Screen::Home(home)) {
            ed.park();
            self.background.push(ed);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.trim_tabs();
        self.publish_play();
    }

    /// Dismiss the tab for a seemingly untouched scratch file. The database
    /// decides whether it actually qualifies for recoverable archival.
    pub fn go_home(&mut self) {
        let empty_new = self.editor().filter(|e| e.created_here && e.design.revision == 0 && e.doc.nodes.is_empty()).map(|e| e.design.id.clone());
        self.close_editor();
        if let Some(id) = empty_new {
            self.close_tab(&id);
        }
    }

    /// Closes design `id`'s tab, freeing its document, layout and history.
    /// Closing the tab shows the next one, or the files. Text still being typed is saved
    /// first; if it can't be, the tab stays open and says why.
    pub fn close_tab(&mut self, id: &str) {
        if self.figma_import.is_importing() || !self.save_typed_text(id) { return; }
        self.close_tab_inner(id, None);
    }

    /// Saves the text being typed in design `id`. False, showing the design with the
    /// reason, when it could not be saved.
    fn save_typed_text(&mut self, id: &str) -> bool {
        let App { db: Ok(db), screen, background, .. } = self else { return true };
        let shown = match screen { Screen::Editor(ed) => Some(ed), Screen::Home(_) => None };
        let Some(ed) = shown.into_iter().chain(background).find(|ed| ed.design.id == id && ed.canvas_text.is_some()) else { return true };
        ed.status = None;
        ed.commit_canvas_text(db);
        if ed.canvas_text.is_none() { return true; }
        ed.status.get_or_insert_with(|| "Finish or discard the unsaved text edit before closing this tab.".into());
        ed.status_seen = None;
        if self.editor().is_none_or(|ed| ed.design.id != id) { self.open(id); }
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn close_failed_import(&mut self, id: &str, original_name: &str) {
        self.close_tab_inner(id, Some(original_name));
    }

    fn close_tab_inner(&mut self, id: &str, failed_import: Option<&str>) {
        if self.figma_import.is_importing() { return; }
        self.menu = None;
        let Some(at) = self.tab_order.iter().position(|t| t == id) else { return };
        self.tab_order.remove(at);
        #[cfg(not(target_os = "macos"))]
        { self.tab_prefix = self.tab_prefix.wrapping_add(1); }
        let mut closed = if self.editor().is_some_and(|e| e.design.id == id) {
            let next = self.tab_order.get(at).or_else(|| self.tab_order.last()).cloned();
            let current = match next {
                Some(n) => {
                    self.open(&n);
                    if self.editor().is_some_and(|e| e.design.id == id) {
                        self.tab_order.insert(at, id.to_owned());
                        return;
                    }
                    self.background.iter().position(|e| e.design.id == id).map(|k| self.background.remove(k))
                }
                None => {
                    self.close_editor();
                    self.background.pop()
                }
            };
            current
        } else {
            self.background.iter().position(|e| e.design.id == id).map(|k| self.background.remove(k))
        };
        let mut failures = Vec::new();
        if let Some(ed) = &mut closed && let Ok(db) = &self.db {
            #[cfg(not(target_arch = "wasm32"))]
            ed.chat.release(db);
            if let Some(error) = ed.finish_saves(db) {
                failures.push(format!("{}: {error}", ed.design.name));
            }
            db.release_snapshots(id);
        }
        if self.tab_order.is_empty() && matches!(self.screen, Screen::Home(_)) {
            self.images.release_originals();
        }
        let untouched = closed.is_some_and(|ed| ed.created_here && ed.design.revision == 0);
        #[cfg(not(target_arch = "wasm32"))]
        let untouched = self.inactive.remove(id).is_some_and(|tab| tab.created_here && tab.design.revision == 0) || untouched;
        if let Ok(db) = &self.db
            && untouched
            // A confirmed delete owns its entire transaction, including for a blank tab.
            && !matches!(&self.screen, Screen::Home(h) if h.confirm_delete.as_ref().is_some_and(|c| c.id == id))
        {
            let archived = match failed_import {
                Some(name) => db.archive_untouched_named(id, name),
                None => db.archive_untouched(id),
            };
            match archived {
                Ok(true) => self.with_home(|h, db| h.refresh(db)),
                Ok(false) => {}
                Err(e) => failures.push(format!("Could not hide the blank design ({e}). It remains in your files.")),
            }
        }
        if !failures.is_empty() {
            self.show_error(failures.join(" "));
        }
    }

    pub(crate) fn show_error(&mut self, message: String) {
        if let Some(settings) = &mut self.settings {
            settings.messages = vec![message];
            return;
        }
        match &mut self.screen {
            Screen::Home(h) => h.error = Some(message),
            Screen::Editor(e) => {
                e.status = Some(message);
                e.status_seen = None;
            }
        }
    }

    /// A new, empty design in a new tab.
    pub fn create(&mut self) {
        self.create_named("Untitled");
    }

    fn create_named(&mut self, name: &str) {
        if self.figma_import.is_importing() { return; }
        #[cfg(target_arch = "wasm32")]
        match web::create(self, name) {
            Ok(id) => self.open(&id),
            Err(e) => self.show_error(e),
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.create_here(name);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn create_here(&mut self, name: &str) {
        let created = match &self.db {
            Ok(db) => match self.editor() {
                // A new design joins the project on screen, whichever Home last showed.
                Some(ed) => Ok(ed.files.as_ref().map(|f| f.root.clone())),
                None => db.current_project().map(|p| p.map(|p| p.root)),
            }
                .and_then(|root| db.create_in_project(name, root.as_deref()))
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.clone()),
        };
        match created {
            Ok(d) => {
                self.open(&d.id);
                if let Some(e) = self.editor_mut().filter(|e| e.design.id == d.id) {
                    e.created_here = true;
                }
            }
            Err(e) => {
                if let Screen::Home(h) = &mut self.screen {
                    h.error = Some(e);
                }
            }
        }
    }

    fn home_action(&mut self, f: impl FnOnce(&Db) -> Result<(), sheet_db::DbError>) {
        self.with_home(|h, db| {
            if let Err(e) = f(db) {
                h.error = Some(e.to_string());
            }
            h.refresh(db);
        });
    }

    pub fn duplicate(&mut self, id: &str) {
        self.home_action(|db| db.duplicate(id).map(|_| ()));
    }

    pub fn canvas_drag(&mut self, d: &mut Drag, tx: &mut Tx) {
        let space_held = self.pan_key.is_some();
        let zoom_held = self.zoom_key.is_some();
        self.with_editor(|e, db| {
            #[cfg(target_os = "macos")]
            let inspector = e.inspector_open();
            editor_view::canvas_drag(e, db, d, tx, space_held, zoom_held);
            // Rune normally snaps pointer-drag commits. Only animate the change
            // that opens or dismisses the inspector, never a drag's live preview.
            #[cfg(target_os = "macos")]
            if inspector != e.inspector_open() { tx.animated(); }
        });
    }

    /// A selection handle: the box follows live; release saves one transaction.
    pub fn resize_drag(&mut self, handle: [i8; 2], d: &mut Drag, tx: &mut Tx) {
        let shift = tx.mods().shift;
        self.with_editor(|e, db| match d.phase {
            rune::Phase::Down => e.begin_resize(handle),
            rune::Phase::Move => {
                let zoom = e.zoom;
                let free = tx.mods().cmd || tx.mods().ctrl;
                let guided = e.snap_guides_showing();
                let changed = e.preview_resize_with([d.dx / zoom, d.dy / zoom], shift, free);
                let guided = guided || e.snap_guides_showing();
                if !changed && !guided {
                    tx.live_only();
                } else if !e.rulers && !guided && !e.resize_updates_inspector() && let Some(token) = e.resize_region.mount_token() {
                    tx.retained_only(token);
                }
            }
            rune::Phase::Up => e.end_resize(db, d.cancelled()),
        });
    }
}

/// Watches the store: an agent's write reloads the open design, and the file list follows
/// new, renamed and removed designs.
fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    use std::time::Duration;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let event = s.store_watch.as_ref().and_then(store_watch::StoreWatch::changed);
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let event: Option<bool> = None;
    if event.is_none() && !s.headless && s.db.is_ok() {
        // A gesture can poll once per input frame. Keep one fallback check
        // on its original cadence instead of perpetuating each of those
        // frames as a separate timer after the camera stops.
        const STORE_POLL: rune::WakeKey = rune::WakeKey::new(1);
        let every = if matches!(s.screen, Screen::Editor(_)) { 0.4 } else { 1.0 };
        if s.store_poll_at <= clock || s.store_poll_at > clock + every {
            s.store_poll_at = clock + every;
        }
        tx.wake_at_key(STORE_POLL, s.store_poll_at);
    }
    if event == Some(true) {
        s.external_edits.invalidate();
        s.refresh_pending = true;
    }
    let now = sheet_db::now_ms();
    let presence = s.presence.clone();
    let mut changed = onboarding::poll(s, tx);
    changed |= git_tour::poll(s, tx);
    #[cfg(not(target_arch = "wasm32"))]
    { changed |= whats_new::poll(s); }
    changed |= s.poll_figma_import(tx);
    changed |= relink::poll(s, tx);
    // The import owns the write transaction on a worker. Avoid focus/autosave
    // work waiting for that writer from this UI thread; the modal owns input.
    if s.figma_import.is_importing() { return changed; }
    changed |= s.poll_paper_imports(tx);
    changed |= export::poll(s, tx);
    changed |= kits::poll(s, tx);
    changed |= repository::poll(s, tx);
    changed |= match &mut s.screen {
        Screen::Editor(e) => repository::follow_branch(e),
        Screen::Home(h) => h.follow_branch(),
    };
    changed |= repository::poll_uncommitted(s, tx);
    if let Some((_, until)) = &mut s.git_home_error {
        if *until == 0.0 { *until = clock + 6.0; }
        if *until <= clock || !matches!(s.screen, Screen::Home(_)) {
            s.git_home_error = None;
            changed = true;
        } else {
            tx.wake_at(*until);
        }
    }
    changed |= update_toast::poll(s, clock, tx);
    changed |= web_capture::poll(s, tx);
    // The agent status answers from a thread: look often while it is pending, and redraw
    // only when the answer lands.
    if let Some(st) = s.settings.as_mut() {
        if st.busy() {
            tx.wake_after(std::time::Duration::from_millis(100));
        }
        changed |= st.arrived(&presence, now);
    }
    let clients = s.settings.as_ref().is_some_and(|st| st.section == settings::Section::Agents);
    let design = s.editor().map(|e| e.design.id.as_str());
    if (clients || design.is_some()) && let Some(at) = presence.next_expiry(design, clients, now) {
        tx.wake_after(Duration::from_millis((at - now) as u64));
    }
    #[cfg(not(target_arch = "wasm32"))]
    { changed |= pairing::poll(s, clock, tx); }
    #[cfg(not(target_arch = "wasm32"))]
    { changed |= chat::poll(s, tx); }
    let App { db, screen, last_home_poll, refresh_pending, last_db_stamp, external_edits, background, .. } = s;
    let Ok(db) = db else { return changed };
    for ed in background.iter_mut() {
        changed |= ed.poll_saves(db);
    }
    if let Screen::Editor(ed) = screen {
        changed |= ed.frame_cache.poll();
        changed |= ed.poll_saves(db);
    }
    let generation = db.edit_generation();
    *refresh_pending |= last_db_stamp.is_none_or(|stamp| stamp.0 != generation)
        || (event.is_none() && clock - *last_home_poll >= 2.0);
    let pending_stamp = if *refresh_pending && (last_db_stamp.is_none() || clock - *last_home_poll >= 0.1) {
        *last_home_poll = clock;
        *refresh_pending = false;
        let stamp = (generation, db.data_version());
        (*last_db_stamp != Some(stamp)).then_some(stamp)
    } else {
        if *refresh_pending {
            tx.wake_at(*last_home_poll + 0.1);
        }
        None
    };
    let mut refresh_ok = true;
    if pending_stamp.is_some() {
        #[cfg(not(target_arch = "wasm32"))]
        { refresh_ok &= editor::inactive::refresh(&mut s.inactive, db, now, &mut changed); }
        for ed in background.iter_mut() {
            refresh_ok &= ed.refresh_name(db, &mut changed);
            if let Err(error) = ed.refresh_tab_activity(db, now) {
                if error.is_busy() {
                    refresh_ok = false;
                } else {
                    eprintln!("Sheet could not check agent activity in tab {} ({error}).", ed.design.id);
                }
            }
        }
    }
    let mut navigating = false;
    let mut refresh_preview = false;
    match screen {
        Screen::Editor(e) => {
            // Observe the request against the old layout before applying its revision.
            navigating = matches!(e.gesture, editor::Gesture::Panning { .. }) || e.agent_motion.paused(clock, tx);
            if !navigating {
                changed |= e.observe_agents(&presence, now);
            }
            changed |= external_edits.poll(e, db, clock, event.is_some(), tx);
            if !navigating && e.images_arrived() {
                refresh_preview = panels::refresh_awaiting_export_preview(e);
                changed = true;
            }
            if !navigating {
                changed |= e.step_follow(tx);
                changed |= e.agent_motion.step(tx);
            }
            changed |= e.step_navigation(clock, s.headless, tx);
            changed |= e.poll_comment_pictures(tx);
            changed |= e.step_motion(clock);
            changed |= e.step_focus(clock, tx);
            changed |= e.step_prototype(clock, tx);
            if let Some(play) = &e.playing {
                tx.wake_after(play.next_wake(clock));
            }
            if !e.publish_focus(db) {
                tx.wake_after(Duration::from_millis(100));
            }
            e.lay_out_pages_ahead(clock, s.save_wake.as_ref(), tx);
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            s.existing_readers.poll(db, clock, tx);
            // Agent comments and asset uploads can change without a canvas edit.
            if pending_stamp.is_some() {
                refresh_ok &= e.refresh_name(db, &mut changed);
                refresh_ok &= e.refresh_open_assets(db, &mut changed);
                let before = e.comments.clone();
                refresh_ok &= e.refresh_comments(db);
                changed |= before != e.comments;
                changed |= e.refresh_files(db);
                e.git.stale = true;
            }
            // A notice leaves on its own after six seconds.
            match (&e.status, &e.status_seen) {
                (None, _) => e.status_seen = None,
                (Some(m), _) if s.git_job.as_ref().is_some_and(|job| job.progress == m) => {}
                (Some(m), _) if e.export_in_progress(m) => e.status_seen = None,
                (Some(m), Some((seen, at))) if m == seen => {
                    if clock - at >= 6.0 {
                        e.set_notice(None);
                        changed = true;
                    } else {
                        tx.wake_at(at + 6.0);
                    }
                }
                (Some(m), _) => {
                    e.status_seen = Some((m.clone(), clock));
                    tx.wake_at(clock + 6.0);
                }
            }
        }
        Screen::Home(h) => {
            if db.try_clear_editor_focus().is_err() {
                tx.wake_after(Duration::from_millis(100));
            }
            if pending_stamp.is_some() {
                s.uncommitted.stale = true;
                if let (Ok(heads), Ok(projects)) = (db.project_heads(), db.projects()) {
                    if heads != h.designs || projects != h.projects {
                        h.projects = projects;
                        h.branch_checked = None;
                        h.follow_branch();
                        h.replace_designs(db, heads);
                        changed = true;
                    }
                    refresh_ok &= h.follow_assets(db).is_ok();
                } else {
                    refresh_ok = false;
                }
            }
            if let Some(at) = h.retry_failed(db, clock) { tx.wake_at(at); }
            // A completed thumbnail wakes Rune. Only headless and synchronous
            // fallbacks use the time budget here.
            changed |= h.build_previews(db, std::time::Duration::from_millis(8));
            if h.needs_preview_step() {
                tx.wake_after(Duration::ZERO);
            }
        }
    }
    if let Some(stamp) = pending_stamp {
        // A newly linked folder changes the same database stamp as a design
        // edit. Keep the periodic worker on platforms without a WAL watch.
        if !LINKED && !s.headless && let Some(path) = db.database_path() {
            let needed = if event.is_none() { Ok(true) } else { db.projects().map(|p| !p.is_empty()) };
            match needed {
                Ok(false) => s.project_sync = None,
                Ok(true) if s.project_sync.is_none() => {
                    match sheet_db::repository::projects::SyncWorker::start(path) {
                        Ok(worker) => s.project_sync = Some(worker),
                        Err(error) => {
                            let message = format!("Project folders are not syncing ({error}). Reopen Sheet to try again.");
                            match screen {
                                Screen::Home(h) => h.error = Some(message),
                                Screen::Editor(ed) => ed.status = Some(message),
                            }
                            changed = true;
                            refresh_ok &= !error.is_busy();
                        }
                    }
                }
                Ok(true) => {}
                Err(_) => refresh_ok = false,
            }
        }
        if refresh_ok && stamp.1 != 0 {
            *last_db_stamp = Some(stamp);
        } else {
            *refresh_pending = true;
            external_edits.invalidate();
            tx.wake_after(Duration::from_millis(400));
        }
    }
    // Include writes that finished between two display frames. Schedule the
    // next working mark only while a visible tab can show one.
    #[cfg(not(target_arch = "wasm32"))]
    s.trim_tabs();
    let dithering = presence.any_matching(&s.tab_order, now, |a| agent_motion::dither::working(a, now))
        || s.editor().is_some_and(|ed| ed.recent_tab_activity(now))
        || s.background.iter().any(|ed| ed.recent_tab_activity(now));
    #[cfg(not(target_arch = "wasm32"))]
    let dithering = dithering || s.inactive.values().any(|tab| tab.active(now));
    changed |= std::mem::replace(&mut s.agent_working, dithering) != dithering;
    if dithering && !navigating {
        tx.wake_after(Duration::from_millis(agent_motion::dither::STEP_MS));
        changed = true;
    }
    if refresh_preview {
        if s.editor().is_some_and(|e| e.panel_format() == editor::ExportFormat::Svg) {
            s.preview_svg(tx);
        } else {
            s.preview_canvas(tx);
        }
    }
    s.publish_play();
    changed
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    // Settings › Interface size, as a page zoom over the whole window.
    cx.zoom(s.prefs.ui_scale);
    #[cfg(not(target_os = "macos"))]
    cx.titlebar_height(window_material::HEADER * s.prefs.ui_scale);
    cx.help_look(theme::help_look(&s.theme(cx)));
    let screen = match &s.screen {
        Screen::Home(h) => home::view(s, h, cx),
        Screen::Editor(e) => editor_view::view(s, e, cx),
    };
    let screen = window_material::window(&s.view_theme.get(), screen);
    // The same root either way: wrapping the screen only while Settings is open moved every
    // element under a new parent, so the whole screen faded out and back in behind the dialog.
    // `instant_changes`: layout, text, mounts and screen switches land at once instead of on
    // Rune's default springs and fades. Menus, dialogs and toasts opt back in.
    let mut root = el().key("root").w_full().h_full().instant_changes().child(screen);
    let update = update_toast::view(s, &s.theme(cx));
    if update.is_none() && s.git_home_error.is_none()
        && let Some(card) = web_capture::prompt(s, &s.theme(cx), cx.window_size().1)
    {
        root = root.child(card.pin(None, None, Some(20.), Some(20.)));
    }
    if let Some((message, _)) = &s.git_home_error {
        let toast = widgets::toast(&s.theme(cx), "git/error", message, widgets::Notice::Error, |s| s.git_home_error = None);
        // The top corner while the update card has the bottom one.
        let (top, bottom) = if update.is_some() { (Some(64.), None) } else { (None, Some(20.)) };
        root = root.child(el().pin(None, top, Some(20.), bottom).child(toast));
    }
    // The welcome covers the window while it is up, and fades off the file list at the end.
    if s.onboarding.is_some() {
        root = root.child(onboarding::view(s, cx));
    } else if let Some(tour) = &s.git_tour {
        root = root.child(git_tour::view(s, &s.theme(cx), tour, cx.window_size()));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(ed) = s.editor() {
        root = root.children(chat::picker::overlay(&s.theme(cx),ed,cx.window_height()));
    }
    if let Some(p) = &s.palette {
        root = root.child(palette::view(&s.theme(cx), p, &s.prefs.shortcuts));
    }
    #[cfg(not(target_arch = "wasm32"))]
    { root = root.children(pairing::view(&s.theme(cx), s, cx.window_size().1)); }
    if let Some(st) = &s.settings {
        root = root.child(settings::view(&s.theme(cx), s, st, cx.window_size()));
    }
    if let Some(e) = s.editor() && let Some(draft) = &e.shader_draft {
        root = root.child(inspector::shader::panel(&s.theme(cx), e, draft, cx.window_size()));
    }
    if let Some(picker) = &s.paint_picker {
        root = root.child(inspector::paint_picker(&s.theme(cx), picker));
    }
    if let Some(panel) = s.editor().and_then(|ed| inspector::property_editor(&s.theme(cx), ed)) {
        root = root.child(panel);
    }
    if let Some(m) = &s.menu {
        root = root.child(menu::view(&s.theme(cx), m, s, cx.window_height()));
    }
    if let Some(review) = &s.figma_import.review && review.visible() {
        root = root.child(relink::view(&s.theme(cx), review));
    }
    if let Some(dialog) = &s.figma_import.link_dialog {
        root = root.child(figma_import::link_dialog(&s.theme(cx), dialog));
    }
    if let Some(dialog) = &s.new_branch {
        root = root.child(repository::new_branch(&s.theme(cx), dialog));
    }
    if let Some(progress) = figma_import::progress_dialog(&s.theme(cx), &s.figma_import) {
        root = root.child(progress);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if s.whats_new == whats_new::Dialog::Visible {
        return root.child(whats_new::view(&s.theme(cx), cx.window_size()));
    }
    // Last, and live over dialogs: a check started in Settings answers here.
    if let Some(card) = update {
        root = root.child(card.pin(None, None, Some(20.), Some(20.)).modal_exempt(true));
    }
    root
}

/// Tab navigation precedes focused controls. A recording owns the whole window.
fn on_key_capture(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if s.whats_new == whats_new::Dialog::Visible { return whats_new::key(s, ev, tx); }
    if s.figma_import.is_importing() { return true; }
    if s.settings.is_some() {
        return settings::shortcuts::capture(s, ev, tx);
    }
    if s.onboarding.is_some() {
        return matches!(ev.key, Key::Escape | Key::Enter | Key::Left | Key::Right)
            && onboarding::on_key(s, ev, tx);
    }
    if s.git_tour.is_some() {
        return matches!(ev.key, Key::Escape | Key::Left | Key::Right) && git_tour::on_key(s, ev, tx);
    }
    if s.editor().is_some_and(|e| e.comment_picture_open()) {
        if ev.key == Key::Escape {
            comments::pictures::dismiss(s);
            return true;
        }
        return false;
    }
    if let Screen::Home(h) = &mut s.screen && h.confirm_delete.is_some() {
        if ev.key == Key::Escape {
            h.confirm_delete = None;
            return true;
        }
        return false;
    }
    if s.editor().is_some_and(|e| e.visual_review.is_some()) {
        match ev.key {
            Key::Escape => repository::dismiss(s),
            Key::Left => repository::step(s, -1),
            Key::Right => repository::step(s, 1),
            _ => return false,
        }
        return true;
    }
    if s.palette.is_some() || s.menu.is_some() || s.paint_picker.is_some() || s.new_branch.is_some() || s.kits.dialog_open() || s.figma_import.link_dialog.is_some() || s.figma_import.review.as_ref().is_some_and(relink::Dialog::visible)
        || s.editor().is_some_and(|e| e.property_editor.is_some() || e.layout_preview.is_some() || e.reset_preview.is_some() || e.asset_deletion.is_some() || e.shader_draft.is_some() || e.svg_draft.is_some() || e.frame_picker.is_some())
    {
        return false;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if chat::picker::key(s,ev,tx) { return true; }
    shortcuts::field_chord(ev) && s.prefs.shortcuts.command(ev, tx).is_some_and(|cmd| cmd.switch_tab(s, tx))
}

fn on_modifiers(s: &mut App, mods: rune::Mods, _: &mut Tx) {
    s.zoom_alt = mods.alt;
    s.with_editor(|e, _| e.drag_modifiers(mods));
}

fn with_window_input(app: rune::App<App>) -> rune::App<App> {
    app.compositor(sheet_render::glass::GlassCompositor::default())
        .on_open_url(App::open_design_link)
        .on_key_capture(on_key_capture)
        .on_key_up_capture(|s, ev, tx| {
            if s.pan_key.is_some_and(|key| shortcuts::shortcut(ev, tx).is_some_and(|k| k.physical_key() == key)) {
                s.pan_key = None;
            }
            if s.zoom_key.is_some_and(|key| shortcuts::shortcut(ev, tx).is_some_and(|k| k.physical_key() == key)) {
                s.zoom_key = None;
                s.with_editor(|e, _| e.cancel_zoom_marquee());
            }
            false
        })
        .on_modifiers(on_modifiers)
        .on_visibility(|s, visible, tx| {
            s.player.set_live_visibility(visible);
            if let Some(play) = s.editor_mut().and_then(|e| e.prototype.as_mut()) {
                play.scenes.hidden = !visible;
                if visible && play.scenes.any() { tx.wake_after(std::time::Duration::ZERO); }
            }
        })
        .on_focus(|s, focused, _| {
            s.player.refresh_visibility();
            if let Some(updates) = &mut s.updates {
                updates.set_focused(focused);
            }
            if !focused {
                s.pan_key = None;
                s.zoom_key = None;
                s.with_editor(|e, _| e.cancel_zoom_marquee());
                if let Some(st) = &mut s.settings { st.shortcuts.cancel(); }
            } else {
                s.uncommitted.stale = true;
                s.with_editor(|e, db| {
                    e.reactivated();
                    e.publish_focus(db);
                });
            }
        })
}

fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if s.whats_new == whats_new::Dialog::Visible { return whats_new::key(s, ev, tx); }
    if s.figma_import.is_importing() { return true; }
    if s.settings.is_some() {
        if settings::shortcuts::capture(s, ev, tx) { return true; }
        if ev.key == Key::Escape {
            // The language menu closes before the settings under it.
            if s.menu.take().is_none() { s.settings = None; }
            return true;
        }
        return false;
    }
    if matches!(&s.screen, Screen::Home(h) if h.confirm_delete.is_some()) {
        return false;
    }
    if s.editor().is_some_and(|e| e.visual_review.is_some() || e.comment_picture_open() || e.frame_picker.is_some()) {
        return false;
    }
    if s.new_branch.is_some() || s.kits.dialog_open() || s.figma_import.link_dialog.is_some() || s.figma_import.review.as_ref().is_some_and(relink::Dialog::visible) {
        return false;
    }
    if onboarding::on_key(s, ev, tx) || git_tour::on_key(s, ev, tx) {
        return true;
    }
    if let Some(ed) = s.editor_mut() && ed.reset_preview.is_some() {
        if ev.key == Key::Escape {
            ed.reset_preview = None;
            return true;
        }
        return false;
    }
    if let Some(ed) = s.editor_mut() && ed.asset_deletion.is_some() {
        if ev.key == Key::Escape {
            ed.asset_deletion = None;
            return true;
        }
        return false;
    }
    if let Some(ed) = s.editor_mut() && ed.layout_preview.is_some() {
        if ev.key == Key::Escape {
            ed.layout_preview = None;
            return true;
        }
        if ev.key == Key::Enter && tx.focused() != Some("layout-preview/cancel") {
            s.with_editor(|e, db| e.apply_layout_preview(db));
            return true;
        }
        return false;
    }
    if ev.key == Key::Escape && s.editor().is_some_and(|e| matches!(e.gesture, editor::Gesture::ZoomMarquee { .. })) {
        s.with_editor(|e, _| e.cancel_zoom_marquee());
        return true;
    }
    if ev.key == Key::Escape && s.editor().is_some_and(|e| e.spacing_start.is_some()) {
        s.with_editor(|e, db| e.end_spacing(db, true));
        return true;
    }
    if let Some(ed) = s.editor_mut() && ed.property_editor.is_some() {
        if ev.key == Key::Escape {
            ed.property_editor = None;
            return true;
        }
        return false;
    }
    if s.paint_picker.is_some() {
        if ev.key == Key::Escape {
            inspector::close_paint_picker(s, false);
            return true;
        }
        // Keep canvas shortcuts out of the picker. Focused controls handle their own keys.
        return false;
    }
    if s.editor().is_some_and(|e| e.shader_draft.is_some()) {
        if ev.key == Key::Escape {
            inspector::shader::cancel(s);
            return true;
        }
        return false;
    }
    if let Some(e) = s.editor_mut()
        && e.svg_draft.is_some()
    {
        // The SVG dialog is modal: Escape closes it, and canvas shortcuts stay out of its fields.
        if ev.key == Key::Escape {
            e.svg_draft = None;
            return true;
        }
        return false;
    }
    let in_field = tx.text_focused();
    if s.menu.is_some() {
        if ev.key == Key::Escape {
            s.menu = None;
            return true;
        }
        // Any other shortcut acts on the window as usual, and the menu closes.
        s.menu = None;
    }
    if s.editor().is_some_and(|e| e.nav.popover_open()) {
        // The popover's own controls take every other key.
        return ev.key == Key::Escape && frame_nav::dismiss_popover(s, tx);
    }
    let key = shortcuts::shortcut(ev, tx);
    let command = key.as_ref().and_then(|k| s.prefs.shortcuts.owner(k))
        .or_else(|| key.as_ref().filter(|k| s.prefs.shortcuts.zoom_with_alt(k)).map(|_| Command::Zoom));
    if command == Some(Command::Settings) && (!in_field && s.palette.is_none() || shortcuts::field_chord(ev)) {
        return Command::Settings.run(s, tx);
    }
    if s.palette.is_some() {
        if ev.key == Key::Escape { s.palette = None; }
        return ev.key == Key::Escape;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if s.pairing.shown() {
        if ev.key == Key::Escape { s.pairing.close(); }
        return ev.key == Key::Escape;
    }
    if s.editor().is_some_and(|e| e.live_canvas && !e.presenting()) && !in_field {
        if ev.key == Key::Escape {
            if let Some(e) = s.editor_mut() { e.leave_live_canvas(); }
            tx.blur();
            return true;
        }
        if command == Some(Command::Play) { return Command::Play.run(s, tx); }
        // A focused control owns text, Tab and activation keys. Keep workspace
        // and camera shortcuts available without sending edits to hidden layers.
        let focused = s.editor().and_then(|e| e.prototype.as_ref()).is_some_and(|p| p.focused.is_some());
        let workspace = matches!(command, Some(Command::Search | Command::Close | Command::Save | Command::New
            | Command::Home | Command::ZoomIn | Command::ZoomOut | Command::Fit | Command::ActualSize
            | Command::ZoomSelection | Command::ToggleUi | Command::ToggleLayers | Command::ToggleInspector
            | Command::NextFrame | Command::PrevFrame | Command::NextTab | Command::PreviousTab))
            || command.is_some_and(|c| Command::TABS.contains(&c));
        let tool = !focused && matches!(command, Some(Command::Select | Command::Hand | Command::Rectangle
            | Command::Text | Command::Pen | Command::Comment | Command::Frame | Command::Pan | Command::Zoom));
        if !tool && !(workspace && (!focused || shortcuts::field_chord(ev))) {
            if tx.focused().is_some() { return false; }
            return s.editor_mut().is_some_and(|e| e.prototype_key(ev, tx));
        }
    }
    if s.editor().is_some_and(|e| e.presenting()) {
        if ev.key != Key::Escape && tx.focused().is_some_and(|key| key.starts_with("prototype/")) {
            return false;
        }
        if command == Some(Command::Play) { return Command::Play.run(s, tx); }
        return s.editor_mut().is_some_and(|e| e.prototype_key(ev, tx));
    }
    if ev.key == Key::Enter && (ev.mods.cmd || ev.mods.ctrl)
        && tx.focused().is_some_and(|k| matches!(k, "comment-draft" | "comment-pin-draft"))
    {
        s.with_editor(|e, db| e.add_comment(db));
        return true;
    }
    if ev.key == Key::Escape
        && let Some(e) = s.editor_mut()
        && (e.tool == editor::Tool::Comment || (e.comment_ui.pending.is_some()
            && (!cfg!(target_os = "macos") || (e.right_open && e.right == editor::RightTab::Comments))))
    {
        e.comment_ui.clear_draft();
        e.comment_draft = rune::TextEdit::new("");
        e.tool = editor::Tool::Select;
        return true;
    }
    if ev.key == Key::Escape && let Some(e) = s.editor_mut() {
        if e.layer_find.take().is_some() {
            e.prefer_layers = false;
            return true;
        }
        if !in_field && !e.pen.is_empty() {
            return Command::FinishPen.run(s, tx);
        }
        if e.canvas_text.take().is_some() { return true; }
        e.name_edit = None;
        if e.size_rule_edit.take().is_some() || e.component_edit.take().is_some() || e.prop_edit.take().is_some() || e.page_edit.take().is_some()
            || e.var_edit.take().is_some() || e.var_search.take().is_some() {
            return true;
        }
        if !matches!(e.tool, editor::Tool::Select | editor::Tool::Hand) {
            e.tool = editor::Tool::Select;
            return true;
        }
        if !in_field && e.nav.previewing() {
            e.nav.dismiss();
            return true;
        }
    }
    let Some(cmd) = command else {
        // Releasing ⌘W from Close Tab must not turn it into Close Window on macOS.
        return cfg!(target_os = "macos") && s.editor().is_some() && ev.key == Key::Command('w')
            && tx.key_fallback() == Some(rune::KeyFallback::Close);
    };
    if in_field && !(shortcuts::field_chord(ev) && (matches!(cmd, Command::Search | Command::Save | Command::Close)
        || (tx.focused() == Some("canvas-text") && cmd.text().is_some()))) {
        return false;
    }
    if cmd == Command::Pan && s.editor().is_some() {
        s.pan_key = key.map(|k| k.physical_key());
        return true;
    }
    if cmd == Command::Zoom && s.editor().is_some() {
        s.zoom_key = key.map(|k| k.physical_key());
        return true;
    }
    cmd.run(s, tx)
}

/// Headless scenes (`--snap out.png --scene editor`): the editor on a design picked by
/// `SHEET_SCENE_DESIGN` (a name or id), else the most recently edited one.
#[cfg(not(target_arch = "wasm32"))]
fn scene_editor(s: &mut App) {
    let Screen::Home(h) = &s.screen else { return };
    let want = std::env::var("SHEET_SCENE_DESIGN").ok();
    let pick = h
        .designs
        .iter()
        .find(|d| want.as_deref().is_some_and(|w| d.id == w || d.name == w))
        .or_else(|| {
            let db = s.db.as_ref().ok()?;
            h.designs.iter().find(|d| db.current_design(&d.id).is_ok_and(|(_, doc)| !doc.nodes.is_empty()))
        })
        .map(|d| d.id.clone());
    if let Some(id) = pick {
        s.open(&id);
    }
}

/// The editor with its first top-level frame selected, so the inspector shows.
#[cfg(not(target_arch = "wasm32"))]
fn scene_inspector(s: &mut App) {
    scene_editor(s);
    if let Some(e) = s.editor_mut() {
        let first = e.doc.visible_roots(&e.page.clone()).into_iter().find(|id| e.doc.element(id).is_some());
        e.select(first);
    }
}

/// The first top-level frame made into a component and selected: the component colour in
/// the layers, on the canvas and in the Components panel. Writes to the database, so run it
/// on a copy (`SHEET_DATA_DIR`).
#[cfg(not(target_arch = "wasm32"))]
fn scene_component(s: &mut App) {
    scene_inspector(s);
    s.with_editor(|e, db| {
        e.left_open = true;
        e.define_component(db);
    });
}

/// The left Icons tab on its SVG filter (one SVG icon made), and nothing
/// selected so the Design tab shows Variables (folded) and the Page colour row. Writes to
/// the database, so run it on a copy (`SHEET_DATA_DIR`).
#[cfg(not(target_arch = "wasm32"))]
fn scene_panels(s: &mut App) {
    scene_editor(s);
    s.with_editor(|e, db| {
        e.insert_svg(db, "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\"><path d=\"M12 3l9 18H3z\"/></svg>", "Delta");
    });
    if let Some(e) = s.editor_mut() {
        e.select(None);
        e.left_open = true;
        e.left = editor::LeftTab::Icons;
        e.icon_filter = editor::IconFilter::Svg;
        e.right = editor::RightTab::Design;
        e.right_open = true;
        #[cfg(target_os = "macos")]
        { e.page_inspector = true; }
        e.variables_open = false;
    }
}

/// The left Icons tab on Phosphor's duotone icons, with one placed and selected. Writes to
/// the database, so run it on a copy (`SHEET_DATA_DIR`).
#[cfg(not(target_arch = "wasm32"))]
fn scene_icons(s: &mut App) {
    scene_editor(s);
    if s.editor().is_none() {
        s.create();
    }
    if let Some(e) = s.editor_mut() {
        e.icon_variant = sheet_icons::Variant::Duotone;
    }
    s.with_editor(|e, db| e.insert_icon(db, sheet_icons::Library::Phosphor, "Heart"));
    if let Some(e) = s.editor_mut() {
        e.left_open = true;
        e.left = editor::LeftTab::Icons;
        e.icon_filter = editor::IconFilter::Library(sheet_icons::Library::Phosphor);
        e.right = editor::RightTab::Design;
        e.right_open = true;
    }
}

/// The "New icon from SVG" dialog over the editor, with markup in it.
#[cfg(not(target_arch = "wasm32"))]
fn scene_svg(s: &mut App) {
    scene_editor(s);
    let code = "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\">\n  <!-- A sun -->\n  <circle cx=\"12\" cy=\"12\" r=\"4\" />\n  <path d=\"M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4\" />\n  <path d=\"M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4\" />\n</svg>";
    if let Some(e) = s.editor_mut() {
        e.svg_draft = Some(editor::SvgDraft { name: rune::TextEdit::new("sun"), code: rune::TextEdit::new(code) });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_svg_dark(s: &mut App) {
    scene_svg(s);
    s.theme_choice = ThemeChoice::Dark;
}

/// Every layer unfolded with a nested parent selected: the tree's guides and selection band.
#[cfg(not(target_arch = "wasm32"))]
fn scene_layers(s: &mut App) {
    scene_editor(s);
    if let Some(e) = s.editor_mut() {
        e.left_open = true;
        e.collapsed.clear();
        e.refresh_rows();
        let pick = e.rows.iter().find(|(id, depth)| *depth == 2 && e.index.children(id).len() > 1).map(|(id, _)| id.clone());
        e.select(pick);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_history(s: &mut App) {
    scene_editor(s);
    s.prefs.always_show_title_bar = true;
    s.with_editor(|e, db| {
        e.left_open = true;
        e.right_open = true;
        e.set_right(db, editor::RightTab::History);
    });
    // A snapshot does not wait for background reads.
    let end = rune::time::Instant::now() + std::time::Duration::from_secs(5);
    while s.editor().is_some_and(|e| e.files.is_some() && e.git.read.is_none()) && rune::time::Instant::now() < end {
        repository::poll(s, &mut Tx::default());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_history_menu(s: &mut App) {
    scene_history(s);
    #[cfg(target_os = "macos")]
    breadcrumb::pick_design(s, false, false);
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_layers_light(s: &mut App) {
    scene_layers(s);
    s.theme_choice = ThemeChoice::Light;
}

/// The inspector's Motion and CSS sections for what an agent writes: a button with class
/// motion rules, pasted and selected. Writes to the database, so run it on a copy
/// (`SHEET_DATA_DIR`), with a tall `--size`.
#[cfg(not(target_arch = "wasm32"))]
fn scene_motion(s: &mut App) {
    scene_inspector(s);
    let html = r#"<style>@keyframes pulse{50%{opacity:.5}}.try{transition:transform 300ms ease-out;animation:pulse 2s ease-in-out infinite;padding:8px 16px;border-radius:8px;background:#3b82f6;color:#fff}.try:hover{transform:scale(1.05)}</style><button class="try">Try it</button>"#;
    s.with_editor(|e, db| {
        e.select(None);
        e.paste_html(db, html);
        e.css_open = true;
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_layers_dark(s: &mut App) {
    scene_layers(s);
    s.theme_choice = ThemeChoice::Dark;
}

/// The editor with a text layer selected: the inspector's type controls.
#[cfg(not(target_arch = "wasm32"))]
fn scene_inspector_text(s: &mut App) {
    scene_editor(s);
    if let Some(e) = s.editor_mut() {
        let text = e.doc.nodes.keys().find(|id| e.doc.element(id).is_some() && e.text_target(id).is_some()).cloned();
        e.select(text);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_settings(s: &mut App) {
    s.open_settings();
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_palette(s: &mut App) {
    scene_editor(s);
    let designs = match &s.db {
        Ok(db) => db.design_heads(sheet_db::Listing::Active).unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let projects = s.db.as_ref().ok().and_then(|db| db.project_names().ok()).unwrap_or_default();
    s.palette = Some(palette::Palette { query: rune::TextEdit::new(""), at: 0, designs, projects });
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_dark(s: &mut App) {
    s.theme_choice = ThemeChoice::Dark;
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_settings_dark(s: &mut App) {
    s.theme_choice = ThemeChoice::Dark;
    s.open_settings();
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_home_light(s: &mut App) {
    s.theme_choice = ThemeChoice::Light;
}

/// Keep the original snapshot name for the opening screen.
#[cfg(not(target_arch = "wasm32"))]
fn scene_welcome_intro(s: &mut App) {
    scene_welcome(s);
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_welcome(s: &mut App) {
    s.onboarding = Some(onboarding::Onboarding::new(s.agent_endpoint()).at(onboarding::Page::Tour));
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_welcome_setup(s: &mut App) {
    s.onboarding = Some(onboarding::Onboarding::new(s.agent_endpoint()).at(onboarding::Page::Setup));
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_welcome_ready(s: &mut App) {
    s.onboarding = Some(onboarding::Onboarding::new(s.agent_endpoint()).at(onboarding::Page::Agents));
}

/// The version control tour; each step after its change, as people leave it.
#[cfg(not(target_arch = "wasm32"))]
fn scene_git_tour(s: &mut App, step: git_tour::Step, choice: ThemeChoice) {
    s.theme_choice = choice;
    s.git_tour = Some(git_tour::Tour::at(step, true));
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_palette_dark(s: &mut App) {
    scene_palette(s);
    s.theme_choice = ThemeChoice::Dark;
}

/// The update card at each step, over Home; the last two sit over Settings and in dark.
#[cfg(not(target_arch = "wasm32"))]
fn scene_update(s: &mut App, phase: update_toast::Phase) {
    s.theme_choice = ThemeChoice::Light;
    s.update_toast = update_toast::UpdateToast::pin(phase);
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_checking(s: &mut App) {
    scene_update(s, update_toast::Phase::Checking);
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_offer(s: &mut App) {
    scene_update(s, update_toast::Phase::Offer { version: "1.1.0".into(), page: None });
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_progress(s: &mut App) {
    let work = update_toast::Work::Downloading { done: 26_400_000, total: 41_800_000 };
    scene_update(s, update_toast::Phase::Working { version: "1.1.0".into(), work });
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_ready(s: &mut App) {
    scene_update(s, update_toast::Phase::Ready { version: "1.1.0".into() });
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_current(s: &mut App) {
    scene_update(s, update_toast::Phase::Current);
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_failed(s: &mut App) {
    let detail = "Check your connection and try again, or download it yourself.".into();
    scene_update(s, update_toast::Phase::Failed { title: "Couldn’t download the update", detail });
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_settings(s: &mut App) {
    scene_update_offer(s);
    scene_about(s);
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_about(s: &mut App) {
    s.open_settings();
    if let Some(st) = &mut s.settings { st.section = settings::Section::Updates; }
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_offer_dark(s: &mut App) {
    scene_update_offer(s);
    s.theme_choice = ThemeChoice::Dark;
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_update_progress_dark(s: &mut App) {
    scene_update_progress(s);
    s.theme_choice = ThemeChoice::Dark;
}

/// A long error toast over the inspector in light, with a deep layer selected so the
/// Variables panel lists what it uses; `toast-dark` is the same in dark.
#[cfg(not(target_arch = "wasm32"))]
fn scene_toast(s: &mut App) {
    s.theme_choice = ThemeChoice::Light;
    scene_inspector(s);
    if let Some(e) = s.editor_mut() {
        // The deepest layer that uses a variable, so the panel shows its scoped list.
        let pick = e.styled.nodes.iter().rev().find(|n| !n.uses.is_empty()).and_then(|n| n.node_id().map(str::to_owned));
        if let Some(id) = pick {
            e.select(Some(id.clone()));
            e.expand_to(&id);
        }
        e.status = Some("An instance cannot go inside another instance's content. Edit that component's template instead. Nothing was changed.".into());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_toast_dark(s: &mut App) {
    scene_toast(s);
    s.theme_choice = ThemeChoice::Dark;
}

#[cfg(not(target_arch = "wasm32"))]
pub fn main() {
    // `sheet mcp [--stdio]` is the standalone MCP server from this same binary, so a release
    // ships one copy of the engine; nothing of the window starts.
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("mcp") => std::process::exit(sheet_server::cli_main(args)),
        Some("git") => std::process::exit(sheet_server::git::run(args)),
        Some("project") => std::process::exit(sheet_server::projects::run(args)),
        _ => {}
    }
    #[cfg(windows)]
    crash::install();
    updates::init();
    onboarding::register_fonts();
    // Allo Variable and Geist Mono (the interface's type, `theme::ty`) ship with the renderer; load
    // them before the first screen, not with the first design, or Home draws in the fallback.
    sheet_render::fonts::register();

    // On small desktops a 1440 × 900 window can put the caption buttons offscreen.
    let maximize = cfg!(any(target_os = "linux", target_os = "windows")) && !rune::is_headless();
    let size = if maximize { (1120., 660.) } else { (1440., 900.) };
    let spec = AppSpec::<App> {
        scenes: &[
            ("whats-new", |s| { s.theme_choice = ThemeChoice::Light; s.whats_new = whats_new::Dialog::Visible; }),
            ("whats-new-dark", |s| { s.theme_choice = ThemeChoice::Dark; s.whats_new = whats_new::Dialog::Visible; }),
            ("web-capture", |s| s.web_capture_prompt_enabled = true), ("about", scene_about), ("editor", scene_editor), ("inspector", scene_inspector), ("inspector-text", scene_inspector_text), ("layers", scene_layers), ("history", scene_history), ("history-menu", scene_history_menu), ("layers-light", scene_layers_light),("layers-dark", scene_layers_dark), ("motion", scene_motion),("component", scene_component), ("panels", scene_panels), ("icons", scene_icons), ("kits", |s| kits::scene(s, false)), ("kits-dark", |s| kits::scene(s, true)), ("kits-add", kits::scene_add), ("toast", scene_toast), ("toast-dark", scene_toast_dark), ("update-checking", scene_update_checking), ("update-offer", scene_update_offer), ("update-progress", scene_update_progress), ("update-ready", scene_update_ready), ("update-current", scene_update_current), ("update-failed", scene_update_failed), ("update-settings", scene_update_settings), ("update-offer-dark", scene_update_offer_dark), ("update-progress-dark", scene_update_progress_dark), ("dark", scene_dark), ("settings", scene_settings), ("palette", scene_palette), ("pair", pairing::scene), ("palette-dark", scene_palette_dark), ("home-light", scene_home_light), ("visibility", home::scene_visibility), ("frames", |s| frame_nav::scenes::frames(s, false)), ("frames-dark", |s| frame_nav::scenes::frames(s, true)), ("frame-grid", |s| frame_nav::scenes::frame_grid(s, false)), ("frame-grid-dark", |s| frame_nav::scenes::frame_grid(s, true)), ("pages", |s| frame_nav::scenes::pages(s, false)), ("pages-dark", |s| frame_nav::scenes::pages(s, true)), ("project-menu", |s| breadcrumb::pick_project(s, breadcrumb::PROJECT)), ("welcome", scene_welcome), ("welcome-setup", scene_welcome_setup), ("welcome-ready", scene_welcome_ready), ("welcome-intro", scene_welcome_intro), ("git-tour", |s| scene_git_tour(s, git_tour::Step::Intro, ThemeChoice::Light)), ("git-tour-project", |s| scene_git_tour(s, git_tour::Step::Project, ThemeChoice::Light)), ("git-tour-branch", |s| scene_git_tour(s, git_tour::Step::Branch, ThemeChoice::Dark)), ("git-tour-commit", |s| scene_git_tour(s, git_tour::Step::Commit, ThemeChoice::Light)), ("git-tour-history", |s| scene_git_tour(s, git_tour::Step::History, ThemeChoice::Dark)), ("settings-dark", scene_settings_dark), ("svg", scene_svg), ("svg-dark", scene_svg_dark)],
        min_size: Some((960.0, 620.0)),
        on_key: Some(on_key),
        poll: Some(poll),
        ..AppSpec::without_init(sheet_server::APP_NAME, size, view)
    };
    // The view draws the titlebar (traffic lights over it on macOS); panels sit on the
    // window's vibrancy there, Mica on Windows 11, compositor blur on Wayland. macOS draws its
    // materials only in a transparent window.
    let startup = Startup::new(sheet_db::default_path());
    let prefs = &startup.prefs;
    if !rune::is_headless() && let Err(error) = prefs.app_icon.apply() {
        eprintln!("Could not load the {} app icon: {error}", prefs.app_icon.name());
    }
    let options = rune::WindowOptions::default().transparent(cfg!(target_os = "macos")).blur_policy(rune::BlurPolicy::Auto);
    let titlebar = rune::Titlebar::new(48.);
    #[cfg(target_os = "macos")]
    let titlebar = titlebar.traffic_lights(18., 17.);
    #[cfg(target_os = "linux")]
    let titlebar = titlebar.own_frame(true);
    prefs.language.apply();
    let app = with_window_input(rune::App::new(spec))
        .window_options(options)
        // Lets a Retina window on Apple Silicon repaint only what changed instead of every pixel.
        .retain_large_damage(true)
        .maximized(maximize)
        .unfocused_fps(30.0)
        .color_scheme(prefs.theme.scheme())
        .titlebar(titlebar)
        .window_backdrop(prefs.window_backdrop())
        .on_quit(save_cameras_on_quit)
        // The window's vibrancy and the titlebar capsules.
        .max_native_materials(12);
    #[cfg(target_os = "linux")]
    let app = app.app_id(if cfg!(debug_assertions) { "design.sheet.dev" } else { "design.sheet" });
    #[cfg(target_os = "macos")]
    let app = menu::install_file_menu(app);
    #[cfg(target_os = "macos")]
    let app = window_haptics::install(app);
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let app = {
        let handle = app.handle();
        app.on_window(move |window| {
            let window = window.clone();
            handle.update_if(move |state, _| {
                state.window = Some(window);
                false
            });
        })
    };
    let handle = app.handle();
    let app = app.init_send(move || startup.open(), move |opened| {
        let images = App::images(&opened.0.path);
        let mut state = App::from_startup(opened, rune::is_headless(), images);
        if !state.headless {
            state.updates = updates::Updates::start(state.prefs.automatic_updates, handle.clone());
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                if let Ok(db) = &state.db && store_watch::supported(db) {
                    let store = handle.clone();
                    match store_watch::StoreWatch::start(db, move || store.wake()) {
                        Ok(watch) => state.store_watch = Some(watch),
                        Err(error) => eprintln!("Sheet could not watch the database ({error}); checking periodically instead."),
                    }
                }
            }
            #[cfg(target_os = "macos")]
            {
                let bar = handle.clone();
                state.refresh_menu_bar = Some(std::sync::Arc::new(move || {
                    if let Err(error) = bar.set_menu(menu::menu_bar()) {
                        eprintln!("Sheet could not translate the menu bar ({error:?}).");
                    }
                }));
            }
            state.check_release_at_launch();
            pairing::Pairing::resume(&mut state);
            let window = handle.clone();
            state.player.observe_window(move || window.is_visible() && window.is_minimized() != Some(true));
            let activity = handle.clone();
            state.presence.on_change(move || activity.wake());
            let layout = handle.clone();
            state.external_edits.on_ready(move || layout.wake());
            let saves = handle.clone();
            state.save_wake = Some(std::sync::Arc::new(move || saves.wake()));
            if let Screen::Home(home) = &mut state.screen {
                let thumbnails = handle.clone();
                home.on_previews_ready(move || thumbnails.wake());
            }
        }
        if let Ok(db) = &state.db {
            let edits = handle.clone();
            db.on_edit(move || edits.wake());
        }
        state.images.on_ready(move || handle.wake());
        state
    });
    #[cfg(windows)]
    if let Err(error) = app.try_run() {
        eprintln!("{error}");
        crash::report(&error);
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    app.run();
}

/// Remembers where each open design's camera was, so the next launch reopens there.
fn save_cameras_on_quit(app: &mut App, _: &mut Tx) {
    #[cfg(not(target_arch = "wasm32"))]
    { app.pairing = Default::default(); }
    // A quit nobody asked for is easier to trace with its
    // reason and what was on screen in the log.
    let playing = app.editor().is_some_and(|e| e.prototype.is_some());
    eprintln!("sheet: quitting ({:?}){}", rune::quit_reason(), if playing { " while playing a prototype" } else { "" });
    #[cfg(not(target_arch = "wasm32"))]
    let updating = app.updates.as_mut().is_some_and(|updates| {
        let installing = updates.service.quitting();
        updates.service.finish_quit();
        installing
    });
    save_on_quit(app);
    #[cfg(not(target_arch = "wasm32"))]
    background::leave_running(app, updating);
}

fn save_on_quit(app: &mut App) {
    let App { db, screen, background, .. } = app;
    let Ok(db) = db else { return };
    let shown = match screen { Screen::Editor(ed) => Some(ed), Screen::Home(_) => None };
    for ed in shown.into_iter().chain(background.iter_mut()) {
        #[cfg(not(target_arch = "wasm32"))]
        ed.chat.release(db);
        // An input method may still be composing. Keep what it shows, as a field losing its window does.
        if let Some(ct) = &mut ed.canvas_text && ct.edit.finish_composition() { ct.update_runs(); }
        ed.commit_canvas_text(db);
        if ed.canvas_text.is_some() {
            eprintln!("sheet: could not save the text being typed in “{}” on quit ({}).", ed.design.name, ed.status.as_deref().unwrap_or("the design did not accept it"));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if db.retry_chat_cleanup(true) { eprintln!("Sheet could not release all chat selections on quit."); }
    if let Err(e) = db.clear_editor_focus() {
        eprintln!("sheet: could not clear editor selection on quit ({e}). It will expire automatically.");
    }
    if let Screen::Editor(ed) = screen {
        ed.save_cameras(db);
    }
    for ed in background.iter_mut() {
        ed.save_cameras(db);
    }
    if let Screen::Editor(ed) = screen {
        ed.finish_saves(db);
    }
    for ed in background.iter_mut() {
        ed.finish_saves(db);
    }
    if let Err(e) = db.sync_projects(sheet_db::repository::projects::Scope::Edits) {
        eprintln!("sheet: could not write project files on quit ({e}). They sync at the next launch.");
    }
}

#[cfg(test)]
#[test]
fn navigation_preserves_work_even_when_the_tab_looks_empty() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let first = app.editor().expect("new").design.id.clone();
    app.with_editor(|e, db| {
        e.add_frame(db, 240.0, 180.0, "Ticket");
        e.undo(db);
        assert!(e.doc.nodes.is_empty());
    });
    app.go_home();
    let db = app.db.as_ref().expect("db");
    assert!(db.get(&first).expect("kept design").summary.archived_at.is_none());

    app.create();
    let background = app.editor().expect("new").design.id.clone();
    let db = app.db.as_ref().expect("db");
    let tx = sheet_model::Transaction::new("Agent", vec![sheet_model::Operation::PageSetName { name: Some("Poster".into()) }]);
    db.apply(&background, 0, &tx, "agent").expect("external write");
    app.close_tab(&background);
    app.go_home();
    let db = app.db.as_ref().expect("db");
    assert_eq!(db.get(&background).expect("agent work").document.metadata.page_one_name.as_deref(), Some("Poster"));

    app.create();
    let scratch = app.editor().expect("new").design.id.clone();
    app.go_home();
    assert!(app.db.as_ref().expect("db").get(&scratch).expect("recoverable").summary.archived_at.is_some());
}

#[cfg(test)]
#[test]
fn closing_a_tab_releases_snapshots_and_the_last_one_retires_image_loads() {
    let mut app = App::init_at(":memory:".into(), true);
    let db = app.db.as_ref().expect("db");
    let a = db.create("One").expect("one").id;
    let b = db.create("Two").expect("two").id;
    app.open(&a);
    app.open(&b);
    let held_by_reader = app.db.as_ref().expect("db").snapshot_at(&a, 0).expect("shared");
    app.images.get("asset:absent");
    assert!(!app.images.is_empty());
    app.close_tab(&a);
    assert!(app.db.as_ref().expect("db").snapshot_at(&a, 0).is_none());
    assert_eq!(held_by_reader.name, "One");
    assert!(!app.images.is_empty(), "keep the active tab's images");
    app.close_tab(&b);
    assert!(app.images.is_empty());
    assert!(app.db.as_ref().expect("db").snapshot_at(&b, 0).is_none());
    app.open(&a);
    assert_eq!(app.editor().expect("reopen").design.id, a);
}

#[cfg(test)]
#[test]
fn prototype_play_uses_live_css_and_restores_the_authored_document() {
    use sheet_model::interactions::{Action, Interaction, Trigger};
    use sheet_model::{Operation, Transaction};

    let mut app = App::init_at(":memory:".into(), true);
    let design = app.db.as_ref().expect("test database").create("Play test").expect("test design").id;
    app.open(&design);
    let mut frame = String::new();
    let mut button = String::new();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 400.0, 300.0, "Screen");
        frame = ed.selected.clone().expect("selected frame");
        assert!(ed.paste_html(db, "<style>.test:hover{opacity:.6}.test:focus-visible{background:#f00}</style><button class='test'>Continue</button>"));
        button = ed.index.children(&frame)[0].clone();
        ed.transact(db, Transaction::new("Wire button", vec![Operation::InteractionSet {
            id: button.clone(),
            interactions: vec![Interaction {
                id: "pressed".into(),
                trigger: Trigger::Click,
                action: Action::SetAttribute { target: button.clone(), name: "aria-pressed".into(), value: Some("true".into()) },
            }],
        }]));
        ed.select(Some(frame.clone()));
    });
    let saved = app.editor().expect("editor").doc.clone();
    let revision = app.editor().expect("editor").revision();
    let mut rt = rune::Runtime::new(app, view, (1100.0, 760.0), rune::Env::default());
    rt.frame(0.0);
    assert!(rt.find("canvas/maximize").is_some(), "the selected frame has a maximize control");
    rt.update(|app, tx| assert!(on_key(app, &KeyEvent { key: Key::Enter, mods: rune::Mods { cmd: true, ..Default::default() } }, tx)));
    rt.frame(0.016);
    rt.update(|app, tx| {
        let ed = app.editor_mut().expect("editor");
        let [x, y, w, h] = ed.displayed_rect(&button).expect("button bounds");
        ed.prototype_hover(Some([x + w / 2.0, y + h / 2.0]), tx);
        let play = ed.prototype.as_ref().expect("playing");
        assert_eq!(play.current, frame);
        let (_, styled, _) = play.render.as_ref().expect("live paint");
        assert!((styled.nodes[styled.by_id[&button]].style.opacity - 0.6).abs() < 0.01);
    });
    for key in [Key::Tab, Key::Enter] {
        rt.update(|app, tx| assert!(on_key(app, &KeyEvent { key, mods: Default::default() }, tx)));
    }
    let ed = rt.state.editor().expect("editor");
    let (live, styled, _) = ed.prototype.as_ref().and_then(|play| play.render.as_ref()).expect("live paint");
    assert_eq!(live.element(&button).expect("button").attributes["aria-pressed"], "true");
    assert_eq!(styled.nodes[styled.by_id[&button]].style.background_color.to_hex(), "#ff0000");
    rt.update(|app, tx| assert!(on_key(app, &KeyEvent { key: Key::Escape, mods: Default::default() }, tx)));
    let ed = rt.state.editor().expect("editor");
    assert!(ed.prototype.is_none());
    assert_eq!(ed.revision(), revision);
    assert_eq!(ed.doc, saved);
}
