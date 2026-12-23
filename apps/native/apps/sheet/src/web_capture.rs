//! Sheet Web Capture has a permanent home in About and a launch reminder on Home.

use rune::{El, Icon, Tx, col, row};

use crate::icons::icon;
use crate::theme::{Theme, ty};
use crate::widgets::{action_toast, ghost, label, primary};
use crate::{App, Screen};

const STORE: &str = "https://chromewebstore.google.com/detail/sheet-web-capture/icmnokbonindkmpchfhdepkjoeahejjh";

fn install(app: &mut App, tx: &mut Tx) {
    let failed = |app: &mut App| {
        app.show_error("Couldn’t open the Chrome Web Store. Search for “Sheet Web Capture” in Chrome.".into());
    };
    if tx.open_url_then(STORE, move |app: &mut App, result, _| {
        if result.is_err() {
            failed(app);
        } else if !app.prefs.web_capture_opened {
            app.set_prefs(|p| p.web_capture_opened = true);
        }
    }).is_err() {
        failed(app);
    }
}

fn details(t: &Theme) -> El {
    static STORE_ICON: Icon = Icon::svg("chrome-web-store", include_str!("../icons/chrome-web-store.svg"));
    row().w_full().items_center().gap(12.0)
        .child(rune::icon(&STORE_ICON, 34.0).a11y_hidden())
        .child(col().grow(1.0).min_w(0.0).gap(3.0)
            .child(label("Sheet Web Capture for Chrome", ty::MEDIUM, t.ink))
            .child(label("Turn web pages into editable layers in Sheet.", ty::SM, t.muted_fg).wrap().w_full()))
}

fn install_button(t: &Theme, key: &str) -> El {
    primary(t, key, "Install").gap(5.0).pr(11.0)
        .child(icon("arrow-up-right", 13.0, t.accent_fg).a11y_hidden())
        .label("Install Sheet Web Capture").help("Open the Chrome Web Store")
        .on_press(install)
}

pub fn setting(t: &Theme) -> El {
    details(t).min_h(65.0).py(10.0).child(install_button(t, "settings/chrome"))
}

pub fn prompt(app: &App, t: &Theme, height: f32) -> Option<El> {
    if app.web_capture_snoozed || app.prefs.web_capture_opened || app.onboarding.is_some()
        || app.settings.is_some() || app.palette.is_some() || app.db.is_err()
        || !matches!(&app.screen, Screen::Home(home) if home.confirm_delete.is_none())
    {
        return None;
    }
    let actions = row().justify_end().items_center().gap(8.0)
        .child(ghost(t, "capture/later", "Not now").h(30.0)
            .on_press(|app: &mut App| app.web_capture_snoozed = true))
        .child(install_button(t, "capture/install"));
    // At high interface scales a second row would cover Home’s New design button.
    let card = if height < 600.0 {
        action_toast(t, row().items_center()).w(516.0).child(details(t).shrink()).child(actions)
    } else {
        action_toast(t, col()).child(details(t)).child(actions.w_full())
    };
    Some(card.key("capture/toast"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(dir: &std::path::Path) -> rune::Runtime<App> {
        let mut app = App::init_at(dir.join("sheet.db"), true);
        app.web_capture_snoozed = false;
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        rt
    }

    #[test]
    fn prompt_leaves_new_design_clear_at_maximum_scale() {
        let mut app = App::init_at(":memory:".into(), true);
        app.web_capture_snoozed = false;
        app.prefs.ui_scale = crate::settings::UI_SCALE.1;
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        let (new, _) = rt.presented("home/new").expect("New design");
        let (toast, _) = rt.presented("capture/toast").expect("Web Capture");
        assert!(new[1] + new[3] <= toast[1], "{new:?} overlaps {toast:?}");
    }

    #[test]
    fn not_now_only_snoozes_this_launch_even_if_settings_are_saved() {
        let dir = tempfile::tempdir().expect("settings folder");
        let mut rt = launch(dir.path());
        rt.click("capture/later");
        rt.update(|app, _| app.set_prefs(|p| p.onboarded = true));
        rt.frame(0.5);
        assert!(rt.find("capture/toast").is_none());
        assert!(rt.take_url_requests().is_empty());
        drop(rt);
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
