//! The update toast: one card in the bottom-right corner that carries an update from the check,
//! through the download, to the restart.
//!
//! Where Sheet can install its own updates (`updates.rs`: bundled Apple silicon builds) the card
//! follows that service. Everywhere else it asks GitHub for the latest release and links to it.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rune::{Color, Easing, El, LiveRegion, LoopSpec, Transition, Tx, col, el, row};
use serde_json::Value;

use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, gloss, mo, ty};
use crate::widgets::{Felt, accent_shell, frosted_sheet, ghost, label};

const RELEASES_API: &str = "https://api.github.com/repos/DeepanshuMishraa/sheet/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/DeepanshuMishraa/sheet/releases/latest";
const WIDTH: f32 = 348.0;
const PAD: f32 = 14.0;
/// How long "You're up to date" stays before it leaves on its own.
const CURRENT_FOR: f64 = 4.0;

/// How far a running update has come.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Work {
    Starting,
    Downloading { done: u64, total: u64 },
    Unpacking,
}

/// What the card shows. Only macOS installs updates itself, so only it gets past an offer.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Checking,
    Current,
    /// A newer release. With a `page`, Sheet can't install it and opens that page instead.
    Offer { version: String, page: Option<String> },
    Working { version: String, work: Work },
    Ready { version: String },
    Restarting { version: String },
    Failed { title: &'static str, detail: String },
}

impl Phase {
    /// Phases of one step swap in place; a new step brings its own content in.
    fn step(&self) -> &'static str {
        match self {
            Phase::Checking => "checking",
            Phase::Current => "current",
            Phase::Offer { .. } => "offer",
            Phase::Working { .. } => "working",
            Phase::Ready { .. } => "ready",
            Phase::Restarting { .. } => "restarting",
            Phase::Failed { .. } => "failed",
        }
    }

    fn version(&self) -> Option<&str> {
        match self {
            Phase::Offer { version, .. } | Phase::Working { version, .. } | Phase::Ready { version } | Phase::Restarting { version } => Some(version),
            Phase::Checking | Phase::Current | Phase::Failed { .. } => None,
        }
    }
}

/// The latest release on GitHub, for builds that can't install updates themselves.
#[derive(Clone, Debug, Default, PartialEq)]
enum Release {
    #[default]
    Unknown,
    Checking,
    Current,
    Available { version: String, page: String },
    Failed(String),
}

#[derive(Default)]
pub struct UpdateToast {
    shown: Option<Phase>,
    /// The step and version closed with "Not now" or ×: hidden until either changes, or until
    /// the person checks again. Forgotten on quit, so the next launch offers it again.
    dismissed: Option<(&'static str, String)>,
    /// Why a restart was refused, shown on the "ready" card.
    pub blocked: Option<String>,
    release: Arc<Mutex<Release>>,
    /// Whether the person asked for the running check. Launch checks only speak up about a
    /// new release.
    asked: bool,
    leaves_at: Option<f64>,
    /// A snapshot scene's fixed card.
    pinned: bool,
}

impl UpdateToast {
    fn release(&self) -> Release {
        self.release.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn check_release(&mut self, asked: bool) {
        self.asked |= asked;
        if self.release() == Release::Checking {
            return;
        }
        let state = self.release.clone();
        *state.lock().unwrap_or_else(PoisonError::into_inner) = Release::Checking;
        let answer = state.clone();
        let started = std::thread::Builder::new().name("sheet-updates".into()).spawn(move || {
            let found = latest_release().unwrap_or_else(Release::Failed);
            *answer.lock().unwrap_or_else(PoisonError::into_inner) = found;
        });
        if let Err(error) = started {
            *state.lock().unwrap_or_else(PoisonError::into_inner) = Release::Failed(format!("Sheet could not start the check ({error}). Try again."));
        }
    }

    fn release_phase(&self) -> Option<Phase> {
        match self.release() {
            Release::Available { version, page } => Some(Phase::Offer { version, page: Some(page) }),
            Release::Checking if self.asked => Some(Phase::Checking),
            Release::Current if self.asked => Some(Phase::Current),
            Release::Failed(detail) if self.asked => Some(Phase::Failed { title: "Couldn’t check for updates", detail }),
            _ => None,
        }
    }

    fn hides(&self, phase: &Phase) -> bool {
        self.dismissed.as_ref().is_some_and(|(step, version)| *step == phase.step() && Some(version.as_str()) == phase.version())
    }

    /// Keeps `version` hidden at `step`.
    pub fn dismiss(&mut self, step: &Phase) {
        self.dismissed = step.version().map(|version| (step.step(), version.to_owned()));
    }

    /// Fixes the card for a snapshot scene, whatever the updater says.
    pub fn pin(phase: Phase) -> Self {
        Self { shown: Some(phase), pinned: true, ..Self::default() }
    }

    #[cfg(test)]
    pub fn shown(&self) -> Option<&Phase> {
        self.shown.as_ref()
    }
}

fn latest_release() -> Result<Release, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).user_agent("sheet-native").build();
    let release: Value = agent.get(RELEASES_API).call()
        .map_err(|e| format!("Sheet could not reach GitHub ({e}). Check your connection and try again."))?
        .into_json()
        .map_err(|e| format!("GitHub’s answer could not be read ({e}). Try again in a moment."))?;
    let version = release["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_owned();
    if !newer(&version, env!("CARGO_PKG_VERSION")) {
        return Ok(Release::Current);
    }
    Ok(Release::Available { version, page: release["html_url"].as_str().unwrap_or(RELEASES_PAGE).to_owned() })
}

/// Whether version `a` is newer than `b` (dotted numbers; anything else compares as 0).
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split(['.', '-']).take(3).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

impl App {
    /// The person asked for a check, so every answer shows.
    pub fn check_for_updates(&mut self) {
        self.update_toast.dismissed = None;
        self.update_toast.blocked = None;
        self.update_toast.leaves_at = None;
        #[cfg(target_os = "macos")]
        if let Some(updates) = &mut self.updates {
            updates.check();
            self.refresh_update_toast();
            return;
        }
        self.update_toast.check_release(true);
        self.refresh_update_toast();
    }

    /// The check at launch, for builds without the updater service (which runs its own).
    pub fn check_release_at_launch(&mut self) {
        #[cfg(target_os = "macos")]
        if self.updates.is_some() {
            return;
        }
        if self.prefs.automatic_updates && !cfg!(debug_assertions) {
            self.update_toast.check_release(false);
        }
    }

    fn update_phase(&self) -> Option<Phase> {
        #[cfg(target_os = "macos")]
        if let Some(updates) = &self.updates {
            return updates.phase();
        }
        self.update_toast.release_phase()
    }

    /// Reads what the card should show now. True when that differs from what it showed.
    pub fn refresh_update_toast(&mut self) -> bool {
        if self.update_toast.pinned {
            return false;
        }
        let next = self.update_phase().filter(|phase| !self.update_toast.hides(phase));
        let changed = next != self.update_toast.shown;
        self.update_toast.shown = next;
        changed
    }

    fn accept_update(&mut self, tx: &mut Tx) {
        match self.update_toast.shown.clone() {
            Some(Phase::Offer { page: Some(page), .. }) => {
                if let Err(error) = tx.open_url(&page) {
                    eprintln!("sheet: could not open {page} ({error:?})");
                }
                self.dismiss_update();
            }
            #[cfg(target_os = "macos")]
            Some(Phase::Offer { version, .. }) => {
                if let Some(updates) = &mut self.updates {
                    updates.accept(&version);
                }
                self.refresh_update_toast();
            }
            _ => {}
        }
    }

    fn retry_update(&mut self, _tx: &mut Tx) {
        #[cfg(target_os = "macos")]
        if self.updates.as_ref().is_some_and(crate::updates::Updates::staged) {
            self.restart_to_update(_tx);
            return;
        }
        self.check_for_updates();
    }

    fn dismiss_update(&mut self) {
        let Some(phase) = self.update_toast.shown.take() else { return };
        self.update_toast.asked = false;
        self.update_toast.blocked = None;
        self.update_toast.leaves_at = None;
        self.update_toast.dismiss(&phase);
        #[cfg(target_os = "macos")]
        if let Some(updates) = &mut self.updates
            && let Some(hidden) = updates.dismiss()
        {
            self.update_toast.dismiss(&hidden);
        }
        self.refresh_update_toast();
    }
}

/// Follows the updater. True when the card must redraw.
pub fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    #[cfg(target_os = "macos")]
    if let Some(updates) = &mut app.updates {
        updates.poll(tx);
    }
    if app.update_toast.release() == Release::Checking {
        tx.wake_after(Duration::from_millis(100));
    }
    let before = app.update_toast.shown.as_ref().map(Phase::step);
    let mut changed = app.refresh_update_toast();
    if app.update_toast.shown == Some(Phase::Current) {
        let at = *app.update_toast.leaves_at.get_or_insert(clock + CURRENT_FOR);
        if at <= clock {
            app.dismiss_update();
            changed = true;
        } else {
            tx.wake_at(at);
        }
    }
    // Rune lands changes that no input caused at once; a card arriving should be seen to.
    if before != app.update_toast.shown.as_ref().map(Phase::step) {
        tx.animated();
    }
    changed
}

/// A light that crosses its parent, a `width` points wide band every `period` seconds. The
/// parent clips it.
fn sheen(width: f32, travel: f32, period: f64, strength: f32) -> El {
    let light = Color::WHITE.alpha(strength);
    let clear = Color::WHITE.alpha(0.0);
    el().absolute(0.0, 0.0).w(width).h_full().inert().a11y_hidden()
        .fill(clear)
        .linear_gradient(std::f32::consts::FRAC_PI_2, [(0.0, clear), (0.5, light), (1.0, clear)])
        .looping(LoopSpec::slide(period, [-1.2, 0.0], [travel / width + 0.2, 0.0]).easing(Easing::EASE_IN_OUT))
}

/// The accent button, with a slow light across it: the one thing to press.
fn shiny(t: &Theme, key: &str, text: &str) -> El {
    // On a pale accent (mono in dark) white light would vanish.
    let strength = if t.accent_fg == Color::WHITE { 0.28 } else { 0.75 };
    accent_shell(t, row().key(key.to_owned()).h(30.0).px(14.0).radius(10.0).continuous_corners().items_center().justify_center())
        .child(el().absolute(0.0, 0.0).w_full().h_full().radius(10.0).continuous_corners().clip_rounded(10.0).inert().a11y_hidden()
            .child(sheen(44.0, 170.0, 2.8, strength)))
        .child(label(text.to_owned(), ty::MEDIUM, t.accent_fg))
}

/// The glossy accent tile at the card's left, or a spinning ring while work is under way.
fn badge(t: &Theme, phase: &Phase) -> El {
    let tile = el().key(format!("updates/badge/{}", phase.step())).size(36.0, 36.0).radius(11.0).continuous_corners().center().a11y_hidden();
    let ring = || icon("loader-ring", 18.0, t.accent).looping(LoopSpec::rotation(0.85).essential(true));
    let soft = |tint: Color| tint.alpha(if t.dark { 0.16 } else { 0.09 });
    match phase {
        Phase::Checking | Phase::Working { .. } | Phase::Restarting { .. } => tile.fill(soft(t.accent)).child(ring()),
        Phase::Offer { .. } => gloss(t, t.accent_fill, tile).child(icon("arrow-down", 18.0, t.accent_fg)),
        Phase::Ready { .. } => gloss(t, t.accent_fill, tile).child(icon("check", 18.0, t.accent_fg)),
        Phase::Current => tile.fill(soft(t.success)).child(icon("check", 18.0, t.success)),
        Phase::Failed { .. } => tile.fill(soft(t.destructive)).child(icon("alert-circle", 18.0, t.destructive)),
    }
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / 1_000_000.0
}

fn fraction(work: Work) -> Option<f32> {
    match work {
        Work::Downloading { done, total } if total > 0 => Some((done as f64 / total as f64).clamp(0.0, 1.0) as f32),
        _ => None,
    }
}

/// The download's track: an accent fill at its real share with light running along it, or a
/// segment sweeping across while there is nothing to count.
fn progress(t: &Theme, work: Work) -> El {
    const H: f32 = 6.0;
    let width = WIDTH - 2.0 * PAD;
    let track = el().key("updates/progress").w(width).h(H).radius(H / 2.0).clip_rounded(H / 2.0)
        .fill(t.ink.alpha(if t.dark { 0.10 } else { 0.08 })).role("progressbar").label("Update progress");
    let strength = if t.accent_fg == Color::WHITE { 0.5 } else { 0.9 };
    match fraction(work) {
        Some(share) => track.range_value(f64::from(share) * 100.0, 0.0, 100.0)
            .child(el().key("updates/progress/fill").h(H).radius(H / 2.0).clip_rounded(H / 2.0)
                .fill(t.accent_fill)
                .animated_width((width * share).max(H), rune::Spring::new(0.35, 0.0))
                .child(sheen(90.0, width * share, 1.6, strength))),
        None => track.child(el().key("updates/progress/sweep").absolute(0.0, 0.0).w(width * 0.36).h(H).radius(H / 2.0)
            .fill(t.accent_fill)
            .looping(LoopSpec::slide(1.3, [-1.0, 0.0], [1.0 / 0.36, 0.0]).essential(true))),
    }
}

fn words(phase: &Phase, blocked: Option<&str>) -> (String, String) {
    match phase {
        Phase::Checking => ("Checking for updates".into(), "Asking GitHub for the latest release…".into()),
        Phase::Current => ("You’re up to date".into(), concat!("Sheet ", env!("CARGO_PKG_VERSION"), " is the latest version.").into()),
        Phase::Offer { version, .. } => (format!("Sheet {version} is available"), concat!("You have ", env!("CARGO_PKG_VERSION"), ".").into()),
        Phase::Working { version, work } => (format!("Updating to Sheet {version}"), match *work {
            Work::Starting => "Starting the download…".into(),
            Work::Downloading { done, total } if total > 0 => format!("{:.1} of {:.1} MB", megabytes(done), megabytes(total)),
            Work::Downloading { .. } => "Downloading…".into(),
            Work::Unpacking => "Verifying and unpacking…".into(),
        }),
        Phase::Ready { version } => (format!("Sheet {version} is ready"), blocked.unwrap_or("Restart now, or it installs when you quit.").to_owned()),
        Phase::Restarting { version } => (format!("Restarting into Sheet {version}"), "Back in a moment…".into()),
        Phase::Failed { title, detail } => ((*title).into(), detail.clone()),
    }
}

/// The card, over everything including Settings, which stays usable under it.
pub fn view(app: &App, t: &Theme) -> Option<El> {
    if app.onboarding.is_some() {
        return None;
    }
    let toast = &app.update_toast;
    let phase = toast.shown.as_ref()?;
    let (title, detail) = words(phase, toast.blocked.as_deref());
    let detail_ink = if toast.blocked.is_some() && matches!(phase, Phase::Ready { .. }) { t.destructive } else { t.muted_fg };
    let share = match phase {
        Phase::Working { work, .. } => fraction(*work).map(|share| label(format!("{:.0}%", share * 100.0), ty::MONO_SM, t.ink).key("updates/percent")),
        _ => None,
    };
    let close = (!matches!(phase, Phase::Restarting { .. })).then(|| {
        el().key("updates/close").size(22.0, 22.0).radius(7.0).center().self_start().focusable(true).felt()
            .hover(t.hover).press_scale(mo::PRESS).motion(mo::HOVER).label("Dismiss").help("Dismiss")
            .child(icon("close", 11.0, t.muted_fg)).on_press(App::dismiss_update)
    });
    let head = row().w_full().gap(11.0).items_center()
        .child(badge(t, phase))
        .child(col().key(format!("updates/words/{}", phase.step())).grow(1.0).min_w(0.0).gap(2.0)
            .child(label(title, ty::MEDIUM, t.ink).truncate())
            .child(label(detail, ty::SM, detail_ink).w_full().wrap()))
        .children(share)
        .children(close);
    let actions = |buttons: Vec<El>| row().key(format!("updates/actions/{}", phase.step())).w_full().justify_end().items_center().gap(8.0).children(buttons)
        .animated_changes().transition(Transition::opacity()).transition_motion(mo::ENTER, mo::FADE_OUT);
    let not_now = || ghost(t, "updates/later", "Not now").h(30.0).on_press(App::dismiss_update);
    let foot = match phase {
        Phase::Checking | Phase::Current | Phase::Restarting { .. } => None,
        Phase::Offer { page, .. } => {
            let text = if page.is_some() { "Download" } else { "Update now" };
            Some(actions(vec![not_now(), shiny(t, "updates/accept", text).on_press(App::accept_update)]))
        }
        Phase::Working { work, .. } => Some(progress(t, *work)),
        #[cfg(target_os = "macos")]
        Phase::Ready { .. } => Some(actions(vec![not_now(), shiny(t, "updates/restart", "Restart").on_press(App::restart_to_update)])),
        #[cfg(not(target_os = "macos"))]
        Phase::Ready { .. } => None,
        Phase::Failed { .. } => Some(actions(vec![
            ghost(t, "updates/manual", "Download").h(30.0).on_press(|_: &mut App, tx: &mut Tx| {
                if let Err(error) = tx.open_url(RELEASES_PAGE) {
                    eprintln!("sheet: could not open {RELEASES_PAGE} ({error:?})");
                }
            }),
            shiny(t, "updates/retry", "Try again").on_press(App::retry_update),
        ])),
    };
    let lift = |y: f32, blur: f32, alpha: f32| rune::Shadow { x: 0.0, y, blur, spread: -blur / 4.0, color: Color::BLACK.alpha(alpha), inset: false };
    let card = frosted_sheet(t, col().key("updates/toast"), 18.0, 0.9)
        .fill(if t.dark { t.float } else { t.surface }.alpha(if t.vibrancy { 0.92 } else { 1.0 }))
        .shadow_outside()
        .box_shadow(lift(2.0, 8.0, if t.dark { 0.4 } else { 0.1 }))
        .box_shadow(lift(18.0, 48.0, if t.dark { 0.6 } else { 0.24 }))
        .w(WIDTH).padding(PAD).gap(13.0)
        .role("status").live_region(LiveRegion::Polite)
        // A press on the card itself never reaches the canvas or closes Settings under it.
        .on_press(|_: &mut App| {})
        .child(head)
        .children(foot)
        .animated_changes()
        .transition(Transition::offset(0.0, 18.0).combined(Transition::scale(0.95)).combined(Transition::opacity()))
        .transition_motion(rune::Spring::new(0.42, 0.18), mo::EXIT);
    Some(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("1.10.0", "1.9.9"));
        assert!(!newer("1.2.0", "1.2.0"));
        assert!(!newer("", "0.1.0"));
    }

    #[test]
    fn launch_checks_stay_quiet_unless_a_release_is_out() {
        let mut app = App::init_at(":memory:".into(), true);
        for quiet in [Release::Checking, Release::Current, Release::Failed("offline".into())] {
            *app.update_toast.release.lock().expect("release") = quiet;
            app.refresh_update_toast();
            assert_eq!(app.update_toast.shown(), None);
        }
        *app.update_toast.release.lock().expect("release") = Release::Available { version: "99.0.0".into(), page: RELEASES_PAGE.into() };
        assert!(app.refresh_update_toast());
        app.dismiss_update();
        assert_eq!(app.update_toast.shown(), None, "not now");
        *app.update_toast.release.lock().expect("release") = Release::Available { version: "99.0.1".into(), page: RELEASES_PAGE.into() };
        assert!(app.refresh_update_toast(), "a newer release asks again");
    }

    #[test]
    fn up_to_date_leaves_on_its_own() {
        let mut app = App::init_at(":memory:".into(), true);
        app.update_toast.asked = true;
        *app.update_toast.release.lock().expect("release") = Release::Current;
        let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        for (clock, shown) in [(1.0, true), (4.0, true), (5.1, false), (9.0, false)] {
            rt.update(|app, tx| {
                poll(app, clock, tx);
            });
            assert_eq!(rt.state.update_toast.shown().is_some(), shown, "at {clock}s");
        }
    }
}
