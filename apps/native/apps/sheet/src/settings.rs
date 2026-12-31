//! Settings: appearance, agents, shortcuts and updates, kept in `settings.json` beside the
//! database so they survive restarts.

mod appearance;
mod agents;
pub(crate) mod shortcuts;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rune::{El, ScrollSpec, col, el, row};
use serde_json::{Value, json};
use sheet_server::MCP_SERVER_NAME;
use sheet_setup::{Agent, Configuration, Endpoint};

use crate::app_icon::AppIcon;
use crate::i18n::Language;
use crate::icons::{agent_logo_color, color, icon};
use crate::theme::{Accent, Theme, mo, ty};
use crate::widgets::{Felt, icon_button, label, secondary, settings_modal, switch};
use crate::{App, ThemeChoice};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Agents,
    Shortcuts,
    Updates,
}

type AgentConfigs = [Configuration; Agent::ALL.len()];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentTransport {
    #[default]
    Http,
    Stdio,
}

impl AgentTransport {
    fn id(self) -> &'static str {
        match self { Self::Http => "http", Self::Stdio => "stdio" }
    }

    fn parse(id: &str) -> Self {
        if id == "stdio" { Self::Stdio } else { Self::Http }
    }

    pub(crate) fn endpoint(
        self, server: &Result<std::net::SocketAddr, String>, db: &Result<sheet_db::Db, String>,
    ) -> Option<Endpoint> {
        match self {
            Self::Http => server.as_ref().ok().map(|addr| Endpoint::Http(format!("http://{addr}/mcp"))),
            Self::Stdio => {
                // An agent may start outside Sheet's environment and working directory.
                let path = db.as_ref().ok()?.database_path()?;
                Endpoint::bundled(&std::env::current_exe().ok()?, path)
            }
        }
    }

    pub(crate) fn switch_label(self) -> &'static str {
        match self { Self::Http => tr!("Use HTTP"), Self::Stdio => tr!("Use stdio") }
    }
}

pub(crate) fn agent_configs(endpoint: Option<&Endpoint>) -> AgentConfigs {
    let home = home();
    Agent::ALL.map(|agent| endpoint.map_or(Configuration::Missing, |target| sheet_setup::configuration(MCP_SERVER_NAME, agent, target, &home)))
}

pub struct Settings {
    pub section: Section,
    pub shortcuts: shortcuts::Editor,
    /// One line per agent or skill folder after the last action.
    pub messages: Vec<String>,
    endpoint: Option<Endpoint>,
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
    seen: Option<agents::Report>,
}

impl Settings {
    pub fn open(endpoint: Option<Endpoint>) -> Settings {
        Settings {
            section: Section::FIRST,
            shortcuts: Default::default(),
            messages: Vec::new(),
            agent_check: agents::scan(endpoint.clone(), None),
            endpoint,
            clients: Default::default(),
            skill_changes: Vec::new(),
            scale_draft: None,
            seen: None,
        }
    }

    fn scan_agents(&mut self, endpoint: Option<Endpoint>, probe: Option<std::net::SocketAddr>) {
        self.seen = None;
        // Drop the previous worker's slot so a late HTTP ping can't replace stdio results.
        self.agent_check = agents::scan(endpoint.clone(), probe);
        self.endpoint = endpoint;
    }

    /// Whether the agent check is still working.
    pub fn busy(&self) -> bool {
        self.agent_check.lock().is_ok_and(|c| c.is_none())
    }

    /// Whether a thread answered since the last call: the only time Settings needs a redraw.
    pub fn arrived(&mut self, presence: &sheet_server::Presence, now: i64) -> bool {
        let result = self.agent_check.lock().ok().and_then(|c| *c);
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
#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub shortcuts: crate::shortcuts::Bindings,
    pub theme: ThemeChoice,
    pub accent: Accent,
    pub language: Language,
    pub app_icon: AppIcon,
    pub automatic_updates: bool,
    /// Whether agents and paired browsers stay connected after Sheet closes.
    pub background_agents: bool,
    /// What Set up and Repair write. Selecting it alone never changes an agent's file.
    pub agent_transport: AgentTransport,
    pub agent_chat: bool,
    /// Remember the provider only. Discovery resolves the current executable and MCP setup.
    pub chat_agent: Option<Agent>,
    pub chat_w: f32,
    /// Windows and Linux window effects. Mac follows Reduce Transparency.
    pub vibrancy: bool,
    /// Retained separately so turning vibrancy off preserves the glass preference.
    pub liquid_glass: bool,
    /// Keep the macOS title bar visible when the pointer leaves the editor's corner.
    pub always_show_title_bar: bool,
    /// Every design's uploads show in each design's Assets tab; off keeps them per design.
    pub global_assets: bool,
    /// Include hardware when inserting a device from either frame picker.
    pub device_frames: bool,
    /// Preferred sidebar widths. A narrow window can show them smaller without saving over them.
    pub layers_w: f32,
    pub inspector_w: f32,
    /// Whether the welcome overlay has been seen (or skipped), so it shows once.
    pub onboarded: bool,
    /// Whether the version control tour has appeared, so it shows once.
    pub git_tour_seen: bool,
    pub seen_releases: std::collections::BTreeSet<String>,
    /// The store opened from Sheet. Installation itself happens in Chrome.
    pub web_capture_opened: bool,
    /// Earliest time to show the Home reminder again, in Unix milliseconds.
    pub web_capture_snoozed_until_ms: i64,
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

pub const LAYERS_W: f32 = 260.0;
pub const INSPECTOR_W: f32 = 288.0;

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            shortcuts: Default::default(),
            theme: ThemeChoice::System, accent: Accent::Mono, language: Language::default(), app_icon: AppIcon::default(), automatic_updates: true, background_agents: true, vibrancy: true,
            agent_chat: false, chat_agent: None, chat_w: 352.,
            agent_transport: AgentTransport::Http, liquid_glass: true, always_show_title_bar: true, global_assets: false, device_frames: false, layers_w: LAYERS_W,
            inspector_w: INSPECTOR_W, onboarded: false, git_tour_seen: false, web_capture_opened: false,
            seen_releases: Default::default(),
            web_capture_snoozed_until_ms: 0, ui_scale: 1.0,
        }
    }
}

impl Prefs {
    pub fn load_at(path: &std::path::Path) -> Prefs {
        let Ok(text) = std::fs::read_to_string(path) else { return Prefs::default() };
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let dimension = |key: &str, default| {
            v[key].as_f64().map(|x| x as f32).filter(|x| x.is_finite() && *x > 0.0).unwrap_or(default)
        };
        Prefs {
            shortcuts: crate::shortcuts::Bindings::load(&v["shortcuts"]),
            theme: match v["theme"].as_str() {
                Some("light") => ThemeChoice::Light,
                Some("dark") => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            },
            accent: v["accent"].as_str().and_then(Accent::parse).unwrap_or_default(),
            language: v["language"].as_str().and_then(Language::parse).unwrap_or_default(),
            app_icon: v["appIcon"].as_str().and_then(AppIcon::parse).unwrap_or_default(),
            automatic_updates: v["automaticUpdates"].as_bool().unwrap_or(true),
            background_agents: v["backgroundAgents"].as_bool().unwrap_or(true),
            agent_chat: !cfg!(target_arch = "wasm32") && v["agentChat"].as_bool().unwrap_or(false),
            chat_agent: Agent::ALL.into_iter().find(|agent| Some(agent.id()) == v["chatAgent"].as_str()),
            chat_w: dimension("chatWidth", 352.),
            agent_transport: AgentTransport::parse(v["agentTransport"].as_str().unwrap_or_default()),
            vibrancy: v["vibrancy"].as_bool().unwrap_or(true),
            liquid_glass: v["liquidGlass"].as_bool().unwrap_or(true),
            always_show_title_bar: v["alwaysShowTitleBar"].as_bool().unwrap_or(true),
            global_assets: v["globalAssets"].as_bool().unwrap_or(false),
            device_frames: v["deviceFrames"].as_bool().unwrap_or(false),
            layers_w: dimension("layersWidth", LAYERS_W),
            inspector_w: dimension("inspectorWidth", INSPECTOR_W),
            onboarded: v["onboarded"].as_bool().unwrap_or(false),
            seen_releases: v["seenReleases"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect(),
            git_tour_seen: v["gitTourSeen"].as_bool().unwrap_or(false),
            web_capture_opened: v["webCaptureOpened"].as_bool().unwrap_or(false),
            web_capture_snoozed_until_ms: v["webCaptureSnoozedUntilMs"].as_i64().unwrap_or(0),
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
            "shortcuts": self.shortcuts.save(),
            "theme": theme, "accent": self.accent.id(), "language": self.language.id(), "appIcon": self.app_icon.id(), "automaticUpdates": self.automatic_updates, "backgroundAgents": self.background_agents,
            "agentTransport": self.agent_transport.id(),
            "agentChat": self.agent_chat, "chatAgent": self.chat_agent.map(Agent::id), "chatWidth": self.chat_w.round(),
            "vibrancy": self.vibrancy, "liquidGlass": self.liquid_glass, "globalAssets": self.global_assets, "deviceFrames": self.device_frames,
            "alwaysShowTitleBar": self.always_show_title_bar,
            "layersWidth": self.layers_w.round(),
            "inspectorWidth": self.inspector_w.round(), "onboarded": self.onboarded, "gitTourSeen": self.git_tour_seen, "uiScale": self.ui_scale,
            "seenReleases": self.seen_releases,
            "webCaptureOpened": self.web_capture_opened,
            "webCaptureSnoozedUntilMs": self.web_capture_snoozed_until_ms,
        })).map_err(|e| e.to_string())?;
        sheet_setup::write_atomic(path, &format!("{text}\n")).map_err(|e| format!("Settings could not be saved ({e}); they apply until Sheet quits."))
    }
}

pub(crate) fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default()
}

impl App {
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
            self.show_error(e);
        }
    }

    /// Switches the interface to `language` at once and remembers it.
    pub fn choose_language(&mut self, language: Language) {
        if self.prefs.language == language {
            return;
        }
        language.apply();
        self.set_prefs(|p| p.language = language);
        #[cfg(target_os = "macos")]
        if let Some(refresh) = &self.refresh_menu_bar {
            refresh();
        }
    }

    pub(crate) fn agent_endpoint(&self) -> Option<Endpoint> {
        self.prefs.agent_transport.endpoint(&self.server, &self.db)
    }

    pub(crate) fn stdio_unavailable(&self) -> &'static str {
        if self.db.as_ref().is_ok_and(|db| db.database_path().is_some()) {
            tr!("Install the complete app in a permanent location and make sure sheet-mcp is executable beside Sheet.")
        } else {
            tr!("Open a library saved on disk before setting up Stdio.")
        }
    }

    fn choose_transport(&mut self, transport: AgentTransport) {
        if self.prefs.agent_transport == transport { return; }
        self.set_prefs(|p| p.agent_transport = transport);
        let endpoint = self.agent_endpoint();
        if let Some(o) = self.onboarding.as_mut() {
            o.set_endpoint(endpoint.clone());
        }
        if let Some(s) = self.settings.as_mut() {
            s.messages.clear();
            s.skill_changes.clear();
            s.scan_agents(endpoint, None);
        }
    }

    pub fn connect_agent(&mut self, agent: Agent) {
        use sheet_setup::Installed;
        let Some(endpoint) = self.agent_endpoint() else {
            if let Some(s) = self.settings.as_mut() { s.scan_agents(None, None); }
            if let Some(o) = self.onboarding.as_mut() { o.set_endpoint(None); }
            return;
        };
        let target = match &endpoint {
            Endpoint::Http(url) => url.as_str(),
            Endpoint::Stdio { .. } => "sheet-mcp --stdio",
        };
        let target = format!("{MCP_SERVER_NAME} · {target}");
        let line = match sheet_setup::install_agent(MCP_SERVER_NAME, agent, &endpoint, &home()) {
            Ok((_, Installed::AlreadyInstalled)) => format!("{} is configured for {target}. Restart the agent if needed.", agent.label()),
            Ok((path, Installed::Updated | Installed::Switched)) => format!("{} now points at {target} ({}). Restart it to pick this up.", agent.label(), path.display()),
            Ok((_, Installed::Installed)) => format!("{} is configured for {target}. Restart it to pick this up.", agent.label()),
            Err(e) => e.to_string(),
        };
        if let Some(o) = self.onboarding.as_mut() {
            o.message = Some(line.clone());
        }
        if let Some(s) = self.settings.as_mut() {
            s.skill_changes.clear();
            s.messages = vec![line];
            s.scan_agents(Some(endpoint), None);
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

fn rule(t: &Theme) -> El {
    el().w_full().h(1.0).fill(t.edge)
}

fn heading(t: &Theme, title: &str) -> El {
    label(title, rune::TextStyle { size: 15.0, ..ty::TITLE }, t.ink).role("heading")
}

fn icon_canvas(t: &Theme, height: f32) -> El {
    crate::widgets::blank_canvas(t).h(height).radius(18.0).continuous_corners()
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
            s.cancel_pending_copy();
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

pub(crate) fn transport_picker(t: &Theme, key: &str, transport: AgentTransport) -> El {
    let options = [(AgentTransport::Http, tr!("HTTP endpoint")), (AgentTransport::Stdio, tr!("Stdio"))];
    let choices = options.into_iter().map(|(mode, label)| crate::widgets::Seg {
        id: mode.id().into(), icon: None, label: label.into(), help: None,
    }).collect();
    crate::widgets::segmented_commit(t, key, choices, transport.id(), |app, id, _| {
        app.choose_transport(AgentTransport::parse(id));
    }).w(238.0).role("group").label(tr!("MCP transport"))
}

fn agents(t: &Theme, app: &App, settings: &Settings) -> El {
    let report = settings.agent_check.lock().ok().and_then(|c| *c);
    let transport = app.prefs.agent_transport;
    let hint = match transport {
        AgentTransport::Http => tr!("Agents share one server. Sheet or its background server must be running."),
        AgentTransport::Stdio => tr!("Each agent starts sheet-mcp --stdio on demand. No background server is needed."),
    };
    let mut list = col().w_full().py(8.0);
    for (i, agent) in Agent::ALL.into_iter().enumerate() {
        let key = format!("settings/agent/{}", agent.id());
        let action = match report.map(|r| r.configured[i]) {
            _ if settings.endpoint.is_none() => el(),
            Some(Configuration::Current) => row().gap(5.0).items_center()
                .child(icon("check", 14.0, t.muted_fg)).child(label(tr!("Configured"), ty::SM, t.muted_fg)),
            Some(Configuration::NeedsUpdate) => secondary(t, &key, tr!("Repair")).min_w(76.0)
                .label(tr!("Repair {{0}} configuration", agent.label()))
                .help(tr!("Update and enable the “{{0}}” connection", MCP_SERVER_NAME))
                .on_press(move |s: &mut App| s.connect_agent(agent)),
            Some(Configuration::OtherTransport) => secondary(t, &key, transport.switch_label()).min_w(76.0)
                .label(tr!("{{0}} for {{1}}", transport.switch_label(), agent.label()))
                .on_press(move |s: &mut App| s.connect_agent(agent)),
            Some(Configuration::Invalid) => label(tr!("Check config"), ty::SM, t.destructive)
                .help(tr!("Check {{0}} and test again. Sheet won’t change this file.", agent.config_path(&home()).display())),
            Some(Configuration::Missing) => secondary(t, &key, tr!("Set up")).min_w(76.0)
                .label(tr!("Set up {{0}}", agent.label()))
                .help(tr!("Add “{{0}}” to the {{1}} configuration", MCP_SERVER_NAME, agent.label()))
                .on_press(move |s: &mut App| s.connect_agent(agent)),
            None => label(tr!("Checking…"), ty::SM, t.muted_fg),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let action = if app.prefs.agent_chat && let Some(scan) = report
            && scan.configured[i] == Configuration::Current {
            crate::chat::setup(t, agent, scan.commands[i])
        } else { action };
        list = list.child(row().w_full().h(41.0).gap(10.0).items_center()
            .child(el().size(26.0, 26.0).center().child(agent_logo_color(agent, 20.0, t.ink)))
            .child(agents::client(t, app, settings, agent))
            .child(action));
    }
    let skill = if settings.skill_changes.is_empty() { tr!("Install skill") } else { tr!("Back up and update") };
    let body = col().w_full();
    #[cfg(not(target_arch = "wasm32"))]
    let body = body.child(crate::chat::preference(t, app)).child(rule(t));
    body
        .child(setting(t, &tr!("MCP server “{{0}}”", MCP_SERVER_NAME), hint, transport_picker(t, "settings/agents/transport", transport)))
        .child(agents::diagnostics(t, app, settings, report))
        .child(rule(t))
        .children(background(t, app))
        .children(app.editor().map(|ed| agents::starter(t, ed)))
        .child(list).child(rule(t))
        .child(setting(t, tr!("Design skill"), "",
            secondary(t, "settings/skill", skill).on_press(|s: &mut App| s.install_skill())))
}

#[cfg(target_arch = "wasm32")]
fn background(_: &Theme, _: &App) -> Option<El> { None }

#[cfg(not(target_arch = "wasm32"))]
fn background(t: &Theme, app: &App) -> Option<El> {
    let name = tr!("Allow Sheet MCP to run in the background");
    let hint = tr!("Keep HTTP agents, paired browsers and public links working after you quit Sheet. The server can also start at login. Stdio works either way.");
    let toggle = switch(t, "settings/agents/background", name, app.prefs.background_agents, |app, on, _| crate::background::choose(app, on));
    Some(col().w_full().child(setting(t, name, hint, toggle)).child(rule(t)))
}

/// What a check finds shows in the update toast, so this row never changes under the pointer.
fn update_settings(t: &Theme, app: &App) -> El {
    let check = secondary(t, "settings/update/check", tr!("Check now")).on_press(App::check_for_updates);
    let toggle = switch(t, "settings/update/automatic", tr!("Check automatically"), app.prefs.automatic_updates, |app, enabled, _| {
        app.set_prefs(|p| p.automatic_updates = enabled);
        if let Some(updates) = &mut app.updates {
            updates.set_automatic(enabled);
        }
    });
    col().w_full()
        .child(setting(t, tr!("Updates"), "", check))
        .child(setting(t, tr!("Check for updates when Sheet starts"), "", toggle))
}

fn about(t: &Theme, app: &App) -> El {
    let path = sheet_db::default_path();
    let display = path.strip_prefix(home()).map(|tail| PathBuf::from("~").join(tail)).unwrap_or_else(|_| path.clone());
    let mut artwork = el().size(68.0, 68.0).center().border(1.0, t.selection).a11y_hidden()
        .child(app.prefs.app_icon.view(76.0));
    for (x, y) in [(-3.0, -3.0), (65.0, -3.0), (-3.0, 65.0), (65.0, 65.0)] {
        artwork = artwork.child(el().absolute(x, y).size(6.0, 6.0).fill(t.surface).border(1.0, t.selection));
    }
    let identity = icon_canvas(t, 146.0)
        .child(col().items_center()
            .child(artwork.child(crate::icons::cursor_mark(18.0, t.selection).absolute(61.0, 58.0)))
            .child(label("Sheet", ty::HEADING, t.ink).role("heading").mt(8.0))
            .child(label(tr!("Version {{0}}", env!("CARGO_PKG_VERSION")), ty::SM, t.muted_fg).mt(2.0)));
    let data = col().w_full().gap(5.0).pt(16.0)
        .child(label(tr!("Local data"), ty::MEDIUM, t.ink))
        .child(copy_field(t, "settings/path/copy", tr!("Copy database path"), &display.display().to_string(), path.display().to_string())
            .w_full().mt(6.0));
    let body = col().w_full().child(identity.mb(8.0));
    #[cfg(not(target_arch = "wasm32"))]
    let body = if let Some(link) = crate::whats_new::about(t) { body.child(link).child(rule(t)) } else { body };
    body.child(crate::web_capture::setting(t, &app.web_capture_store)).child(rule(t))
        .child(update_settings(t, app)).child(rule(t)).child(data)
}

impl Section {
    /// What Settings opens on. The web version shows only Shortcuts: everything else belongs
    /// to the desktop it is paired with.
    const FIRST: Section = if crate::LINKED { Self::Shortcuts } else { Self::Appearance };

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
    let mut tabs = row().role("tablist").label(tr!("Settings sections")).focus_group().gap(4.0).animated_changes();
    for (sec, glyph) in [
        (Section::Appearance, &color::GEAR),
        (Section::Agents, &color::BOT),
        (Section::Shortcuts, &color::KEYBOARD),
        (Section::Updates, &color::INFO_CIRCLE),
    ] {
        let name = sec.name();
        let selected = current == sec;
        let item = row().key(format!("settings/nav/{name}")).role("tab").label(crate::i18n::text(name))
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
        // The highlight joins the selected tab as its first child, so the icon and name need keys
        // to stay the same elements, in place, when the selection moves.
        tabs = tabs.child(item.child(rune::icon(glyph, 20.0).key(format!("settings/nav/{name}/icon")).a11y_hidden())
            .child(label(crate::i18n::text(name), ty::MEDIUM, if selected { t.ink } else { t.ink.alpha(0.72) })
                .key(format!("settings/nav/{name}/name")).group_color(t.ink))
            .on_press(move |a: &mut App| {
                if let Some(st) = a.settings.as_mut() && st.section != sec {
                    st.section = sec;
                    st.shortcuts.cancel();
                    st.skill_changes.clear();
                    st.messages.clear();
                }
            }));
    }
    let close = icon_button(t, "settings/close", "close", tr!("Close  Esc"))
        .radius(14.0).label(tr!("Close Settings")).on_press(|a: &mut App| a.settings = None);
    row().w_full().h(if compact { 54.0 } else { 60.0 }).px(16.0).items_center().justify_between()
        .child(label(if crate::LINKED { tr!("Shortcuts") } else { tr!("Settings") }, ty::TITLE, t.ink).role("heading").pl(6.0))
        .children((!crate::LINKED).then_some(tabs))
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
        Section::Shortcuts => shortcuts::view(t, &app.prefs.shortcuts, &s.shortcuts, compact),
        Section::Updates => about(t, app),
    };
    let mut pane = col().w_full().grow(1.0).min_h(0.0).role("tabpanel").label(crate::i18n::text(name))
        .radius(14.0).continuous_corners().clip_rounded(14.0)
        .fill(if t.vibrancy { t.surface.alpha(0.94) } else { t.surface })
        .child(if s.section == Section::Shortcuts { body } else {
            col().key(format!("settings/body/{name}")).w_full().grow(1.0).min_h(0.0)
            .scroll(ScrollSpec::default()).scroll_edge_fade(12.0)
            .child(col().w_full().px(pad).py(if compact { 14.0 } else { 20.0 }).child(body))
        });
    if !s.messages.is_empty() {
        let mut notes = col().w_full().gap(4.0).py(12.0);
        for message in &s.messages {
            notes = notes.child(label(crate::i18n::message(message), ty::SM, t.ink).wrap().w_full());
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

    /// Every tab keyed under `list` and what it holds, except the highlight `pill`, with where
    /// each is drawn and how opaque it is. Element paths escape the slashes in keys.
    fn drawn_in(rt: &rune::Runtime<App>, list: &str, pill: &str) -> Vec<(String, [f32; 4], f32)> {
        let (list, pill) = (list.replace('/', "%2F"), pill.replace('/', "%2F"));
        rt.elements().into_iter()
            .filter(|e| e.path.contains(&list) && !e.path.contains(&pill))
            .map(|e| (e.path, e.rect, e.opacity))
            .collect()
    }

    #[test]
    fn switching_tabs_slides_the_highlight_and_leaves_icons_and_names_in_place() {
        let mut app = App::init_at(":memory:".into(), true);
        app.open_settings();
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.5);
        for (list, pill) in [("settings/nav/", "settings/active-tab"), ("shortcuts/filter/", "shortcuts/category")] {
            if list == "shortcuts/filter/" {
                rt.click("settings/nav/Shortcuts");
                rt.settle_all();
                rt.frame(0.5);
            }
            let home = drawn_in(&rt, list, pill);
            let mut tabs: Vec<String> = home.iter().filter_map(|(path, ..)| {
                let name = path.split_once(&list.replace('/', "%2F"))?.1.split(['/', '%']).next()?;
                Some(format!("{list}{name}"))
            }).collect();
            tabs.dedup();
            tabs.truncate(4);
            assert!(tabs.len() >= 4, "{tabs:?}");
            // Every tab to every other, once let to finish and once cut short by the next pick.
            for from in &tabs {
                for to in tabs.iter().filter(|to| *to != from) {
                    for (pick, frames) in [(from, 12), (to, 12), (from, 3), (to, 3)] {
                        let start = rt.presented(pill).expect("highlight").0;
                        rt.click(pick);
                        let mut slid = false;
                        for _ in 0..frames {
                            rt.frame(1.0 / 60.0);
                            let now = rt.presented(pill).expect("highlight").0;
                            let end = rt.presented(pick).expect("tab").0;
                            slid |= now[..2] != start[..2] && now[..2] != end[..2];
                            let after = drawn_in(&rt, list, pill);
                            assert_eq!(after.len(), home.len(), "{pick}: {after:?}");
                            for ((path, rect, opacity), (kept, place, _)) in after.iter().zip(&home) {
                                assert_eq!(path, kept, "{pick} replaced an element");
                                assert_eq!(*opacity, 1.0, "{pick} faded {path}");
                                // A pressed tab scales by a few percent around its middle.
                                assert!(rect.iter().zip(place).all(|(a, b)| (a - b).abs() < 3.0), "{pick} moved {path}: {place:?} to {rect:?}");
                            }
                        }
                        assert!(slid || frames < 12 || pick == from, "{pick}: the highlight jumped");
                    }
                }
            }
        }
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
        let original = app.prefs.clone();
        assert_eq!(original.app_icon, AppIcon::FieldKit);
        app.open_settings();
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        for choice in AppIcon::ALL {
            rt.click(&format!("settings/app-icon/{}", choice.id()));
            let saved = crate::Startup::new(db.clone()).prefs;
            assert_eq!(saved, Prefs { app_icon: choice, ..original.clone() });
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
