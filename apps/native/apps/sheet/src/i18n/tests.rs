use super::*;

fn placeholders(s: &str) -> std::collections::BTreeSet<&str> {
    s.split("{{").skip(1).filter_map(|p| p.split_once("}}").map(|(n, _)| n)).collect()
}

fn own(language: Language) -> serde_json::Map<String, serde_json::Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("i18n/app/{}.json", language.id()));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn every_language_translates_every_message() {
    for language in Language::ALL {
        assert!(I18N.find_locale(language.id()).is_some(), "{} has no catalog", language.id());
        let catalog = own(language);
        for key in KEYS {
            let text = catalog.get(*key).and_then(|v| v.as_str()).unwrap_or_else(|| panic!("{} lacks {key:?}", language.id()));
            assert!(!text.trim().is_empty(), "{} leaves {key:?} empty", language.id());
            // A language without plural endings leaves the ending's placeholder out.
            assert!(placeholders(text).is_subset(&placeholders(key)), "{} adds a placeholder to {key:?}", language.id());
        }
        assert_eq!(catalog.len(), KEYS.len(), "{} has messages Sheet no longer uses", language.id());
    }
}

#[test]
fn a_language_changes_messages_and_their_arguments() {
    assert_eq!(tr!("Close"), "Close");
    Language::Korean.apply();
    assert_eq!(tr!("Close"), "닫기");
    assert_eq!(tr!("Branch {{0}}", "main"), "브랜치 main");
    Language::Chinese.apply();
    assert_eq!(tr!("Close"), "关闭");
    Language::English.apply();
    assert_eq!(tr!("Branch {{0}}", "main"), "Branch main");
}

#[test]
fn messages_made_in_english_are_translated_where_they_are_drawn() {
    let made = "Couldn’t open the folder (denied).";
    assert_eq!(message(made), made);
    Language::Japanese.apply();
    assert_eq!(message("MCP address copied."), "MCPアドレスをコピーしました。");
    assert_eq!(message("Not in any catalog."), "Not in any catalog.");
}

#[test]
fn choosing_a_language_in_settings_changes_the_open_window() {
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.open_settings();
    let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
    rt.frame(0.);
    rt.click("settings/language");
    rt.frame(0.3);
    assert!(rt.state.menu.is_some());
    let menu = rt.state.menu.take().unwrap();
    rt.update(move |s, tx| (menu.pick)(s, "ja", tx));
    rt.frame(0.3);
    assert_eq!(rt.state.prefs.language, Language::Japanese);
    assert_eq!(tr!("Settings"), "設定");
    assert!(rt.elements().iter().any(|e| e.label.as_deref() == Some("言語, 日本語")));
}
