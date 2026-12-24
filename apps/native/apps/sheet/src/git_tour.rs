//! Introduces Git version control, once after the update that brings it. One small design
//! stays on stage while the breadcrumb above it points at the part each step is about.

use std::time::Duration;
use rune::time::Instant;

use rune::{Color, El, Key, KeyEvent, Spring, Transition, Tx, col, el, row};

use crate::App;
use crate::icons::icon;
use crate::onboarding::poster;
use crate::sound::Cue;
use crate::theme::{Theme, elevation, mo, ty};
use crate::widgets::{Felt, blank_canvas, label, modal, primary, secondary, tick, uncommitted_dot};

const WIDTH: f32 = 560.;
const STAGE: f32 = 272.;
/// The words and buttons under the stage.
const WORDS: f32 = 186.;
/// How long a step rests before it shows its change.
const BEAT: Duration = Duration::from_millis(1100);
const GLIDE: Spring = Spring::new(0.5, 0.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Intro,
    Project,
    Branch,
    Commit,
    History,
}

impl Step {
    const ALL: [Self; 5] = [Self::Intro, Self::Project, Self::Branch, Self::Commit, Self::History];

    fn title(self) -> &'static str {
        match self {
            Self::Intro => tr!("Introducing version control"),
            Self::Project => tr!("Start with a project folder"),
            Self::Branch => tr!("Try an idea on a branch"),
            Self::Commit => tr!("Commit what you want to keep"),
            Self::History => tr!("Go back whenever you like"),
        }
    }

    fn body(self) -> &'static str {
        match self {
            Self::Intro => tr!("Your designs can now live beside your code, with Git keeping their history. Branch, compare and restore a design the way you do code."),
            Self::Project => tr!("Choose Open Folder… and pick the folder you’re building in. Sheet saves each design as readable files in its designs folder."),
            Self::Branch => tr!("Click the branch at the top to switch, or to start a new one. Once committed, each branch keeps its own version of the design."),
            Self::Commit => tr!("A dot marks changes you haven’t committed. They follow you between branches until you do. Commit from your terminal, Git app or agent."),
            Self::History => tr!("History lists every commit that changed the design. Compare any of them, or restore one. Versions saved in earlier releases aren’t listed."),
        }
    }

    fn at(self) -> usize {
        self as usize
    }
}

pub struct Tour {
    step: Step,
    /// Whether the step's change has happened: switched, committed or restored.
    changed: bool,
    /// When the step appeared; `None` until the first poll, and once its change is settled.
    since: Option<Instant>,
    waiting: bool,
}

impl Tour {
    pub fn new() -> Self {
        Self::at(Step::Intro, false)
    }

    pub fn at(step: Step, changed: bool) -> Self {
        Self { step, changed, since: None, waiting: !changed }
    }

    /// The branch on stage: the idea, or main.
    fn idea(&self) -> bool {
        match self.step {
            Step::Intro | Step::Project => false,
            Step::Branch => self.changed,
            Step::Commit | Step::History => true,
        }
    }

    /// Whether the design shows its new look.
    fn new_look(&self) -> bool {
        self.idea() && !(self.step == Step::History && self.changed)
    }

    fn uncommitted(&self) -> bool {
        match self.step {
            Step::Commit => !self.changed,
            Step::History => self.changed,
            _ => false,
        }
    }
}

impl App {
    pub fn open_git_tour(&mut self) {
        if self.git_tour.is_none() && self.onboarding.is_none() {
            self.menu = None;
            self.palette = None;
            self.git_tour = Some(Tour::new());
        }
    }

    fn git_tour_step(&mut self, step: Step, tx: &mut Tx) {
        if let Some(tour) = self.git_tour.as_mut().filter(|t| t.step != step) {
            *tour = Tour::at(step, false);
            tick(tx);
            self.cue(Cue::Step);
        }
    }

    fn git_tour_move(&mut self, forward: bool, tx: &mut Tx) {
        let Some(at) = self.git_tour.as_ref().map(|t| t.step.at()) else { return };
        let to = if forward { Some(at + 1) } else { at.checked_sub(1) };
        if let Some(step) = to.and_then(|i| Step::ALL.get(i)) {
            self.git_tour_step(*step, tx);
        }
    }

    fn git_tour_show(&mut self, changed: bool, tx: &mut Tx) {
        if let Some(tour) = &mut self.git_tour {
            tour.waiting = false;
            if tour.changed != changed {
                tour.changed = changed;
                tick(tx);
            }
        }
    }
}

/// People who already use Sheet see it at launch; a first launch has the welcome instead.
pub fn due(prefs: &crate::settings::Prefs) -> bool {
    prefs.onboarded && !prefs.git_tour_seen
}

/// Remembers the tour as soon as it shows, so quitting halfway never brings it back.
pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    if s.git_tour.is_none() || s.onboarding.is_some() {
        return false;
    }
    if !s.prefs.git_tour_seen {
        s.set_prefs(|p| p.git_tour_seen = true);
    }
    let headless = s.headless;
    let Some(tour) = s.git_tour.as_mut().filter(|t| t.waiting && !headless) else { return false };
    let rest = BEAT.saturating_sub(tour.since.get_or_insert_with(Instant::now).elapsed());
    if rest.is_zero() {
        tour.waiting = false;
        tour.changed = true;
        return true;
    }
    tx.wake_after(rest);
    false
}

pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(tour) = &s.git_tour else { return false };
    match ev.key {
        Key::Escape => s.git_tour = None,
        Key::Enter if tour.step == Step::History => s.git_tour = None,
        Key::Enter | Key::Right => s.git_tour_move(true, tx),
        Key::Left => s.git_tour_move(false, tx),
        _ => {}
    }
    true
}

fn enter(e: El, delay: f32) -> El {
    e.transition(Transition::opacity().combined(Transition::offset(0., 8.)))
        .transition_motion(rune::Curve::tween(0.34, mo::OUT), mo::FADE_OUT)
        .enter_delay(delay)
}

/// A small floating panel on the stage.
fn panel(t: &Theme, w: f32) -> El {
    let [_, _, ambient] = elevation(t);
    col().w(w).padding(12.).radius(12.).continuous_corners().fill(if t.dark { t.surface_2 } else { t.surface }).border(1., t.edge).box_shadow(ambient)
}

/// The editor's own path, with the part this step is about lit.
fn path(t: &Theme, tour: &Tour) -> El {
    let part = |key: &str, lit: bool, content: Vec<El>| {
        row().key(format!("git-tour/path/{key}")).h(24.).px(8.).gap(5.).radius(12.).continuous_corners().items_center()
            .fill(if lit { t.hover } else { Color::TRANSPARENT }).motion(mo::HOVER).children(content)
    };
    let ink = |lit: bool| if lit { t.ink } else { t.muted_fg };
    let slash = || label("/", ty::MEDIUM, t.muted_fg.alpha(0.5));
    let (project, design, branch) = (tour.step == Step::Project, matches!(tour.step, Step::Commit | Step::History), tour.step == Step::Branch);
    let name = if tour.idea() { "new-look" } else { "main" };
    let mut title = vec![label(tr!("Poster"), ty::MEDIUM, ink(design))];
    if tour.uncommitted() {
        title.push(uncommitted_dot(t).key("git-tour/dot").transition(Transition::scale(0.4).combined(Transition::opacity())).transition_motion(mo::ENTER, mo::EXIT));
    }
    row().key("git-tour/path").h(32.).px(4.).gap(3.).items_center().radius(16.).continuous_corners()
        .fill(if t.dark { t.surface_2 } else { t.surface }).border(1., t.edge)
        .child(part("project", project, vec![label("studio", ty::MEDIUM, ink(project))]))
        .child(slash())
        .child(part("design", design, title))
        .child(slash())
        .child(part("branch", branch, vec![icon("branch", 13., ink(branch)), label(name, ty::MEDIUM, ink(branch))]))
}

/// Both looks stay mounted, one exactly over the other. Only the top one fades, so a switch
/// never dims, and the design never leaves the stage.
fn design(tour: &Tour) -> El {
    let fan = tour.step == Step::Intro;
    let (w, h) = poster::size();
    let x = match tour.step {
        Step::Intro | Step::Branch => 0.,
        _ => -124.,
    };
    let card = |key: &str, new_look: bool, side: f32| {
        poster::art(new_look).key(format!("git-tour/design/{key}")).absolute(0., 0.)
            .offset(if fan { side * 46. } else { 0. }, 0.).motion(GLIDE)
    };
    el().key("git-tour/design").size(w, h).offset(x, 0.).motion(GLIDE)
        .child(card("new", true, 1.))
        .child(card("main", false, -1.).opacity(if tour.new_look() { 0. } else { 1. }).opacity_motion(rune::Curve::tween(0.32, mo::OUT)))
}

fn files(t: &Theme) -> El {
    let line = |depth: f32, glyph: &'static str, name: &'static str, lit: bool| {
        let ink = if lit { t.ink } else { t.muted_fg };
        row().w_full().h(26.).pl(8. + depth * 16.).pr(8.).gap(7.).items_center().radius(7.)
            .fill(if lit { t.hover } else { Color::TRANSPARENT })
            .child(icon(glyph, 13., ink)).child(label(name, ty::SM, ink))
    };
    panel(t, 212.).padding(8.)
        .child(line(0., "folder-open", "studio", false))
        .child(line(1., "folder", "src", false))
        .child(line(1., "folder-open", "designs", false))
        .child(line(2., "folder", "poster", true))
}

fn terminal(t: &Theme, committed: bool) -> El {
    let line = |text: &'static str| {
        row().h(20.).gap(7.).items_center().child(label("$", ty::MONO_XS, t.muted_fg.alpha(0.6))).child(label(text, ty::MONO_XS, t.ink))
    };
    let done = committed.then(|| {
        row().key("git-tour/committed").gap(6.).items_center()
            .child(icon("check", 12., t.success)).child(label(tr!("Kept on new-look"), ty::SM, t.muted_fg))
            .transition(Transition::opacity().combined(Transition::offset(0., 4.))).transition_motion(mo::ENTER, mo::EXIT)
    });
    panel(t, 236.).child(line("git add designs")).child(line("git commit -m \"New look\"")).child(row().h(24.).items_center().children(done))
}

fn timeline(t: &Theme, restored: bool) -> El {
    let entry = |key: &'static str, title: &'static str, meta: &'static str, on: bool, last: bool| {
        row().key(format!("git-tour/commit/{key}")).w_full().h(46.).px(8.).gap(10.).radius(8.).items_center()
            .fill(if on { t.hover } else { Color::TRANSPARENT })
            .hover(t.hover).role("button").label(tr!("Show {{0}}", title)).focusable(true).felt().motion(mo::HOVER)
            .on_press(move |s: &mut App, tx: &mut Tx| s.git_tour_show(last, tx))
            .child(el().size(9., 9.).radius(5.).border(1.5, if on { t.accent } else { t.muted_fg.alpha(0.6) }).fill(if on { t.accent } else { Color::TRANSPARENT }).motion(mo::HOVER))
            .child(col().grow(1.).gap(1.).child(label(title, ty::MEDIUM, t.ink)).child(label(meta, ty::XS, t.muted_fg)))
    };
    panel(t, 222.).padding(6.).gap(2.)
        .child(entry("new", tr!("New look"), tr!("Just now"), !restored, false))
        .child(entry("first", tr!("First poster"), tr!("Yesterday"), restored, true))
}

fn branches(t: &Theme, idea: bool) -> El {
    let pick = |name: &'static str, to: bool| {
        let on = idea == to;
        let ink = if on { t.ink } else { t.muted_fg };
        row().key(format!("git-tour/branch/{name}")).h(28.).px(11.).gap(6.).radius(9.).continuous_corners().items_center()
            .role("radio").checked(on).label(name).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
            .fill(if on { t.hover } else { Color::TRANSPARENT }).hover(t.hover)
            .child(icon("branch", 13., ink)).child(label(name, ty::MEDIUM, ink))
            .on_press(move |s: &mut App, tx: &mut Tx| s.git_tour_show(to, tx))
    };
    panel(t, 132.).padding(5.).gap(2.).role("radiogroup").label(tr!("Example branch")).child(pick("main", false)).child(pick("new-look", true))
}

fn stage(t: &Theme, tour: &Tour, width: f32, height: f32) -> El {
    let beside = match tour.step {
        Step::Intro => None,
        Step::Project => Some((files(t), 212.)),
        Step::Branch => Some((branches(t, tour.idea()), 132.)),
        Step::Commit => Some((terminal(t, tour.changed), 236.)),
        Step::History => Some((timeline(t, tour.changed), 222.)),
    };
    let (w, h) = poster::size();
    let left = (width - w) / 2.;
    let beside = beside.map(|(card, wide)| {
        // Next to the design, which moves aside for the wider panels.
        let x = if tour.step == Step::Branch { left + w + 28. } else { left - 124. + w + 28. };
        let x = x.min(width - wide - 16.);
        enter(col().key(format!("git-tour/beside/{:?}", tour.step)).absolute(x, 58.).h(h).justify_center().child(card), 0.08)
    });
    el().key("git-tour/stage").size(width, height).clip_rounded(0.)
        .child(blank_canvas(t).absolute(0., 0.))
        .child(row().absolute(0., 14.).w_full().justify_center().child(path(t, tour)))
        .child(design(tour).absolute(left, 58.))
        .children(beside)
}

fn dots(t: &Theme, at: Step) -> El {
    row().items_center().role("group").label(tr!("Tour progress")).children(Step::ALL.map(|step| {
        let on = step == at;
        el().key(format!("git-tour/step/{step:?}")).size(if on { 24. } else { 14. }, 28.).center().focusable(true).role("button")
            .label(step.title()).a11y_selected(on).motion(Spring::new(0.26, 0.))
            .child(el().w(if on { 16. } else { 6. }).h(6.).radius(3.).fill(if on { t.ink } else { t.ink.alpha(0.2) }).motion(Spring::new(0.26, 0.)))
            .on_press(move |s: &mut App, tx: &mut Tx| s.git_tour_step(step, tx))
    }))
}

pub fn view(app: &App, t: &Theme, tour: &Tour, (window_w, window_h): (f32, f32)) -> El {
    let close = |s: &mut App| s.git_tour = None;
    let width = WIDTH.min(window_w - 32.);
    // A short window, or a large interface size, keeps the words and drops the picture.
    let picture = window_h >= STAGE + WORDS + 24.;
    let words = col().key(format!("git-tour/words/{:?}", tour.step)).w_full().gap(8.)
        .child(enter(label(tour.step.title(), ty::HEADING, t.ink), 0.08))
        .child(enter(label(tour.step.body(), rune::TextStyle { weight: 400., ..ty::MEDIUM }, t.muted_fg).wrap().w_full(), 0.11));
    let last = tour.step == Step::History;
    let first = tour.step == Step::Intro;
    let mut actions = row().w_full().items_center().gap(8.).child(dots(t, tour.step)).child(el().grow(1.));
    actions = if first {
        actions.child(secondary(t, "git-tour/skip", tr!("Skip")).on_press(close))
    } else {
        actions.child(secondary(t, "git-tour/back", tr!("Back")).on_press(|s: &mut App, tx: &mut Tx| s.git_tour_move(false, tx)))
    };
    actions = if !last {
        let next = if first { tr!("Show me how") } else { tr!("Next") };
        actions.child(primary(t, "git-tour/next", next).on_press(|s: &mut App, tx: &mut Tx| s.git_tour_move(true, tx)))
    } else if crate::breadcrumb::checkout(app).0.is_none() {
        actions.child(secondary(t, "git-tour/done", tr!("Done")).on_press(close)).child(primary(t, "git-tour/open", tr!("Open Folder…")).on_press(|s: &mut App, tx: &mut Tx| {
            s.git_tour = None;
            crate::projects::open(s, tx);
        }))
    } else {
        actions.child(primary(t, "git-tour/done", tr!("Done")).on_press(close))
    };
    let content = col().w(width)
        .children(picture.then(|| stage(t, tour, width, STAGE)))
        .child(col().w_full().h(WORDS).padding(24.).child(words).child(el().grow(1.)).child(actions));
    // One stray click outside should not end a tour that shows once.
    modal(t, "git-tour", content, |_| {}).role("dialog").label(tr!("Introducing version control")).modal(false, close)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tour(app: App) -> rune::Runtime<App> {
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(|app, _, tx| poll(app, tx));
        rt.frame(0.);
        rt
    }

    fn key(rt: &mut rune::Runtime<App>, key: Key) {
        rt.key(KeyEvent { key, mods: Default::default() });
        rt.frame(0.1);
    }

    #[test]
    fn an_update_shows_the_tour_once_even_when_it_is_cut_short() {
        let dir = tempfile::tempdir().expect("directory");
        let path = dir.path().join("sheet.db");
        let launch = || App::init_at(path.clone(), true);
        assert!(!due(&launch().prefs), "a new installation gets the welcome first");
        launch().set_prefs(|p| p.onboarded = true);

        let mut app = launch();
        assert!(due(&app.prefs));
        app.open_git_tour();
        let mut rt = tour(app);
        rt.frame(0.1);
        assert!(rt.find("git-tour/next").is_some());
        drop(rt);
        assert!(!due(&launch().prefs), "quitting on the first step still counts");
    }

    #[test]
    fn every_step_is_reachable_and_the_last_one_closes() {
        let mut app = App::init_at(":memory:".into(), true);
        app.open_git_tour();
        let mut rt = tour(app);
        for step in &Step::ALL[1..] {
            rt.click("git-tour/next");
            rt.frame(0.1);
            assert_eq!(rt.state.git_tour.as_ref().expect("tour").step, *step);
        }
        assert!(rt.find("git-tour/next").is_none() && rt.find("git-tour/open").is_some());
        key(&mut rt, Key::Left);
        assert_eq!(rt.state.git_tour.as_ref().expect("tour").step, Step::Commit);
        key(&mut rt, Key::Right);
        key(&mut rt, Key::Enter);
        assert!(rt.state.git_tour.is_none());
        assert!(rt.state.tab_order.is_empty());
    }

    #[test]
    fn the_example_branches_and_commits_can_be_tried() {
        let mut app = App::init_at(":memory:".into(), true);
        app.git_tour = Some(Tour::at(Step::Branch, false));
        let mut rt = tour(app);
        let look = |rt: &rune::Runtime<App>| rt.state.git_tour.as_ref().expect("tour").new_look();
        rt.click("git-tour/branch/new-look");
        rt.frame(0.1);
        assert!(look(&rt));
        rt.click("git-tour/branch/main");
        rt.frame(0.1);
        assert!(!look(&rt));
        rt.update(|app, _| app.git_tour = Some(Tour::at(Step::History, false)));
        rt.frame(0.1);
        rt.click("git-tour/commit/first");
        rt.frame(0.1);
        assert!(!look(&rt) && rt.state.git_tour.as_ref().expect("tour").uncommitted());
    }

    #[test]
    fn the_buttons_stay_on_screen_at_every_interface_size() {
        for scale in [0.8, 1., 1.25, 1.5] {
            for step in Step::ALL {
                let mut app = App::init_at(":memory:".into(), true);
                app.prefs.ui_scale = scale;
                app.git_tour = Some(Tour::at(step, true));
                let mut rt = tour(app);
                rt.settle_all();
                for e in rt.elements() {
                    let Some(key) = e.key.as_deref().filter(|k| ["next", "done", "open", "back", "skip"].iter().any(|n| *k == format!("git-tour/{n}"))) else { continue };
                    let [x, y, w, h] = e.rect;
                    assert!(x >= 0. && y >= 0. && x + w <= 960. && y + h <= 620., "{key} at {scale}: {:?}", e.rect);
                }
            }
        }
    }
}
