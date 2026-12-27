//! First launch and Show welcome. Three steps, with the whole background acting as window chrome.
mod art;

use rune::{Color, Cx, El, Key, KeyEvent, Spring, TextStyle, Transition, Tx, col, el, row};
use sheet_setup::{Agent, Configuration, Endpoint};

use crate::icons::{agent_logo_color, icon};
use crate::sound::{self, Cue};
use crate::theme::{Accent, Theme, mo, ty};
use crate::widgets::{Felt, label, tick};
use crate::{App, Screen, ThemeChoice};

/// Replay the welcome once per interactive launch while testing the flow.
pub const ALWAYS: bool = false;

const TEXT: rune::Family = rune::Family::Named("Allo Variable, Stack Sans Text, Geist");
const HEAD: rune::Family = rune::Family::Named("Allo Variable, Stack Sans Headline, Stack Sans Text, Geist");
const MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).family(TEXT).tracking(-0.1);
const BODY: TextStyle = TextStyle::new(16.0, 400.0).family(TEXT).tracking(-0.16);
const ACTION: TextStyle = TextStyle::new(15.0, 500.0).family(TEXT).tracking(-0.12);

/// The welcome prints, at rest, before the library has its own covers.
pub fn library_art(t: &Theme, scale: f32) -> El {
    art::collection(t, Print::Forma, scale).inert().a11y_hidden()
}

/// Two of the prints as one small design with two looks, for the version control tour.
pub mod poster {
    const SCALE: f32 = 0.76;

    pub fn size() -> (f32, f32) {
        (196. * SCALE, 244. * SCALE)
    }

    pub fn art(new_look: bool) -> rune::El {
        super::art::poster(if new_look { super::Print::Offset } else { super::Print::Forma }, SCALE).inert().a11y_hidden()
    }
}

/// Registers the bundled Stack Sans faces. Call once, before the first frame.
pub fn register_fonts() {
    let faces: [(&str, &'static [u8]); 2] = [
        ("Stack Sans Text", include_bytes!("../fonts/StackSansText.ttf")),
        ("Stack Sans Headline", include_bytes!("../fonts/StackSansHeadline.ttf")),
    ];
    for (name, bytes) in faces {
        if rune::text::add_static_font(bytes).is_empty() {
            eprintln!("Could not load the bundled {name} font; the welcome falls back to Geist.");
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Print {
    Offset,
    Forma,
    Bloom,
}

impl Print {
    fn name(self) -> &'static str {
        match self {
            Self::Offset => "Offset",
            Self::Forma => "Forma",
            Self::Bloom => "Bloom",
        }
    }

    fn caption(self) -> &'static str {
        match self {
            Self::Forma => tr!("An infinite canvas for you and your agents. Built with HTML and CSS."),
            Self::Offset => tr!("Paste HTML as editable layers. Change the layout, type and color right on the canvas."),
            Self::Bloom => tr!("Pin a comment to a layer and attach a reference image. Your agent can see both."),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Tour,
    Setup,
    Agents,
}

impl Page {
    const ALL: [Self; 3] = [Self::Tour, Self::Setup, Self::Agents];

    fn name(self) -> &'static str {
        match self {
            Self::Tour => tr!("Welcome"),
            Self::Setup => tr!("Appearance"),
            Self::Agents => tr!("Agents"),
        }
    }

    fn back(self) -> Option<Self> {
        match self {
            Self::Tour => None,
            Self::Setup => Some(Self::Tour),
            Self::Agents => Some(Self::Setup),
        }
    }
}

pub struct Onboarding {
    page: Page,
    print: Print,
    scene: art::Scene,
    started: bool,
    /// Keep the parent mounted while Rune fades out the stage.
    leaving: Option<rune::time::Instant>,
    endpoint: Option<Endpoint>,
    configs: [Configuration; Agent::ALL.len()],
    pub message: Option<String>,
}

impl Onboarding {
    pub fn new(endpoint: Option<Endpoint>) -> Self {
        let configs = crate::settings::agent_configs(endpoint.as_ref());
        Self {
            page: Page::Tour,
            print: Print::Forma,
            scene: art::Scene::new(),
            started: false,
            leaving: None,
            endpoint,
            configs,
            message: None,
        }
    }

    pub(crate) fn set_endpoint(&mut self, endpoint: Option<Endpoint>) {
        self.configs = crate::settings::agent_configs(endpoint.as_ref());
        self.endpoint = endpoint;
        self.message = None;
    }

    pub fn at(mut self, page: Page) -> Self {
        self.page = page;
        self.started = true;
        self
    }
}

impl App {
    pub fn open_onboarding(&mut self, _tx: &mut Tx) {
        if self.onboarding.is_none() {
            self.menu = None;
            self.palette = None;
            self.onboarding = Some(Onboarding::new(self.agent_endpoint()));
        }
    }

    pub(crate) fn cue(&self, c: Cue) {
        if !self.headless {
            sound::play(c);
        }
    }

    fn welcome_page(&mut self, page: Page, tx: &mut Tx) {
        if let Some(o) = &mut self.onboarding
            && o.leaving.is_none()
            && o.page != page
        {
            o.page = page;
            o.message = None;
            tick(tx);
            self.cue(Cue::Step);
        }
    }

    fn welcome_next(&mut self, tx: &mut Tx) {
        let Some(o) = self.onboarding.as_ref().filter(|o| o.leaving.is_none()) else { return };
        match o.page {
            Page::Tour => self.welcome_page(Page::Setup, tx),
            Page::Setup => self.welcome_page(Page::Agents, tx),
            Page::Agents => self.welcome_finish(tx),
        }
    }

    fn welcome_finish(&mut self, tx: &mut Tx) {
        let Some(o) = self.onboarding.as_mut().filter(|o| o.leaving.is_none()) else { return };
        o.leaving = Some(rune::time::Instant::now());
        tick(tx);
        self.cue(Cue::Finish);
        if !self.prefs.onboarded {
            self.set_prefs(|p| p.onboarded = true);
        }
    }

    fn welcome_connect(&mut self, agent: Agent, tx: &mut Tx) {
        self.connect_agent(agent);
        let Some(endpoint) = self.onboarding.as_ref().and_then(|o| o.endpoint.as_ref()) else { return };
        let state = sheet_setup::configuration(agent, endpoint, &crate::settings::home());
        if let Some(o) = &mut self.onboarding {
            for (other, config) in Agent::ALL.into_iter().zip(&mut o.configs) {
                if other == agent {
                    *config = state;
                }
            }
        }
        tick(tx);
        if state == Configuration::Current {
            self.cue(Cue::Connect);
        }
    }
}

/// The surrounding artwork moves on live transforms without rebuilding the controls.
pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    let Some(o) = &mut s.onboarding else { return false };
    if let Some(start) = o.leaving {
        let remaining = std::time::Duration::from_millis(170).saturating_sub(start.elapsed());
        if remaining.is_zero() {
            s.onboarding = None;
            return true;
        }
        tx.wake_after(remaining);
    } else if !o.started {
        o.started = true;
        s.cue(Cue::Bloom);
        return true;
    } else if !s.headless {
        o.scene.advance(tx);
    }
    false
}

pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(o) = &s.onboarding else { return false };
    if o.leaving.is_some() {
        return true;
    }
    match ev.key {
        Key::Enter => s.welcome_next(tx),
        Key::Right if o.page != Page::Agents => s.welcome_next(tx),
        Key::Left => {
            if let Some(back) = o.page.back() {
                s.welcome_page(back, tx);
            }
        }
        Key::Escape => s.welcome_finish(tx),
        _ => {}
    }
    true
}

fn enter(e: El, delay: f32) -> El {
    e.transition(Transition::opacity().combined(Transition::offset(0., 9.)))
        .transition_motion(rune::Curve::tween(0.26, mo::OUT), mo::EXIT)
        .enter_delay(delay)
}

fn heading(t: &Theme, title: &str, caption: &str, small: bool, width: f32) -> El {
    let size = if small { 32. } else { 44. };
    let style = TextStyle::new(size, 550.).family(HEAD).tracking(-size * 0.04);
    col().w(width).items_center().gap(if small { 5. } else { 9. }).child(label(title.to_owned(), style, t.ink)).child(
        label(caption.to_owned(), if small { ACTION } else { BODY }, t.muted_fg)
            .w_full()
            .align(rune::Align::Center)
            .wrap(),
    )
}

const NAV_HEIGHT: f32 = crate::window_material::HEADER;

fn navigation(t: &Theme, page: Page, leading: f32, trailing: f32) -> El {
    let button = |key: &str, title: &str| {
        row()
            .key(key.to_owned())
            .role("button")
            .label(title.to_owned())
            .focusable(true)
            .h(32.)
            .px(11.)
            .gap(5.)
            .items_center()
            .radius(9.)
            .hover(t.hover)
            .press(t.field)
            .felt()
            .press_scale(mo::PRESS)
            .motion(mo::HOVER)
    };
    let mut bar = row().w_full().h(NAV_HEIGHT).items_center().pl(leading.max(4.) + 10.).pr(trailing + 14.).window_drag();
    if let Some(back) = page.back() {
        bar = bar.child(
            button("welcome/back", tr!("Back"))
                .child(icon("chevron-right", 13., t.muted_fg).rotate(std::f32::consts::PI))
                .child(label(tr!("Back"), MEDIUM, t.muted_fg))
                .on_press(move |s: &mut App, tx: &mut Tx| s.welcome_page(back, tx)),
        );
    }
    if page == Page::Agents {
        return bar;
    }
    let skip = tr!("Skip setup");
    bar.child(el().grow(1.))
        .child(button("welcome/skip", skip).child(label(skip, MEDIUM, t.muted_fg)).on_press(App::welcome_finish))
}

fn steps(t: &Theme, page: Page) -> El {
    row().h(38.).items_center().role("group").label(tr!("Setup progress")).children(Page::ALL.map(|step| {
        let active = page == step;
        el().key(format!("welcome/step/{step:?}"))
            .size(26., 32.)
            .center()
            .focusable(true)
            .role("button")
            .label(step.name())
            .help(step.name())
            .a11y_selected(active)
            .hover_scale(1.12)
            .press_scale(0.9)
            .motion(mo::HOVER)
            .child(
                el().w(if active { 19. } else { 6. })
                    .h(6.)
                    .radius(3.)
                    .fill(if active { t.ink } else { t.ink.alpha(0.22) })
                    .motion(Spring::new(0.26, 0.)),
            )
            .on_press(move |s: &mut App, tx: &mut Tx| s.welcome_page(step, tx))
    }))
}

fn next(t: &Theme, page: Page, in_editor: bool) -> El {
    let (key, text) = match page {
        Page::Tour => ("welcome/next", tr!("Get started")),
        Page::Setup => ("welcome/continue", tr!("Continue")),
        Page::Agents => ("welcome/start", if in_editor { tr!("Back to canvas") } else { tr!("Go to Home") }),
    };
    row()
        .key(key)
        .min_w(168.)
        .h(44.)
        .px(22.)
        .gap(12.)
        .items_center()
        .justify_center()
        .radius(13.)
        .continuous_corners()
        .fill(t.ink)
        .hover(t.ink.mix(t.background, 0.09))
        .press(t.ink.mix(t.background, 0.16))
        .role("button")
        .label(text)
        .focusable(true)
        .felt()
        .hover_scale(1.015)
        .press_scale(0.97)
        .motion(mo::HOVER)
        .child(label(text, ACTION, t.background))
        .child(icon("arrow-right", 16., t.background))
        .on_press(App::welcome_next)
}

fn appearance(s: &App, t: &Theme) -> El {
    let themes = [
        (ThemeChoice::System, "System", "split-view"),
        (ThemeChoice::Light, "Light", "sun"),
        (ThemeChoice::Dark, "Dark", "moon"),
    ];
    let choices = row()
        .padding(4.)
        .gap(2.)
        .radius(13.)
        .continuous_corners()
        .role("radiogroup")
        .label(tr!("Appearance"))
        .fill(t.field)
        .children(themes.map(|(theme, name, glyph)| {
            let selected = theme == s.prefs.theme;
            let title = crate::i18n::text(name);
            let fg = if selected { t.ink } else { t.muted_fg };
            row()
                .key(format!("welcome/look/{name}"))
                .size(108., 34.)
                .radius(9.)
                .continuous_corners()
                .role("radio")
                .label(title)
                .checked(selected)
                .focusable(true)
                .items_center()
                .justify_center()
                .gap(7.)
                .fill(if selected { t.surface } else { Color::TRANSPARENT })
                .border(1., if selected { t.edge } else { Color::TRANSPARENT })
                .hover(if selected { t.surface } else { t.hover })
                .felt()
                .press_scale(mo::PRESS)
                .motion(mo::HOVER)
                .child(icon(glyph, 15., fg))
                .child(label(title, MEDIUM, fg))
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    if s.prefs.theme != theme {
                        s.set_prefs(|p| p.theme = theme);
                        tx.set_color_scheme(theme.scheme());
                        tick(tx);
                    }
                })
        }));
    let colors = row().gap(9.).role("radiogroup").label(tr!("Accent color")).children(Accent::ALL.map(|accent| {
        let selected = accent == s.prefs.accent;
        let color = accent.swatch(t.dark);
        let title = crate::i18n::text(accent.id());
        el().key(format!("welcome/accent/{}", accent.id()))
            .size(34., 34.)
            .radius(17.)
            .center()
            .focusable(true)
            .role("radio")
            .label(title)
            .checked(selected)
            .help(title)
            .border(1.8, if selected { color } else { Color::TRANSPARENT })
            .felt()
            .hover_scale(1.09)
            .press_scale(0.91)
            .motion(mo::HOVER)
            .child(el().size(24., 24.).radius(12.).fill(color).center().children(selected.then(|| {
                icon("check", 13., if accent == Accent::Mono { t.accent_fg } else { Color::WHITE })
                    .transition(Transition::scale(0.7).combined(Transition::opacity()))
                    .transition_motion(mo::ENTER, mo::EXIT)
            })))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                if s.prefs.accent != accent {
                    s.set_prefs(|p| p.accent = accent);
                    tick(tx);
                }
            })
    }));
    col().items_center().gap(14.).child(choices).child(colors)
}

fn agents(s: &App, o: &Onboarding, t: &Theme, compact: bool) -> El {
    // VS Code and GitHub Copilot use the same MCP configuration. Show one action for that file.
    let available = o.endpoint.is_some();
    let slot = |agent: Agent| {
        let state = Agent::ALL
            .into_iter()
            .zip(o.configs)
            .find(|(a, _)| *a == agent)
            .map(|(_, config)| config)
            .unwrap_or(Configuration::Missing);
        let name = if agent == Agent::VsCode { "VS Code / Copilot" } else { agent.label() };
        let (glyph, action, color) = match state {
            Configuration::Current => ("check", tr!("Configured"), t.success),
            Configuration::OtherTransport => ("reset", s.prefs.agent_transport.switch_label(), t.ink),
            Configuration::NeedsUpdate => ("reset", tr!("Update"), t.ink),
            Configuration::Invalid => ("warning-triangle", tr!("Check configuration"), t.destructive),
            Configuration::Missing => ("plus", tr!("Add"), t.muted_fg),
        };
        let enabled = available && state != Configuration::Current;
        let key = format!("welcome/agent/{}", agent.id());
        let mut button = row()
            .key(key.clone())
            .w(212.)
            .h(if compact { 39. } else { 48. })
            .px(14.)
            .gap(11.)
            .radius(12.)
            .continuous_corners()
            .items_center()
            .fill(t.surface)
            .border(1., t.edge)
            .role("button")
            .label(format!("{name}, {}", if available { action } else if s.prefs.agent_transport == crate::settings::AgentTransport::Stdio {
                tr!("Stdio unavailable")
            } else { tr!("Server offline") }))
            .child(agent_logo_color(agent, 21., t.ink))
            .child(label(name, MEDIUM, t.ink).grow(1.));
        if available {
            button = button.child(
                icon(glyph, 15., color)
                    .key(format!("{key}/{action}"))
                    .transition(Transition::scale(0.75).combined(Transition::opacity()))
                    .transition_motion(mo::ENTER, mo::EXIT),
            );
        }
        if enabled {
            button
                .focusable(true)
                .help(format!("{action} · {name}"))
                .felt()
                .hover(t.surface.mix(t.ink, 0.05))
                .press_scale(0.97)
                .motion(mo::HOVER)
                .on_press(move |s: &mut App, tx: &mut Tx| s.welcome_connect(agent, tx))
        } else {
            button.disabled(true).opacity(if available { 1. } else { 0.65 })
        }
    };
    let mut grid = col().items_center().gap(8.)
        .child(crate::settings::transport_picker(t, "welcome/transport", s.prefs.agent_transport));
    let choices = [
        Agent::ClaudeCode, Agent::Codex, Agent::GrokBuild, Agent::VsCode, Agent::OpenCode, Agent::Antigravity, Agent::Pi, Agent::PrimeAgent,
    ];
    for pair in choices.chunks(2) {
        grid = grid.child(row().gap(8.).children(pair.iter().map(|agent| slot(*agent))));
    }
    grid = if let Some(Endpoint::Http(endpoint)) = &o.endpoint {
        let endpoint = endpoint.clone();
        grid.child(
            row()
                .key("welcome/copy")
                .role("button")
                .label(tr!("Copy MCP address"))
                .focusable(true)
                .items_center()
                .gap(8.)
                .px(10.)
                .h(28.)
                .radius(7.)
                .hover(t.hover)
                .felt()
                .press_scale(0.98)
                .motion(mo::HOVER)
                .child(label(endpoint.clone(), ty::MONO_SM, t.muted_fg))
                .child(icon("copy", 13., t.muted_fg))
                .on_press(move |s: &mut App, tx: &mut Tx| {
                    s.cancel_pending_copy();
                    tx.copy_rich(rune::ClipboardContent::new(endpoint.clone()));
                    if let Some(o) = &mut s.onboarding {
                        o.message = Some("MCP address copied.".into());
                    }
                }),
        )
    } else if matches!(o.endpoint, Some(Endpoint::Stdio(_))) {
        grid.child(label(tr!("Each agent starts sheet-mcp --stdio on demand. No background server is needed."), ty::SM, t.muted_fg)
            .w(432.).wrap().align(rune::Align::Center))
    } else if s.prefs.agent_transport == crate::settings::AgentTransport::Stdio {
        grid.child(label(tr!("Install the complete app in a permanent location and make sure sheet-mcp is executable beside Sheet."), ty::SM, t.destructive)
            .w(432.).wrap().align(rune::Align::Center))
    } else {
        grid.child(label(tr!("MCP is offline. You can connect later in Settings."), MEDIUM, t.muted_fg).mt(4.))
    };
    if let Some(message) = &o.message {
        grid = grid.child(label(crate::i18n::message(message), ty::SM, t.ink).w(432.).wrap().align(rune::Align::Center));
    }
    grid
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let inset = if cfg!(target_os = "macos") { crate::window_material::GUTTER } else { 0. };
    let root = el().key("welcome/root").absolute(0., 0.).w_full().h_full().padding(inset).animated_changes();
    let Some(o) = &s.onboarding else { return root };
    if o.leaving.is_some() {
        return root.window_drag();
    }
    let t = s.theme(cx);
    let (width, height) = (cx.window_width() - 2. * inset, cx.window_height() - 2. * inset);
    #[cfg(target_os = "macos")]
    let leading = crate::window_material::page_header(cx, s.prefs.ui_scale);
    #[cfg(not(target_os = "macos"))]
    let leading = cx.chrome_insets().leading;
    let stage = col();
    #[cfg(target_os = "macos")]
    let stage = stage.radius(crate::window_material::RADIUS).continuous_corners().clip_rounded(crate::window_material::RADIUS);
    let mut stage = stage
        .key("welcome/stage")
        .w_full()
        .h_full()
        .fill(t.background)
        .role("dialog")
        .label(tr!("Sheet · {{0}}", o.page.name()))
        .modal_tx(false, App::welcome_finish)
        .window_drag()
        .transition(Transition::opacity())
        .transition_motion(mo::FADE_IN, rune::Curve::tween(0.16, mo::OUT));
    if !o.started {
        return root.child(stage);
    }

    let editor = matches!(s.screen, Screen::Editor(_));
    // Leave room for the transport picker and the result of the last setup action.
    let compact = height < 660. || (o.page == Page::Agents && height < 780.);
    let tight = height < 505.;
    let max_w = (width - 48.).clamp(360., 605.);
    let k = ((height - 340.) / 345.).clamp(0.48, 1.22).min((width - 42.) / 660.);
    let mut body = col()
        .items_center()
        .key(format!("welcome/page/{:?}", o.page))
        .w_full()
        .min_h((height - NAV_HEIGHT).max(0.))
        .py(if tight { 6. } else { 22. })
        .justify_center()
        .gap(if tight {
            11.
        } else if compact {
            18.
        } else {
            27.
        })
        .transition(Transition::opacity())
        .transition_motion(mo::ENTER, mo::FADE_OUT);
    body = match o.page {
        Page::Tour => body
            .child(art::collection(&t, o.print, k))
            .child(enter(heading(&t, tr!("Welcome to Sheet"), o.print.caption(), compact, max_w), 0.06)),
        Page::Setup => body
            .children((!tight).then(|| enter(art::workspace(&t, o.print, (k * 0.86).min(1.05)), 0.)))
            .child(enter(
                heading(
                    &t,
                    tr!("Make it yours"),
                    tr!("Pick an appearance and accent color. You can change both in Settings."),
                    compact,
                    max_w,
                ),
                0.04,
            ))
            .child(enter(appearance(s, &t), 0.08)),
        Page::Agents => body
            .children((height >= 690.).then(|| enter(art::connect(s.prefs.app_icon), 0.)))
            .child(enter(
                heading(
                    &t,
                    tr!("Connect your agents"),
                    tr!("Choose an app to add Sheet to its local MCP configuration. This step is optional."),
                    compact,
                    max_w.min(470.),
                ),
                0.04,
            ))
            .child(enter(agents(s, o, &t, compact), 0.08)),
    };
    body = body.child(enter(
        col()
            .items_center()
            .gap(if compact { 6. } else { 14. })
            .child(next(&t, o.page, editor))
            .child(steps(&t, o.page)),
        0.1,
    ));
    stage = o.scene.surround(stage, &t, o.page, (width, height), cx.is_reduced_motion());
    stage = stage.child(navigation(&t, o.page, leading, cx.chrome_insets().trailing)).child(
        col()
            .key(format!("welcome/scroll/{:?}", o.page))
            .w_full()
            .grow(1.)
            .min_h(0.)
            .scroll(rune::ScrollSpec::default())
            .child(body),
    );
    root.child(stage)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn welcome(size: (f32, f32), page: Page) -> rune::Runtime<App> {
        let mut app = App::init_at(":memory:".into(), true);
        app.onboarding = Some(Onboarding::new(app.agent_endpoint()).at(page));
        let mut rt = rune::Runtime::new(app, crate::view, size, rune::Env::default());
        rt.on_key = Some(crate::on_key);
        rt.frame(0.);
        rt
    }

    #[test]
    fn both_pointers_travel_around_the_controls_on_every_step() {
        for page in Page::ALL {
            let mut rt = welcome((960., 620.), page);
            rt.poll = Some(|app, _, tx| {
                app.onboarding.as_mut().expect("welcome").scene.advance(tx);
                false
            });
            rt.frame(0.01);
            rt.frame(1.);
            let start = rt.find("welcome/cursor/Agent").expect("agent");
            let other = rt.find("welcome/cursor/You").expect("person");
            rt.frame(4.);
            let end = rt.find("welcome/cursor/Agent").expect("agent");
            let back = rt.find("welcome/cursor/You").expect("person");
            assert!(end.1 - start.1 > 120. && other.1 - back.1 > 120., "{page:?} {start:?} {end:?} {other:?} {back:?}");
            assert!(start.0 < 200. && end.0 < 200. && other.0 > 760. && back.0 > 760.);
        }
    }

    #[test]
    fn welcome_titlebar_moves_the_window_and_controls_keep_their_clicks() {
        for (page, action) in Page::ALL.into_iter().zip(["welcome/next", "welcome/continue", "welcome/start"]) {
            let mut rt = welcome((960., 620.), page);
            rt.pointer_down(420., 22.);
            rt.pointer_move(480., 48.);
            assert_eq!(rt.take_titlebar_action(), Some(rune::TitlebarAction::Drag), "{page:?}");
            rt.pointer_up(480., 48.);
            rt.click(action);
            assert_eq!(rt.take_titlebar_action(), None);
            let o = rt.state.onboarding.as_ref().expect("welcome");
            match page {
                Page::Tour => assert_eq!(o.page, Page::Setup),
                Page::Setup => assert_eq!(o.page, Page::Agents),
                Page::Agents => {
                    assert!(rt.state.prefs.onboarded && matches!(rt.state.screen, Screen::Home(_)));
                    assert!(rt.state.tab_order.is_empty());
                }
            }
        }
    }

    #[test]
    fn welcome_and_settings_share_the_agent_transport() {
        let mut rt = welcome((960., 620.), Page::Agents);
        rt.click("welcome/transport/stdio");
        assert_eq!(rt.state.prefs.agent_transport, crate::settings::AgentTransport::Stdio);
        assert!(rt.find("welcome/copy").is_none());
        rt.click("welcome/back");
        rt.click("welcome/continue");
        rt.click("welcome/transport/http");
        assert_eq!(rt.state.prefs.agent_transport, crate::settings::AgentTransport::Http);
        assert!(rt.state.onboarding.as_ref().expect("welcome").endpoint.is_none());
    }

    #[test]
    fn finishing_setup_does_not_create_or_switch_files() {
        let mut rt = welcome((1280., 800.), Page::Agents);
        assert!(rt.find("welcome/skip").is_none(), "the last step has one exit");
        assert!(rt.find("welcome/cursor/Agent").is_some());
        assert!(rt.find("welcome/cursor/You").is_some());
        rt.key(KeyEvent { key: Key::Enter, mods: Default::default() });
        rt.frame(0.02);
        assert!(rt.state.prefs.onboarded);
        assert!(rt.state.db.as_ref().expect("db").list(sheet_db::Listing::Active).expect("files").is_empty());

        let mut rt = welcome((960., 620.), Page::Agents);
        rt.update(|app, _| app.create());
        rt.frame(0.01);
        let id = rt.state.editor().expect("open design").design.id.clone();
        rt.click("welcome/start");
        assert_eq!(rt.state.editor().expect("kept editor").design.id, id);
        assert_eq!(rt.state.tab_order.len(), 1);
    }

    #[test]
    fn appearance_survives_back_and_skip_without_creating_a_file() {
        let mut rt = welcome((960., 620.), Page::Setup);
        rt.click("welcome/look/Light");
        rt.click("welcome/accent/blue");
        rt.click("welcome/back");
        assert_eq!(rt.state.prefs.theme, ThemeChoice::Light);
        assert_eq!(rt.state.prefs.accent, Accent::Blue);
        assert_eq!(rt.state.onboarding.as_ref().expect("welcome").page, Page::Tour);
        rt.key(KeyEvent { key: Key::Escape, mods: rune::Mods::default() });
        rt.frame(0.1);
        assert!(rt.state.prefs.onboarded);
        assert!(rt.state.tab_order.is_empty());
    }
}
