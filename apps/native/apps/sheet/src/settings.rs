//! Settings: appearance, agents, shortcuts and updates, kept in `settings.json` beside the
//! database so they survive restarts.

mod appearance;
mod agents;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rune::{El, ScrollSpec, col, el, row};
use serde_json::{Value, json};
use sheet_setup::Configuration;

use crate::app_icon::AppIcon;
use crate::icons::{agent_logo_color, color, icon};
use crate::theme::{Accent, Theme, mo, ty};
use crate::widgets::{Felt, icon_button, label, primary, secondary, settings_modal};
use crate::{App, ThemeChoice};

pub const RELEASES_API: &str = "https://api.github.com/repos/DeepanshuMishraa/sheet/releases/latest";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Agents,
    Shortcuts,
    Updates,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate { latest: String },
    Available { latest: String, url: String },
    Failed(String),
}

type AgentConfigs = [Configuration; sheet_setup::Agent::ALL.len()];

pub(crate) fn mcp_url(server: &Result<std::net::SocketAddr, String>) -> Option<String> {
    server.as_ref().ok().map(|addr| format!("http://{addr}/mcp"))
}

pub struct Settings {
    pub section: Section,
    #[cfg(debug_assertions)]
    extension_setup: Option<String>,
    /// One line per agent or skill folder after the last action.
    pub messages: Vec<String>,
    pub update: Arc<Mutex<UpdateState>>,
    /// Whether each of `Agent::ALL` points at Sheet, read from their config files on a thread
    /// when Settings opens (some are large); `None` until that answers.
    agent_check: Arc<Mutex<Option<agents::Report>>>,
    clients: std::collections::HashSet<sheet_server::AgentKind>,
    skill_changes: Vec<PathBuf>,
    /// The interface size while its slider is held; it applies (and saves) on release, so the
    /// window does not rescale under the pointer mid-drag.
    pub scale_draft: Option<f32>,
    /// What the threads had answered when the window last drew, so a poll redraws only when
    /// an answer arrives rather than on every tick while one is pending.
    seen: (Option<agents::Report>, UpdateState),
}

impl Settings {
    pub fn open(url: Option<String>) -> Settings {
        Settings {
            #[cfg(debug_assertions)]
            extension_setup: None,
            section: Section::Appearance,
            messages: Vec::new(),
            update: Arc::new(Mutex::new(UpdateState::Idle)),
            agent_check: agents::scan(url, None),
            clients: Default::default(),
            skill_changes: Vec::new(),
            scale_draft: None,
            seen: (None, UpdateState::Idle),
        }
    }

    /// Whether a thread is still working (the agent check or an update check).
    pub fn busy(&self) -> bool {
        self.agent_check.lock().is_ok_and(|c| c.is_none()) || self.update.lock().is_ok_and(|u| *u == UpdateState::Checking)
    }

    /// Whether a thread answered since the last call: the only time Settings needs a redraw.
    pub fn arrived(&mut self, presence: &sheet_server::Presence, now: i64) -> bool {
        let result = (self.agent_check.lock().ok().and_then(|c| *c), self.update.lock().map(|u| u.clone()).unwrap_or(UpdateState::Idle));
        let mut changed = result != self.seen;
        self.seen = result;
        if self.section == Section::Agents {
            let clients = presence.connected_clients(now);
            changed |= clients != self.clients;
            self.clients = clients;
        }
        changed
    }
}

/// What Settings stores.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prefs {
    pub theme: ThemeChoice,
    pub accent: Accent,
    pub app_icon: AppIcon,
    pub automatic_updates: bool,
    /// Windows and Linux window effects. Mac follows Reduce Transparency.
    pub vibrancy: bool,
    /// Retained separately so turning vibrancy off preserves the glass preference.
    pub liquid_glass: bool,
    /// Keep the macOS title bar visible when the pointer leaves the editor's corner.
    pub always_show_title_bar: bool,
    /// Every design's uploads show in each design's Assets tab; off keeps them per design.
    pub global_assets: bool,
    /// The editor's Components panel height, as last dragged.
    pub components_h: f32,
    /// Preferred sidebar widths. A narrow window can show them smaller without saving over them.
    pub layers_w: f32,
    pub inspector_w: f32,
    /// Whether the welcome overlay has been seen (or skipped), so it shows once.
    pub onboarded: bool,
    /// The interface size, as a page zoom: 1 is 100%, within [`UI_SCALE`].
    pub ui_scale: f32,
}

/// The interface sizes Settings offers, smallest to largest; 1 is the default.
pub const UI_SCALE: (f32, f32) = (0.8, 1.5);

/// `k` as an interface size: finite, within [`UI_SCALE`], on a 5% step.
pub fn ui_scale(k: f32) -> f32 {
    if !k.is_finite() {
        return 1.0;
    }
    ((k.clamp(UI_SCALE.0, UI_SCALE.1) * 20.0).round() / 20.0).clamp(UI_SCALE.0, UI_SCALE.1)
}

/// Whether Settings shows the Liquid Glass switch. Off while the glass is unfinished: the
/// stored pref is kept but ignored.
pub const LIQUID_GLASS_SETTING: bool = false;

impl Prefs {
    /// Whether chrome draws liquid glass: the stored pref, while its switch is shown.
    pub fn glass(&self) -> bool {
        LIQUID_GLASS_SETTING && self.liquid_glass
    }

    /// macOS uses per-view materials in a transparent window.
    pub fn window_backdrop(&self) -> rune::WindowBackdrop {
        if self.vibrancy && cfg!(target_os = "windows") {
            rune::WindowBackdrop::Mica
        } else if self.vibrancy && cfg!(target_os = "linux") {
            rune::WindowBackdrop::Blur
        } else {
            rune::WindowBackdrop::None
        }
    }
}

/// The Components panel's height before anyone drags it.
pub const COMPONENTS_H: f32 = 160.0;
pub const LAYERS_W: f32 = 260.0;
pub const INSPECTOR_W: f32 = 288.0;

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: ThemeChoice::System, accent: Accent::Mono, app_icon: AppIcon::default(), automatic_updates: true, vibrancy: true,
            liquid_glass: true, always_show_title_bar: true, global_assets: false, components_h: COMPONENTS_H, layers_w: LAYERS_W,
            inspector_w: INSPECTOR_W, onboarded: false, ui_scale: 1.0,
        }
    }
}

pub fn prefs_path() -> PathBuf {
    sheet_db::default_path().with_file_name("settings.json")
}

impl Prefs {
    pub fn load_at(path: &std::path::Path) -> Prefs {
        let Ok(text) = std::fs::read_to_string(path) else { return Prefs::default() };
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let dimension = |key: &str, default| {
            v[key].as_f64().map(|x| x as f32).filter(|x| x.is_finite() && *x > 0.0).unwrap_or(default)
        };
        Prefs {
            theme: match v["theme"].as_str() {
                Some("light") => ThemeChoice::Light,
                Some("dark") => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            },
            accent: v["accent"].as_str().and_then(Accent::parse).unwrap_or_default(),
            app_icon: v["appIcon"].as_str().and_then(AppIcon::parse).unwrap_or_default(),
            automatic_updates: v["automaticUpdates"].as_bool().unwrap_or(true),
            vibrancy: v["vibrancy"].as_bool().unwrap_or(true),
            liquid_glass: v["liquidGlass"].as_bool().unwrap_or(true),
            always_show_title_bar: v["alwaysShowTitleBar"].as_bool().unwrap_or(true),
            global_assets: v["globalAssets"].as_bool().unwrap_or(false),
            components_h: dimension("componentsHeight", COMPONENTS_H),
            layers_w: dimension("layersWidth", LAYERS_W),
            inspector_w: dimension("inspectorWidth", INSPECTOR_W),
            onboarded: v["onboarded"].as_bool().unwrap_or(false),
            ui_scale: v["uiScale"].as_f64().map_or(1.0, |k| ui_scale(k as f32)),
        }
    }

    /// Saves; a failure is returned for the status line, and the choice still applies now.
    pub fn save_at(&self, path: &std::path::Path) -> Result<(), String> {
        let theme = match self.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        };
        let text = serde_json::to_string_pretty(&json!({
            "theme": theme, "accent": self.accent.id(), "appIcon": self.app_icon.id(), "automaticUpdates": self.automatic_updates,
            "vibrancy": self.vibrancy, "liquidGlass": self.liquid_glass, "globalAssets": self.global_assets,
            "alwaysShowTitleBar": self.always_show_title_bar,
            "componentsHeight": self.components_h.round(), "layersWidth": self.layers_w.round(),
            "inspectorWidth": self.inspector_w.round(), "onboarded": self.onboarded, "uiScale": self.ui_scale,
        })).map_err(|e| e.to_string())?;
        sheet_setup::write_atomic(path, &format!("{text}\n")).map_err(|e| format!("Settings could not be saved ({e}); they apply until Sheet quits."))
    }
}

pub(crate) fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default()
}

/// Asks GitHub for the latest release on a thread; `state` holds the answer.
pub fn check_updates(state: Arc<Mutex<UpdateState>>) {
    if let Ok(mut s) = state.lock() {
        *s = UpdateState::Checking;
    }
    let _ = std::thread::Builder::new().name("sheet-updates".into()).spawn(move || {
        let result = (|| -> Result<UpdateState, String> {
            let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(10)).user_agent("sheet-native").build();
            let v: Value = agent.get(RELEASES_API).call().map_err(|e| format!("Could not reach GitHub ({e}). Check your connection and try again."))?.into_json().map_err(|e| e.to_string())?;
            let latest = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_owned();
            let url = v["html_url"].as_str().unwrap_or("https://github.com/DeepanshuMishraa/sheet/releases").to_owned();
            Ok(if newer(&latest, env!("CARGO_PKG_VERSION")) { UpdateState::Available { latest, url } } else { UpdateState::UpToDate { latest } })
        })();
        if let Ok(mut s) = state.lock() {
            *s = result.unwrap_or_else(UpdateState::Failed);
        }
    });
}

/// Whether version `a` is newer than `b` (dotted numbers; anything else compares as 0).
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split(['.', '-']).take(3).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

impl App {
    pub fn check_for_updates(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(updates) = &mut self.updates {
            updates.check();
            return;
        }
        if let Some(st) = &self.settings && st.update.lock().is_ok_and(|u| *u != UpdateState::Checking) {
            check_updates(st.update.clone());
        }
    }

    pub fn set_prefs(&mut self, f: impl FnOnce(&mut Prefs)) {
        f(&mut self.prefs);
        self.theme_choice = self.prefs.theme;
        let global = self.prefs.global_assets;
        let crate::App { db, screen, background, .. } = self;
        if let Ok(db) = db {
            let open = match screen {
                crate::Screen::Editor(ed) => Some(ed),
                crate::Screen::Home(_) => None,
            };
            for ed in background.iter_mut().chain(open).filter(|ed| ed.global_assets != global) {
                ed.global_assets = global;
                ed.refresh_assets(db);
            }
        }
        let Some(path) = &self.prefs_file else { return };
        if let Err(e) = self.prefs.save_at(path) {
            match (self.settings.as_mut(), &mut self.screen) {
                (Some(s), _) => s.messages = vec![e],
                (None, crate::Screen::Editor(ed)) => ed.status = Some(e),
                (None, crate::Screen::Home(_)) => {}
            }
        }
    }

    pub fn connect_agent(&mut self, agent: sheet_setup::Agent) {
        let Some(url) = mcp_url(&self.server) else { return };
        let line = match sheet_setup::install_agent(agent, &url, &home()) {
            Ok((_, sheet_setup::Installed::AlreadyInstalled)) => format!("{} is configured for {url}. Restart the agent if needed.", agent.label()),
            Ok((path, sheet_setup::Installed::Updated)) => format!("{} now points at {url} ({}). Restart it to pick this up.", agent.label(), path.display()),
            Ok((_, sheet_setup::Installed::Installed)) => format!("{} is configured for {url}. Restart it to pick this up.", agent.label()),
            Err(e) => e.to_string(),
        };
        if let Some(o) = self.onboarding.as_mut() {
            o.message = Some(line.clone());
        }
        if let Some(s) = self.settings.as_mut() {
            s.skill_changes.clear();
            s.messages = vec![line];
            s.seen.0 = None;
            s.agent_check = agents::scan(Some(url), None);
        }
    }

    pub fn install_skill(&mut self) {
        let Some(s) = self.settings.as_mut() else { return };
        let home = home();
        let changes = sheet_setup::skill_changes(&home);
        if !changes.is_empty() && changes != s.skill_changes {
            s.messages = vec!["These guide files differ. Back up and update to replace them. Other files will stay in place.".into()];
            s.messages.extend(changes.iter().map(|path| path.display().to_string()));
            s.skill_changes = changes;
            return;
        }
        s.skill_changes.clear();
        s.messages = sheet_setup::install_skill(&home)
            .into_iter()
            .map(|r| match r.status {
                sheet_setup::SkillStatus::Installed => format!("{}: installed", r.label),
                sheet_setup::SkillStatus::Updated { backup: Some(path) } => format!("{} updated. Previous files saved in {}", r.label, path.display()),
                sheet_setup::SkillStatus::Updated { backup: None } => format!("{} updated", r.label),
                sheet_setup::SkillStatus::Unchanged => format!("{} is up to date", r.label),
                sheet_setup::SkillStatus::Skipped => format!("{}: not on this machine", r.label),
                sheet_setup::SkillStatus::Failed(e) => format!("{}: {e}", r.label),
            })
            .collect();
    }
}

#[cfg(debug_assertions)]
fn unpack_extension(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    macro_rules! bundle {
        ($($file:literal),*) => {
            $(std::fs::write(dir.join($file), include_bytes!(concat!("../../../../../extensions/browser-capture/", $file)))?;)*
        };
    }
    bundle!("manifest.json", "capture.js", "popup.html", "popup.js");
    Ok(())
}

#[cfg(debug_assertions)]
fn show_extension(app: &mut App) {
    let Some(settings) = app.settings.as_mut() else { return };
    let dir = prefs_path().with_file_name("Sheet Capture");
    if let Err(error) = unpack_extension(&dir) {
        settings.extension_setup = Some(format!("Could not unpack the extension ({error}). Check the Sheet data folder."));
        return;
    }
    let reveal = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    let _ = std::process::Command::new(reveal).arg(&dir).spawn();
    settings.extension_setup = Some(format!("Open chrome://extensions, turn on Developer mode and choose Load unpacked. Select {}.", dir.display()));
}

fn chrome_extension(t: &Theme, _app: &App) -> El {
    #[cfg(debug_assertions)]
    let control = secondary(t, "settings/chrome", "Load unpacked…").on_press(show_extension);
    #[cfg(not(debug_assertions))]
    let control = label("Coming soon", ty::SM, t.muted_fg);
    let extension = setting(t, "Chrome extension", "Capture a webpage as editable layers.", control);
    #[cfg(debug_assertions)]
    if let Some(hint) = _app.settings.as_ref().and_then(|s| s.extension_setup.as_ref()) {
        return col().w_full().child(extension).child(label(hint.clone(), ty::SM, t.muted_fg).wrap().w_full());
    }
    extension
}

fn rule(t: &Theme) -> El {
    el().w_full().h(1.0).fill(t.edge)
}

fn heading(t: &Theme, title: &str) -> El {
    label(title, rune::TextStyle { size: 15.0, ..ty::TITLE }, t.ink).role("heading")
}

fn icon_canvas(t: &Theme, height: f32) -> El {
    crate::widgets::blank_canvas(t).h(height).radius(17.0).continuous_corners()
        .fill(if t.dark { t.well } else { t.surface_2 }).pixels_tint(t.ink.alpha(0.095))
}

pub(crate) fn setting(t: &Theme, title: &str, hint: &str, control: El) -> El {
    let text = col().grow(1.0).min_w(0.0).gap(3.0)
        .child(label(title, ty::MEDIUM, t.ink))
        .children((!hint.is_empty()).then(|| label(hint, ty::SM, t.muted_fg).wrap().w_full()));
    row().w_full().min_h(if hint.is_empty() { 53.0 } else { 65.0 }).py(10.0).gap(16.0).items_center()
        .child(text).child(control)
}

/// Keep the address and its copy action together, even when the display path is shortened.
fn copy_field(t: &Theme, key: &str, help: &'static str, display: &str, text: String) -> El {
    let copy = icon_button(t, key, "copy", help).label(help)
        .on_press(move |s: &mut App, tx: &mut rune::Tx| {
            let Some(section) = s.settings.as_ref().map(|st| st.section) else { return };
            tx.copy_then(text.clone(), move |s: &mut App, result, _| {
                if let Some(st) = s.settings.as_mut().filter(|st| st.section == section) {
                    st.skill_changes.clear();
                    st.messages = vec![match result {
                        Ok(()) => "Copied to clipboard.".into(),
                        Err(_) => "Couldn’t copy. Check clipboard access and try again.".into(),
                    }];
                }
            });
        });
    row().grow(1.0).min_w(0.0).min_h(36.0).pl(12.0).pr(4.0).gap(6.0).items_center()
        .radius(10.0).continuous_corners().fill(t.field)
        .child(label(display, ty::MONO_SM, t.ink).grow(1.0).min_w(0.0).truncate().help_when_truncated(display))
        .child(copy)
}

fn agents(t: &Theme, app: &App, settings: &Settings) -> El {
    let report = settings.agent_check.lock().ok().and_then(|c| *c);
    let mut list = col().w_full().py(8.0);
    for (i, agent) in sheet_setup::Agent::ALL.into_iter().enumerate() {
        let key = format!("settings/agent/{}", agent.id());
        let action = match report.map(|r| r.configured[i]) {
            _ if app.server.is_err() => el(),
            Some(Configuration::Current) => row().gap(5.0).items_center()
                .child(icon("check", 14.0, t.muted_fg)).child(label("Configured", ty::SM, t.muted_fg)),
            Some(Configuration::NeedsUpdate) => secondary(t, &key, "Repair").min_w(76.0)
                .label(format!("Repair {} configuration", agent.label()))
                .help("Set the current Sheet URL and enable this entry")
                .on_press(move |s: &mut App| s.connect_agent(agent)),
            Some(Configuration::Invalid) => label("Check config", ty::SM, t.destructive)
                .help(format!("Check {} and test again. Sheet won’t change this file.", agent.config_path(&home()).display())),
            Some(Configuration::Missing) => secondary(t, &key, "Set up").min_w(76.0)
                .label(format!("Set up {}", agent.label()))
                .help(format!("Add Sheet’s MCP address to the {} configuration", agent.label()))
                .on_press(move |s: &mut App| s.connect_agent(agent)),
            None => label("Checking…", ty::SM, t.muted_fg),
        };
        list = list.child(row().w_full().h(41.0).gap(10.0).items_center()
            .child(el().size(26.0, 26.0).center().child(agent_logo_color(agent, 20.0, t.ink)))
            .child(agents::client(t, app, settings, agent))
            .child(action));
    }
    let skill = if settings.skill_changes.is_empty() { "Install skill" } else { "Back up and update" };
    col().w_full().child(agents::diagnostics(t, app, settings, report))
        .child(rule(t))
        .children(app.editor().map(|ed| agents::starter(t, ed)))
        .child(list).child(rule(t))
        .child(setting(t, "Design skill", "Add Sheet’s design guide to your local agents.",
            secondary(t, "settings/skill", skill).on_press(|s: &mut App| s.install_skill())))
}

fn shortcut_group(t: &Theme, title: &str, entries: &[(&str, &str)]) -> El {
    let mut list = col().w_full().role("description-list").label(title);
    for &(action, keys) in entries {
        let mut binding = row().role("definition").gap(4.0).items_center();
        for chord in keys.split("  ") {
            #[cfg(not(target_os = "macos"))]
            let chord = chord.replace('⌘', "Ctrl+").replace('⌥', "Alt+").replace('⇧', "Shift+").replace('⌫', "Backspace");
            binding = binding.child(el().min_w(24.0).h(21.0).px(6.0).center().radius(5.0)
                .fill(t.surface_2).border(0.75, t.edge)
                .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: t.edge, inset: false })
                .child(label(chord, ty::MONO_SM, t.ink)));
        }
        list = list.child(row().role("none").w_full().min_h(29.0).items_center().gap(8.0)
            .child(el().role("term").grow(1.0).min_w(0.0).child(label(action, ty::SM, t.ink).wrap().w_full()))
            .child(binding));
    }
    col().w_full().gap(6.0).child(heading(t, title)).child(list)
}

fn shortcuts(t: &Theme) -> El {
    // Spelled-out modifiers such as Ctrl and Shift need the full row.
    let groups = if cfg!(target_os = "macos") { row().gap(36.0) } else { col().gap(18.0) };
    let column = || col().grow(1.0).min_w(0.0).w_full().gap(18.0).shrink();
    let canvas = column()
        .child(shortcut_group(t, "Workspace", &[
            ("Search designs", "⌘K"),
            ("Save version", "⌘S"),
            ("Close design tab", "⌘W"),
            ("Settings", "⌘,"),
        ]))
        .child(shortcut_group(t, "Tools", &[
            ("Select", "V"),
            ("Hand", "H"),
            ("Frame", "F"),
            ("Rectangle", "R"),
            ("Pen", "P"),
            ("Text", "T"),
            ("Comment", "C"),
        ]))
        .child(shortcut_group(t, "Canvas", &[
            ("Hold and drag to pan", "Space"),
            ("Zoom in, out, or to fit", "⌘+  ⌘-  ⌘0"),
            ("Pick a layer", "⌘Right-click"),
            ("Deselect or end text editing", "Esc"),
        ]));
    let editing = column()
        .child(shortcut_group(t, "Layers", &[
            ("Undo or redo", "⌘Z  ⇧⌘Z"),
            ("Copy layers", "⌘C"),
            ("Paste layers or HTML", "⌘V"),
            ("Duplicate", "⌘D"),
            ("Group or ungroup", "⌘G  ⇧⌘G"),
            ("Bring forward or send back", "]  ["),
            ("Toggle sibling selection", "Shift-click"),
            ("Move by 1 or 10 px", "Arrows  ⇧Arrows"),
            ("Delete selection", "⌫"),
        ]))
        .child(shortcut_group(t, "Text", &[
            ("Bold", "⌘B"),
            ("Italic", "⌘I"),
            ("Underline", "⌘U"),
            ("Align left, center, or right", "⌥⌘L  ⌥⌘T  ⌥⌘R"),
            ("Increase or decrease size", "⇧⌘>  ⇧⌘<"),
        ]))
        .child(label(if cfg!(target_os = "macos") { "Hold ⌥ to change size in steps of 10." } else { "Hold Alt to change size in steps of 10." },
            ty::SM, t.muted_fg).wrap().w_full());
    col().w_full().label("Keyboard shortcuts")
        .child(groups.w_full().child(canvas).child(editing))
        .child(rule(t).mt(18.0))
        .child(label("Double-click text to edit it. Drag a field’s label to adjust its value, or right-click a layer for more actions.",
            ty::SM, t.muted_fg).wrap().w_full().pt(14.0))
}

fn update_settings(t: &Theme, app: &App) -> El {
    #[cfg(target_os = "macos")]
    if let Some(updates) = &app.updates {
        return updates.settings(t, app.prefs.automatic_updates);
    }
    let state = app.settings.as_ref().and_then(|s| s.update.lock().ok().map(|u| u.clone())).unwrap_or(UpdateState::Idle);
    let line = match &state {
        UpdateState::Idle => "Check GitHub for a newer version of Sheet.".to_owned(),
        UpdateState::Checking => "Checking for updates…".to_owned(),
        UpdateState::UpToDate { latest } => format!("You’re up to date. The latest release is {latest}."),
        UpdateState::Available { latest, .. } => format!("Sheet {latest} is available."),
        UpdateState::Failed(e) => e.clone(),
    };
    let control = match state {
        UpdateState::Available { url, .. } => primary(t, "settings/update/open", "Download").on_press(move |_: &mut App, tx: &mut rune::Tx| {
            let _ = tx.open_url(&url);
        }),
        UpdateState::Checking => secondary(t, "settings/update/check", "Check now").disabled(true).opacity(0.5),
        _ => secondary(t, "settings/update/check", "Check now").on_press(App::check_for_updates),
    };
    setting(t, "Updates", &line, control)
}

fn about(t: &Theme, app: &App) -> El {
    let path = sheet_db::default_path();
    let display = path.strip_prefix(home()).map(|tail| PathBuf::from("~").join(tail)).unwrap_or_else(|_| path.clone());
    let mut artwork = el().size(92.0, 92.0).center().border(1.0, t.selection).a11y_hidden()
        .child(app.prefs.app_icon.view(104.0));
    for (x, y) in [(-3.0, -3.0), (89.0, -3.0), (-3.0, 89.0), (89.0, 89.0)] {
        artwork = artwork.child(el().absolute(x, y).size(6.0, 6.0).fill(t.surface).border(1.0, t.selection));
    }
    let identity = icon_canvas(t, 202.0)
        .child(col().items_center()
            .child(artwork.child(crate::icons::cursor_mark(22.0, t.selection).absolute(83.0, 79.0)))
            .child(label("Sheet", ty::HEADING, t.ink).role("heading").mt(14.0))
            .child(label(concat!("Version ", env!("CARGO_PKG_VERSION")), ty::SM, t.muted_fg).mt(2.0)));
    let data = col().w_full().gap(5.0).pt(16.0)
        .child(label("Local data", ty::MEDIUM, t.ink))
        .child(label("Your designs live in one SQLite file on this device.", ty::SM, t.muted_fg).wrap().w_full())
        .child(copy_field(t, "settings/path/copy", "Copy database path", &display.display().to_string(), path.display().to_string())
            .w_full().mt(6.0));
    col().w_full().child(identity.mb(8.0)).child(update_settings(t, app)).child(rule(t)).child(data)
}

impl Section {
    fn name(self) -> &'static str {
        match self {
            Self::Appearance => "General",
            Self::Agents => "Agents",
            Self::Shortcuts => "Shortcuts",
            Self::Updates => "About",
        }
    }
}

fn header(t: &Theme, current: Section, compact: bool) -> El {
    let mut tabs = row().role("tablist").label("Settings sections").focus_group().gap(4.0).animated_changes();
    for (sec, glyph) in [
        (Section::Appearance, &color::GEAR),
        (Section::Agents, &color::BOT),
        (Section::Shortcuts, &color::KEYBOARD),
        (Section::Updates, &color::INFO_CIRCLE),
    ] {
        let name = sec.name();
        let selected = current == sec;
        let item = row().key(format!("settings/nav/{name}")).role("tab").label(name)
            .a11y_selected(selected).focus_selected(selected).focusable(true)
            .h(34.0).px(if compact { 9.0 } else { 12.0 }).gap(6.0).items_center()
            .radius(11.0).continuous_corners().hover_group_pointer().felt().press_scale(mo::PRESS).motion(mo::HOVER);
        let item = if selected {
            let highlight = el().key("settings/active-tab").matched("settings/active-tab").matched_in_place()
                .matched_motion(mo::ENTER).absolute(0.0, 0.0).w_full().h_full().inert().a11y_hidden();
            let highlight = crate::theme::control(t, highlight, 11.0);
            item.paint_order(-1).child(if t.dark { highlight.fill(t.input) } else { highlight })
        } else {
            item.hover(t.hover)
        };
        tabs = tabs.child(item.child(rune::icon(glyph, 20.0).a11y_hidden())
            .child(label(name, ty::MEDIUM, if selected { t.ink } else { t.ink.alpha(0.72) }).group_color(t.ink))
            .on_press(move |a: &mut App| {
                if let Some(st) = a.settings.as_mut() && st.section != sec {
                    st.section = sec;
                    st.skill_changes.clear();
                    st.messages.clear();
                }
            }));
    }
    let close = icon_button(t, "settings/close", "close", "Close  Esc")
        .radius(14.0).label("Close Settings").on_press(|a: &mut App| a.settings = None);
    row().w_full().h(if compact { 54.0 } else { 60.0 }).px(16.0).items_center().justify_between()
        .child(label("Settings", ty::TITLE, t.ink).role("heading").pl(6.0))
        .child(tabs)
        .child(close)
}

pub fn view(t: &Theme, app: &App, s: &Settings, window: (f32, f32)) -> El {
    // The smallest window at 150% zoom is 640 × 413 logical points. Keep the
    // section bar and Close fixed, with only the selected section scrolling.
    let width = (window.0 - 32.0).clamp(560.0, 664.0);
    let height = (window.1 - 32.0).clamp(320.0, 564.0);
    let compact = width < 640.0 || height < 500.0;
    let inset = 6.0;
    let pad = if compact { 18.0 } else { 24.0 };
    let name = s.section.name();
    let body = match s.section {
        Section::Appearance => appearance::general(t, app, width - 2.0 * (inset + pad)),
        Section::Agents => agents(t, app, s),
        Section::Shortcuts => shortcuts(t),
        Section::Updates => about(t, app),
    };
    let mut pane = col().w_full().grow(1.0).min_h(0.0).role("tabpanel").label(name)
        .radius(14.0).continuous_corners().clip_rounded(14.0)
        .fill(if t.vibrancy { t.surface.alpha(0.94) } else { t.surface })
        .child(col().key(format!("settings/body/{name}")).w_full().grow(1.0).min_h(0.0)
            .scroll(ScrollSpec::default()).scroll_edge_fade(12.0)
            .child(col().w_full().px(pad).py(if compact { 14.0 } else { 20.0 }).child(body)));
    if !s.messages.is_empty() {
        let mut notes = col().w_full().gap(4.0).py(12.0);
        for message in &s.messages {
            notes = notes.child(label(message.clone(), ty::SM, t.ink).wrap().w_full());
        }
        pane = pane.child(col().w_full().px(pad).fill(t.field).child(rule(t))
            .child(col().key("settings/messages").role("status").w_full().max_h(height * 0.27)
                .scroll(ScrollSpec::default()).scroll_edge_fade(8.0).child(notes)));
    }
    let panel = col().w(width).h(height).instant_changes()
        .child(header(t, s.section, compact))
        .child(col().w_full().grow(1.0).min_h(0.0).px(inset).pb(inset).child(pane));
    settings_modal(t, panel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_change_the_focused_setting_and_switch_sections() {
        let mut app = App::init_at(":memory:".into(), true);
        app.open_settings();
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        for key in ["settings/theme/System", "settings/accent/mono", "settings/nav/General"] {
            rt.update(|_, tx| tx.focus(key, true));
            rt.frame(0.016);
            rt.key(rune::KeyEvent { key: rune::Key::Right, mods: Default::default() });
            rt.frame(0.016);
        }
        assert_eq!(rt.state.prefs.theme, ThemeChoice::Light);
        assert_eq!(rt.state.prefs.accent, Accent::Orange);
        assert_eq!(rt.state.settings.as_ref().expect("settings").section, Section::Agents);
    }

    #[test]
    fn app_icon_picker_preserves_other_preferences_and_restores_the_default() {
        let dir = tempfile::tempdir().expect("settings folder");
        let path = dir.path().join("settings.json");
        let db = dir.path().join("sheet.db");
        std::fs::write(&path, r#"{"appIcon":"unknown"}"#).expect("unrecognized icon");
        assert_eq!(Prefs::load_at(&path).app_icon, AppIcon::FieldKit);
        std::fs::write(&path, r#"{"theme":"light","accent":"blue","uiScale":1.5}"#).expect("older settings");
        let mut app = App::init_at(db.clone(), true);
        let original = app.prefs;
        assert_eq!(original.app_icon, AppIcon::FieldKit);
        app.open_settings();
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        for choice in AppIcon::ALL {
            rt.click(&format!("settings/app-icon/{}", choice.id()));
            let saved = crate::Startup::new(db.clone()).prefs;
            assert_eq!(saved, Prefs { app_icon: choice, ..original });
            assert_eq!(rt.state.prefs, saved);
            let icons: Vec<_> = rt.elements().into_iter()
                .filter(|e| e.key.as_deref().is_some_and(|key| key.starts_with("settings/app-icon/")))
                .collect();
            assert_eq!(icons.len(), 5);
            for (tile, icon) in icons.iter().zip(AppIcon::ALL) {
                assert_eq!(tile.role, "radio");
                assert_eq!(tile.accessible_name.as_deref(), Some(icon.name()));
                assert_eq!(tile.item_selected, icon == choice);
            }
        }
        rt.update(|_, tx| tx.focus("settings/app-icon/field-kit", true));
        rt.frame(0.016);
        for choice in AppIcon::ALL {
            rt.key(rune::KeyEvent { key: rune::Key::Right, mods: Default::default() });
            rt.frame(0.016);
            assert_eq!(rt.state.prefs.app_icon, choice);
        }
        assert_eq!(Prefs::load_at(&path), original);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn home_tint_stops_inside_the_frosted_rim_in_both_appearances() {
        let app = App::init_at(":memory:".into(), true);
        assert_eq!(app.prefs.theme, ThemeChoice::System);
        let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        for dark in [false, true, false] {
            rt.set_system_dark(dark);
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.5);
            let theme = rt.state.view_theme.get();
            assert_eq!(theme.dark, dark);
            let [rim] = rt.system_materials() else { panic!("expected one window material") };
            assert_eq!(rim.material, rune::SystemMaterial::Sidebar);
            assert_eq!(rim.params.get_macos_material(), (!dark).then_some(rune::MacVisualEffectMaterial::FullScreenUi));
            assert_eq!(rt.presented("window/rim"), Some(([0., 0., 1100., 760.], 1.)));
            let home = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("home/surface")).expect("home");
            assert_eq!(home.fill, theme.vibrancy_tint);
            assert_eq!(home.rect, [8., 8., 1084., 744.]);
            assert_eq!(home.radius, crate::window_material::RADIUS);
        }
        rt.set_system_reduced_transparency(true);
        rt.frame(0.25);
        assert!(rt.system_materials().is_empty());
        assert_eq!(rt.presented("home/surface"), Some(([8., 8., 1084., 744.], 1.)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_window_follows_reduce_transparency_even_with_a_saved_vibrancy_opt_out() {
        let mut app = App::init_at(":memory:".into(), true);
        app.prefs.vibrancy = false;
        app.open_settings();
        let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
        rt.frame(0.);
        for reduced in [false, true, false] {
            rt.set_system_reduced_transparency(reduced);
            rt.frame(0.25);
            assert!(rt.find("settings/global-assets").is_some());
            assert!(rt.find("settings/vibrancy").is_none());
            assert_eq!(rt.state.view_theme.get().vibrancy, !reduced);
            assert_eq!(rt.system_materials().is_empty(), reduced);
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn changing_vibrancy_preserves_other_saved_preferences() {
        let dir = tempfile::tempdir().expect("settings folder");
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"theme":"dark","liquidGlass":false,"uiScale":1.12}"#).expect("older settings");
        let mut app = App::init_at(dir.path().join("sheet.db"), true);
        assert!(app.prefs.vibrancy);
        app.create();
        app.open_settings();
        let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        rt.frame(0.0);
        for (time, enabled) in [(0.5, false), (1.0, true)] {
            rt.frame(time);
            if enabled {
                rt.update(|_, tx| tx.focus("settings/vibrancy", true));
                rt.frame(time + 0.016);
                rt.key(rune::KeyEvent { key: rune::Key::Text(" ".into()), mods: rune::Mods::default() });
            } else {
                let (x, y) = rt.find("settings/vibrancy").expect("Vibrancy switch");
                rt.pointer_down(x, y);
                rt.frame(time + 0.016);
                rt.pointer_up(x, y);
            }
            rt.frame(time + 0.032);
            let theme = rt.state.view_theme.get();
            assert_eq!(theme.vibrancy, enabled);
            assert_eq!(!rt.system_materials().is_empty(), enabled && cfg!(target_os = "macos"));
            if !enabled {
                assert_eq!(theme.pane(theme.canvas), theme.canvas);
                assert_eq!(rt.state.prefs.window_backdrop(), rune::WindowBackdrop::None);
            }
            let saved = Prefs::load_at(&path);
            assert_eq!(saved.vibrancy, enabled);
            assert!(!saved.liquid_glass);
            assert_eq!(saved.ui_scale, 1.1);
        }
    }
}
