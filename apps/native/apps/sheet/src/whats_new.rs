//! Release highlights live in the binary, so the installed version is always
//! the one described, including on an offline first launch.
use rune::{Color, El, Key, KeyEvent, Pixels, ScrollSpec, SurfaceFit, TextStyle, Transition, Tx, col, el, row};
use std::sync::OnceLock;

use crate::icons::icon;
use crate::settings::Prefs;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, icon_button, import_modal, label, primary};
use crate::{App, Screen};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASE: &str = concat!("https://github.com/DeepanshuMishraa/sheet/releases/tag/v", env!("CARGO_PKG_VERSION"));

struct Note {
    icon: &'static str,
    title: &'static str,
    detail: &'static str,
}

fn highlights() -> Vec<Note> {
    include!(concat!(env!("OUT_DIR"), "/release_notes.rs"))
}

#[derive(Default, PartialEq, Eq)]
pub(crate) enum Dialog {
    Pending,
    Visible,
    #[default]
    Closed,
}

impl Dialog {
    pub fn startup(prefs: &Prefs, interactive: bool) -> Self {
        if interactive && !prefs.seen_releases.contains(VERSION) && !highlights().is_empty() {
            Self::Pending
        } else {
            Self::Closed
        }
    }
}

pub(crate) fn poll(app: &mut App) -> bool {
    if app.whats_new != Dialog::Pending
        || app.onboarding.is_some()
        || app.git_tour.is_some()
        || app.settings.is_some()
        || app.menu.is_some()
        || app.palette.is_some()
        || app.figma_import.is_importing()
        || app.new_branch.is_some()
        || app.pairing.shown()
        || !matches!(&app.screen, Screen::Home(h) if h.confirm_delete.is_none())
    {
        return false;
    }
    open(app);
    true
}

fn open(app: &mut App) {
    app.whats_new = Dialog::Visible;
    if !app.prefs.seen_releases.contains(VERSION) {
        app.set_prefs(|prefs| {
            prefs.seen_releases.insert(VERSION.into());
        });
    }
}

fn dismiss(app: &mut App) {
    app.whats_new = Dialog::Closed;
}

pub(crate) fn key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Escape || (ev.key == Key::Enter && tx.focused() != Some("release/link")) {
        dismiss(app);
        return true;
    }
    false
}

pub(crate) fn about(t: &Theme) -> Option<El> {
    (!highlights().is_empty()).then(|| {
        row()
            .key("settings/whats-new")
            .w_full()
            .h(46.)
            .gap(9.)
            .items_center()
            .focusable(true)
            .label(tr!("What’s new"))
            .hover_group_pointer()
            .felt()
            .press_scale(0.99)
            .child(icon("sparkles", 16., t.selection))
            .child(label(tr!("What’s new"), ty::MEDIUM, t.ink).grow(1.))
            .child(label(format!("Sheet {VERSION}"), ty::SM, t.muted_fg))
            .child(icon("chevron-right", 14., t.muted_fg).group_color(t.ink))
            .on_press(open)
    })
}

fn enter(el: El, delay: f32) -> El {
    el.transition(Transition::offset(0., 5.).combined(Transition::opacity()))
        .transition_motion(mo::ENTER, rune::Anim::INSTANT)
        .enter_delay(delay)
        .enter_in_instant()
}

fn illustration(dark: bool) -> Option<&'static Pixels> {
    static ART: [OnceLock<Option<Pixels>>; 2] = [const { OnceLock::new() }; 2];
    ART[dark as usize]
        .get_or_init(|| {
            let bytes: &[u8] = if dark {
                include_bytes!("../../../../site/public/art/moonlight.webp")
            } else {
                include_bytes!("../../../../site/public/art/meadow.webp")
            };
            let image = image::load_from_memory(bytes).ok()?.into_rgba8();
            Some(Pixels::from_rgba(image.width(), image.height(), image.into_raw()))
        })
        .as_ref()
}

fn hero(t: &Theme, width: f32, height: f32) -> El {
    let title = tr!("What’s new");
    let caption = label(format!("Sheet {VERSION}"), TextStyle { weight: 540., ..ty::MEDIUM }, t.muted_fg);
    let heading = label(title, TextStyle { size: 32., ..ty::HEADING }.tracking(-1.), t.ink).role("heading");
    let close =
        icon_button(t, "release/close", "close", tr!("Close  Esc")).label(tr!("Close")).radius(14.).on_press(dismiss);
    if height < 100. {
        return row()
            .w_full()
            .px(22.)
            .h(height)
            .items_center()
            .gap(10.)
            .child(label(title, ty::HEADING, t.ink).role("heading"))
            .child(caption)
            .child(el().grow(1.))
            .child(close);
    }
    let mut hero = el().size(width, height).key("release/art").center().fill(t.surface_2);
    if let Some(pixels) = illustration(t.dark) {
        hero = hero.pixels_fit(pixels, SurfaceFit::Fill);
    }
    hero.child(
        col()
            .items_center()
            .gap(6.)
            .pb(10.)
            .child(enter(heading.key("release/title"), 0.025))
            .child(enter(caption.key("release/version"), 0.055)),
    )
    .child(close.absolute(width - 38., 10.))
}

fn entry(t: &Theme, note: Note, i: usize) -> El {
    let tint = Color::srgb(match note.icon {
        "layers" => 0x407bf8,
        "sparkles" => 0xa16bf1,
        "component" => 0xf18643,
        "play" => 0x13a980,
        "undo" => 0xd85b92,
        _ => 0x488dc9,
    });
    let glyph = el()
        .size(32., 32.)
        .radius(10.)
        .continuous_corners()
        .center()
        .a11y_hidden()
        .fill(tint.alpha(if t.dark { 0.17 } else { 0.105 }))
        .child(icon(note.icon, 17., tint));
    enter(
        row().key(format!("release/entry/{i}")).w_full().items_center().gap(13.).child(glyph).child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(3.)
                .child(label(note.title, TextStyle { size: 14., weight: 570., ..ty::MEDIUM }, t.ink).w_full().wrap())
                .child(label(note.detail, TextStyle { size: 13., ..ty::SM }, t.muted_fg).w_full().wrap()),
        ),
        0.045 + (i.min(5) as f32) * 0.024,
    )
}

pub(crate) fn view(t: &Theme, (w, h): (f32, f32)) -> El {
    let width = (w - 32.).clamp(320., 494.);
    let height = (h - 36.).clamp(300., 644.);
    let cover = if height < 498. { 66. } else { (width / 2.5).min(height * 0.32) };
    let (inset, gap) = if height < 620. { (16., 13.) } else { (21., 17.) };
    let items = highlights().into_iter().enumerate().map(|(i, note)| entry(t, note, i));
    let list = col()
        .key("release/scroll")
        .w_full()
        .max_h(height - cover - 68.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(9.)
        .child(col().w_full().px(26.).py(inset).gap(gap).children(items));
    let link = row()
        .key("release/link")
        .focusable(true)
        .label(tr!("Full release notes"))
        .items_center()
        .gap(5.)
        .px(6.)
        .h(30.)
        .radius(8.)
        .hover(t.hover)
        .hover_group_pointer()
        .felt()
        .press_scale(mo::PRESS)
        .child(label(tr!("Full release notes"), ty::SM, t.muted_fg).group_color(t.ink))
        .child(icon("arrow-up-right", 13., t.muted_fg).group_color(t.ink))
        .on_press(|app: &mut App, tx: &mut Tx| {
            if tx.open_url_then(RELEASE, |app: &mut App, result, _| {
                if result.is_err() {
                    release_notes_failed(app);
                }
            }).is_err() {
                release_notes_failed(app);
            }
        });
    let footer = row().w_full().h(67.).pl(20.).pr(24.).items_center().justify_between().child(link).child(
        primary(t, "release/done", tr!("Continue"))
            .label(tr!("Continue"))
            .h(34.)
            .min_w(106.)
            .radius(11.)
            .on_press(dismiss),
    );
    let body = col()
        .w(width)
        .fill(t.surface)
        .animated_changes()
        .child(hero(t, width, cover))
        .child(list)
        .child(el().w_full().h(1.).fill(t.line))
        .child(footer);
    import_modal(t, "release", body, dismiss)
        .role("dialog")
        .label(tr!("What’s new in Sheet {{0}}", VERSION))
        .modal(true, dismiss)
}

fn release_notes_failed(app: &mut App) {
    dismiss(app);
    app.show_error(tr!("Open {{0}} in your browser to read the release notes.", RELEASE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Section;

    #[test]
    fn only_the_embedded_version_is_marked_seen_after_startup_dialogs_close() {
        if highlights().is_empty() {
            return;
        }
        let tmp = tempfile::tempdir().expect("settings");
        let path = tmp.path().join("sheet.db");
        let mut app = App::init_at(path.clone(), true);
        app.prefs.seen_releases.insert("0.1.0".into());
        assert!(Dialog::startup(&app.prefs, false) == Dialog::Closed);
        app.whats_new = Dialog::startup(&app.prefs, true);
        app.open_git_tour();
        assert!(!poll(&mut app));
        assert!(!app.prefs.seen_releases.contains(VERSION));
        app.git_tour = None;
        app.open_settings();
        assert!(!poll(&mut app));
        app.settings = None;
        assert!(poll(&mut app));
        assert!(!poll(&mut app));
        assert!(app.whats_new == Dialog::Visible);
        drop(app);
        let reopened = App::init_at(path, true);
        assert!(reopened.prefs.seen_releases.contains("0.1.0"));
        assert!(reopened.prefs.seen_releases.contains(VERSION));
        assert!(Dialog::startup(&reopened.prefs, true) == Dialog::Closed);
    }

    #[test]
    fn about_reopens_the_dialog_and_escape_returns_to_the_same_section() {
        if highlights().is_empty() {
            return;
        }
        let mut app = App::init_at(":memory:".into(), true);
        app.open_settings();
        app.settings.as_mut().expect("settings").section = Section::Updates;
        let mut rt = rune::Runtime::new(app, crate::view, (1200., 812.), rune::Env::default());
        rt.on_key = Some(crate::on_key);
        rt.frame(0.);
        rt.click("settings/whats-new");
        rt.frame(0.35);
        assert!(rt.find("release/done").is_some());
        rt.key(KeyEvent { key: Key::Escape, mods: Default::default() });
        rt.frame(0.75);
        assert!(rt.state.whats_new == Dialog::Closed);
        assert_eq!(rt.state.settings.as_ref().expect("about").section, Section::Updates);
        rt.click("settings/whats-new");
        rt.frame(1.1);
        rt.click("release/done");
        assert!(rt.state.whats_new == Dialog::Closed);
    }

    #[test]
    fn both_appearances_keep_dismissal_and_release_link_visible_at_every_scale() {
        if highlights().is_empty() {
            return;
        }
        for (dark, scale) in [(false, 1.), (true, 1.5)] {
            let mut app = App::init_at(":memory:".into(), true);
            app.whats_new = Dialog::Visible;
            app.prefs.ui_scale = scale;
            let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::new(dark, 1.));
            rt.set_system_reduced_motion(true);
            rt.frame(0.);
            for key in ["release/close", "release/link", "release/done"] {
                let (x, y) = rt.find(key).expect("reachable action");
                assert!(x > 0. && x < 960. && y > 0. && y < 620., "{key} at {x},{y}");
            }
            rt.click("release/close");
            assert!(rt.state.whats_new == Dialog::Closed);
        }
    }
}
