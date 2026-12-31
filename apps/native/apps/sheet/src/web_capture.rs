//! Sheet Web Capture has a permanent home in About and a launch reminder on Home.

use std::process::{Child, Command, Stdio};

use rune::{El, Icon, Tx, col, row};

use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{action_toast, ghost, label, primary};
use crate::{App, Screen};

const STORE: &str = "https://chromewebstore.google.com/detail/sheet-web-capture/icmnokbonindkmpchfhdepkjoeahejjh";
const SNOOZE_MS: i64 = 3 * 24 * 60 * 60 * 1000;

#[derive(Default)]
pub enum Store {
    #[default]
    Ready,
    Opening(Child),
    Failed,
}

fn opened(app: &mut App) {
    app.web_capture_store = Store::Ready;
    if !app.prefs.web_capture_opened {
        app.set_prefs(|p| p.web_capture_opened = true);
    }
}

fn failed(app: &mut App, reason: impl std::fmt::Display) {
    eprintln!("Sheet could not open the Chrome Web Store ({reason}).");
    app.web_capture_store = Store::Failed;
}

fn install(app: &mut App, tx: &mut Tx) {
    if matches!(app.web_capture_store, Store::Opening(_)) { return; }
    // Rune reports success on Linux as soon as xdg-open starts. Its exit status can still fail.
    if cfg!(target_os = "linux") && !app.headless {
        launch_store(app, Command::new("xdg-open"));
        return;
    }
    if let Err(error) = tx.open_url_then(STORE, |app: &mut App, result, _| match result {
        Ok(()) => opened(app),
        Err(error) => failed(app, error),
    }) {
        failed(app, error);
    }
}

fn launch_store(app: &mut App, mut command: Command) {
    match command.arg(STORE).env_remove("XDG_ACTIVATION_TOKEN").env_remove("DESKTOP_STARTUP_ID")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    {
        Ok(child) => app.web_capture_store = Store::Opening(child),
        Err(error) => failed(app, error),
    }
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Store::Opening(child) = &mut app.web_capture_store else { return false };
    match child.try_wait() {
        Ok(None) => {
            tx.wake_after(std::time::Duration::from_millis(250));
            return false;
        }
        Ok(Some(status)) if status.success() => opened(app),
        Ok(Some(status)) => failed(app, status),
        Err(error) => failed(app, error),
    }
    true
}

fn details(t: &Theme, store: &Store) -> El {
    static STORE_ICON: Icon = Icon::svg("chrome-web-store", include_str!("../icons/chrome-web-store.svg"));
    let hint = match store {
        Store::Failed => label(tr!("Couldn’t open the Chrome Web Store. Try again."), ty::SM, t.destructive).role("alert"),
        Store::Opening(_) => label(tr!("Opening the Chrome Web Store…"), ty::SM, t.muted_fg),
        Store::Ready => label(tr!("Turn web pages into editable layers in Sheet."), ty::SM, t.muted_fg),
    };
    row().w_full().items_center().gap(12.0)
        .child(rune::icon(&STORE_ICON, 34.0).a11y_hidden())
        .child(col().grow(1.0).min_w(0.0).gap(3.0)
            .child(label(tr!("Sheet Web Capture for Chrome"), ty::MEDIUM, t.ink))
            .child(hint.wrap().w_full()))
}

fn install_button(t: &Theme, key: &str, store: &Store) -> El {
    primary(t, key, tr!("Install")).gap(5.0).pr(11.0)
        .child(icon("arrow-up-right", 13.0, t.accent_fg).a11y_hidden())
        .label(tr!("Install Sheet Web Capture")).help(tr!("Open the Chrome Web Store"))
        .disabled(matches!(store, Store::Opening(_))).on_press(install)
}

pub fn setting(t: &Theme, store: &Store) -> El {
    details(t, store).min_h(65.0).py(10.0)
        .child(install_button(t, "settings/chrome", store))
}

pub fn prompt(app: &App, t: &Theme, height: f32) -> Option<El> {
    #[cfg(not(target_arch = "wasm32"))]
    if app.whats_new == crate::whats_new::Dialog::Visible { return None; }
    if !app.web_capture_prompt_enabled || app.prefs.web_capture_opened
        || app.onboarding.is_some() || app.git_tour.is_some()
        || app.settings.is_some() || app.palette.is_some() || app.db.is_err()
        || !matches!(&app.screen, Screen::Home(home) if home.confirm_delete.is_none())
        || sheet_db::now_ms() < app.prefs.web_capture_snoozed_until_ms
    {
        return None;
    }
    let store = &app.web_capture_store;
    let actions = row().justify_end().items_center().gap(8.0)
        .child(ghost(t, "capture/later", tr!("Not now")).h(30.0)
            .on_press(|app: &mut App| app.set_prefs(|p| p.web_capture_snoozed_until_ms = sheet_db::now_ms() + SNOOZE_MS)))
        .child(install_button(t, "capture/install", store));
    // At high interface scales a second row would cover Home’s New design button.
    let card = if height < 600.0 {
        action_toast(t, row().items_center()).w(516.0).child(details(t, store).shrink()).child(actions)
    } else {
        action_toast(t, col()).child(details(t, store)).child(actions.w_full())
    };
    Some(card.key("capture/toast").enter_delay(mo::EXIT.logical_duration()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(dir: &std::path::Path) -> rune::Runtime<App> {
        let mut app = App::init_at(dir.join("sheet.db"), true);
        app.web_capture_prompt_enabled = true;
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        rt
    }

    #[test]
    fn successful_about_retry_clears_only_the_store_error() {
        let dir = tempfile::tempdir().expect("settings folder");
        let mut rt = launch(dir.path());
        rt.click("settings");
        rt.click("settings/nav/About");
        rt.update(|app, _| {
            app.set_prefs(|p| p.web_capture_opened = true);
            app.show_error("Unrelated error".into());
            failed(app, "no handler");
        });
        rt.frame(0.016);
        assert!(matches!(rt.state.web_capture_store, Store::Failed));
        rt.click("settings/chrome");
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(matches!(rt.state.web_capture_store, Store::Ready));
        assert_eq!(rt.state.settings.as_ref().expect("settings").messages, ["Unrelated error"]);
    }

    #[cfg(unix)]
    #[test]
    fn linux_launcher_must_exit_successfully_before_retiring_the_prompt() {
        let dir = tempfile::tempdir().expect("settings folder");
        let db = dir.path().join("sheet.db");
        let mut app = App::init_at(db.clone(), true);
        for (launcher, success) in [("false", false), ("true", true)] {
            launch_store(&mut app, Command::new(launcher));
            assert!(!app.prefs.web_capture_opened);
            let Store::Opening(child) = &mut app.web_capture_store else { panic!("launcher did not start") };
            child.wait().expect("launcher exit");
            assert!(poll(&mut app, &mut Tx::default()));
            assert_eq!(matches!(app.web_capture_store, Store::Failed), !success);
            assert_eq!(crate::settings::Prefs::load_at(&db.with_file_name("settings.json")).web_capture_opened, success);
        }
    }

    #[test]
    fn reminder_waits_for_the_update_card_to_leave() {
        let dir = tempfile::tempdir().expect("settings folder");
        let mut rt = launch(dir.path());
        rt.update(|app, _| crate::scene_update_offer(app));
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.find("capture/toast").is_none());
        rt.click("updates/later");
        rt.frame(0.016);
        rt.frame(0.06);
        assert_eq!(rt.presented("capture/toast").expect("entering reminder").1, 0.);
        rt.frame(0.12);
        assert!(rt.presented("capture/toast").expect("visible reminder").1 > 0.);
    }

    #[test]
    fn prompt_leaves_new_design_clear_at_maximum_scale() {
        let mut app = App::init_at(":memory:".into(), true);
        app.web_capture_prompt_enabled = true;
        app.prefs.ui_scale = crate::settings::UI_SCALE.1;
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        let (new, _) = rt.presented("home/new").expect("New design");
        let (toast, _) = rt.presented("capture/toast").expect("Web Capture");
        assert!(new[1] + new[3] <= toast[1], "{new:?} overlaps {toast:?}");
    }

    #[test]
    fn not_now_snoozes_the_reminder_for_three_days_across_launches() {
        let dir = tempfile::tempdir().expect("settings folder");
        let mut rt = launch(dir.path());
        let before = sheet_db::now_ms();
        rt.click("capture/later");
        rt.frame(0.5);
        let after = sheet_db::now_ms();
        assert!(rt.find("capture/toast").is_none());
        assert!(rt.take_url_requests().is_empty());
        drop(rt);

        let mut next = launch(dir.path());
        assert!(next.find("capture/toast").is_none());
        let until = next.state.prefs.web_capture_snoozed_until_ms;
        assert!((before..=after).contains(&(until - 72 * 60 * 60 * 1000)));
        next.update(|app, _| app.set_prefs(|p| p.web_capture_snoozed_until_ms = sheet_db::now_ms()));
        drop(next);
        assert!(launch(dir.path()).find("capture/install").is_some());
    }

    #[test]
    fn either_install_button_opens_the_store_and_retires_only_the_prompt() {
        for button in ["capture/install", "settings/chrome"] {
            let dir = tempfile::tempdir().expect("settings folder");
            let mut rt = launch(dir.path());
            if button == "settings/chrome" {
                rt.click("settings");
                rt.click("settings/nav/About");
                assert!(rt.find("capture/toast").is_none());
            }
            rt.click(button);
            rt.frame(0.016);
            rt.frame(0.016);
            assert_eq!(rt.take_url_requests(), [STORE]);
            assert!(rt.state.prefs.web_capture_opened);
            drop(rt);
            let mut next = launch(dir.path());
            assert!(next.find("capture/toast").is_none());
            next.click("settings");
            next.click("settings/nav/About");
            assert!(next.find("settings/chrome").is_some());
        }
    }
}
