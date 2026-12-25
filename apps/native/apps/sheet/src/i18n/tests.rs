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
fn only_nested_notices_are_translated_not_authored_text() {
    Language::Japanese.apply();
    let input = "Copied to clipboard.";
    assert_ne!(message(input), input);
    for text in [
        "Restored “Copied to clipboard.”. Git shows it as an uncommitted change.",
        "“Copied to clipboard.” is not a colour. Use a CSS colour such as F4F1EA or #f4f1ea, or leave it empty for none.",
    ] {
        let shown = message(text);
        assert_ne!(shown, text);
        assert!(shown.contains(input), "{shown}");
    }
    let conflict = "A merge left conflicts in this design’s files.";
    assert_eq!(message(&format!("Files not synced. {conflict}")), tr!("Files not synced. {{0}}", message(conflict)));
}

#[test]
fn notices_keep_paths_and_error_arguments_across_language_changes() {
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    let ed = app.editor_mut().expect("editor");
    let path = "my. folder/designs/example";
    ed.set_notice(notice!("Saved to {{0}}. Edits save there automatically.", path));
    Language::Korean.apply();
    let status = ed.status.as_deref().expect("save notice");
    assert_eq!(status, format!("Saved to {path}. Edits save there automatically."));
    assert_eq!(ed.status_text(status), format!("{path}에 저장됨. 편집 내용이 그곳에 자동으로 저장됩니다."));
    assert_eq!(message(&format!("Saved to {path}.")), format!("{path}에 저장됨."));
    let name = "photo (old).png";
    ed.set_notice(notice!("Could not read {{0}} ({{1}}). Choose the file again.", name, "error"));
    let status = ed.status.as_deref().expect("attachment notice");
    Language::Japanese.apply();
    assert_eq!(ed.status_text(status), "photo (old).pngを読み込めませんでした（error）。ファイルを選び直してください。");
    assert_eq!(message(status), status);
    assert_eq!(ed.status_text("MCP address copied."), "MCPアドレスをコピーしました。");
    Language::English.apply();
    assert_eq!(ed.status_text(status), "Could not read photo (old).png (error). Choose the file again.");
}

#[test]
fn localized_save_notices_keep_their_tone_and_resolve_action() {
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    Language::Korean.apply();
    let ed = app.editor_mut().expect("editor");
    let saved = crate::projects::saved_message(ed);
    assert_eq!(crate::widgets::Notice::of(&saved), crate::widgets::Notice::Success);
    let conflict = "A merge left conflicts in this design’s files.";
    ed.files = Some(sheet_db::repository::projects::DesignFiles {
        root: "my. folder".into(), folder: Some("example".into()), missing: false, error: Some(conflict.into()),
    });
    ed.status = Some(crate::projects::saved_message(ed));
    assert!(ed.status.as_deref().is_some_and(|s| s.starts_with("Files not synced.")));
    let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.find("status/resolve").is_some());
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|s| s.contains("병합으로"))));
}

#[test]
fn a_cached_icon_search_redraws_in_the_new_language() {
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    let ed = app.editor_mut().expect("editor");
    ed.left_open = true;
    ed.left = crate::editor::LeftTab::Icons;
    ed.icon_query = rune::TextEdit::new("zzz-no-such-icon-zzz");
    let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
    rt.frame(0.);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("No icons match.")));
    rt.update(|s, _| s.choose_language(Language::Japanese));
    rt.frame(0.3);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("一致するアイコンはありません。")));
}

#[test]
fn non_node_comments_store_canonical_labels() {
    use sheet_db::comments::Anchor;
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    Language::Korean.apply();
    app.with_editor(|ed, db| {
        for (anchor, label) in [
            (Anchor::Canvas { page_id: None, at: [30., 50.] }, "Canvas"),
            (Anchor::Region { page_id: None, rect: [0., 0., 60., 40.], node_ids: vec![] }, "Region"),
        ] {
            ed.comment_ui.pending = Some(anchor.clone());
            ed.comment_draft = rune::TextEdit::new("Review");
            ed.save_comment(db);
            let comments = db.comments(&ed.design.id).expect("comments");
            let stored = comments.iter().find(|c| c.anchor == anchor).expect("saved comment");
            assert_eq!(stored.node_label, label);
        }
    });
}

#[test]
fn context_and_numeric_arguments_survive_translation() {
    for language in [Language::Korean, Language::Japanese, Language::Chinese] {
        language.apply();
        assert!(tr!("Changing {{0}} clears these {{1}} overrides.", "Title", 17).contains("17"));
        assert_ne!(tr!("Open picture {{0}}", "reference.png"), tr!("Open {{0}}", "reference.png"));
        assert_eq!(crate::motion::title_of(&[], "opacity, transform", ""), tr!("{{0}} properties", 2));
        assert_eq!(crate::motion::title_of(&[], "--brand-shade", ""), "--brand-shade");
        for accent in crate::theme::Accent::ALL {
            assert_ne!(text(accent.id()), accent.id());
        }
    }
    assert_eq!(text("Light"), "浅色");
    assert_eq!(text("Light weight"), "细体");
}

#[test]
fn shortcut_feedback_keeps_the_command_until_the_footer_draws() {
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    app.open_settings();
    app.choose_language(Language::Korean);
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 800.), rune::Env::default());
    rt.frame(0.);
    rt.click("settings/nav/Shortcuts");
    rt.frame(0.3);
    rt.settle_all();
    rt.click("shortcut/hand/0");
    rt.frame(0.3);
    rt.click("shortcuts/remove");
    rt.frame(0.3);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("손에서 H 제거됨")));
    rt.click("settings/nav/General");
    rt.frame(0.3);
    rt.update(|s, _| s.choose_language(Language::English));
    rt.frame(0.3);
    rt.click("settings/nav/Shortcuts");
    rt.frame(0.3);
    rt.settle_all();
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Removed H from Hand")));
    rt.click("shortcuts/undo");
    assert_eq!(rt.state.prefs.shortcuts, crate::shortcuts::Bindings::default());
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
