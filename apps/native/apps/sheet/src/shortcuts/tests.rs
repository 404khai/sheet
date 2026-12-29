use super::*;
use crate::{App, editor::{RightTab, Tool}, settings::{Prefs, Section}};
use rune::{Env, KeyEvent, Mods, PhysicalInput, Runtime};

#[test]
fn every_default_has_one_owner_and_round_trips() {
    let mut ids = std::collections::HashSet::new();
    let mut keys = std::collections::HashSet::new();
    let defaults = Bindings::default();
    for &cmd in Command::ALL {
        assert!(ids.insert(cmd.id()));
        for key in defaults.keys(cmd) {
            assert!(allowed(cmd, key));
            assert!(keys.insert(key), "{key} is used twice");
            assert_eq!(defaults.owner(key), Some(cmd));
            assert_eq!(key.to_string().parse().as_ref(), Ok(key));
        }
    }
}

#[test]
fn overrides_survive_restart_and_bad_entries_do_not_disable_defaults() {
    let dir = tempfile::tempdir().expect("settings folder");
    let path = dir.path().join("settings.json");
    std::fs::write(&path, r#"{"theme":"light","shortcuts":{"select":["invalid"],"rectangle":["tab"],"hand":[],"unknown":["t"],"text":["f6","F6"]}}"#).expect("settings");
    let mut prefs = Prefs::load_at(&path);
    assert_eq!(prefs.shortcuts.keys(Command::Select), Command::Select.default_keys());
    assert_eq!(prefs.shortcuts.keys(Command::Rectangle), Command::Rectangle.default_keys());
    assert!(prefs.shortcuts.keys(Command::Hand).is_empty());
    assert_eq!(prefs.shortcuts.keys(Command::Text), &["f6".parse().expect("F6")]);
    let fit = Command::Fit.default_keys();
    prefs.shortcuts.assign(Command::PixelGrid, vec![fit[1].clone()]);
    assert_eq!(prefs.shortcuts.keys(Command::Fit), &fit[..1]);
    prefs.save_at(&path).expect("save");
    assert_eq!(prefs, Prefs::load_at(&path));
}

fn settings() -> Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.open_settings();
    let mut rt = Runtime::new(app, crate::view, (960., 620.), Env::default());
    rt.on_key = Some(crate::on_key);
    rt.hooks.on_key_capture = Some(crate::on_key_capture);
    rt.frame(0.);
    rt.click("settings/nav/Shortcuts");
    rt.frame(0.016);
    rt.settle_all();
    rt
}

fn press(rt: &mut Runtime<App>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.016);
}

#[test]
fn recording_cancels_reassigns_and_undo_restores_both_commands() {
    let mut rt = settings();
    rt.click("shortcut/hand/0");
    press(&mut rt, Key::Escape, Mods::NONE);
    assert_eq!(rt.state.settings.as_ref().expect("open").section, Section::Shortcuts);
    assert_eq!(rt.state.prefs.shortcuts, Bindings::default());
    rt.click("shortcut/hand/0");
    press(&mut rt, Key::Text("v".into()), Mods::NONE);
    assert!(rt.find("shortcuts/replace").is_some());
    assert_eq!(rt.state.prefs.shortcuts, Bindings::default());
    rt.click("shortcuts/replace");
    assert!(rt.state.prefs.shortcuts.keys(Command::Select).is_empty());
    assert_eq!(rt.state.prefs.shortcuts.display(Command::Hand), "V");
    rt.click("shortcuts/undo");
    assert_eq!(rt.state.prefs.shortcuts, Bindings::default());
    rt.click("shortcut/hand/0");
    rt.click("shortcuts/remove");
    assert!(rt.state.prefs.shortcuts.keys(Command::Hand).is_empty());
    rt.click("shortcuts/reset/hand");
    assert_eq!(rt.state.prefs.shortcuts, Bindings::default());
}

#[test]
fn alternate_can_be_removed_and_a_new_key_works_immediately() {
    let mut rt = settings();
    rt.click("shortcut/rectangle/1");
    press(&mut rt, Key::Text("q".into()), Mods::NONE);
    assert_eq!(rt.state.prefs.shortcuts.keys(Command::Rectangle).len(), 2);
    rt.click("shortcut/rectangle/0");
    rt.click("shortcuts/remove");
    assert_eq!(rt.state.prefs.shortcuts.display(Command::Rectangle), "Q");
    rt.click("shortcuts/search");
    press(&mut rt, Key::Text("q".into()), Mods::NONE);
    assert_eq!(rt.state.editor().expect("editor").tool, Tool::Select);
    rt.click("settings/close");
    press(&mut rt, Key::Text("r".into()), Mods::NONE);
    assert_eq!(rt.state.editor().expect("editor").tool, Tool::Select);
    press(&mut rt, Key::Text("q".into()), Mods::NONE);
    assert_eq!(rt.state.editor().expect("editor").tool, Tool::Rect);
}

#[test]
fn physical_recording_wins_over_tab_navigation_and_reset_is_reversible() {
    let mut rt = settings();
    rt.click("shortcut/hand/0");
    rt.physical_input(PhysicalInput::Modifiers(Mods::CTRL));
    rt.physical_input(PhysicalInput::Key {
        key: PhysicalKeyCode::ControlLeft, mods: Mods::CTRL, pressed: true, repeat: false, text: None, consumed_mods: Mods::NONE,
    });
    rt.frame(0.016);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Recording Hand · Esc to cancel")));
    rt.physical_key_input(PhysicalInput::Key {
        key: PhysicalKeyCode::Tab, mods: Mods::CTRL, pressed: true, repeat: false, text: None, consumed_mods: Mods::NONE,
    }, KeyEvent { key: Key::Tab, mods: Mods::CTRL }, None);
    rt.frame(0.016);
    rt.click("shortcuts/replace");
    let changed = rt.state.prefs.shortcuts.clone();
    assert_eq!(changed.owner(&"ctrl+tab".parse().expect("tab")), Some(Command::Hand));
    rt.click("shortcuts/reset-all");
    assert_eq!(rt.state.prefs.shortcuts, changed);
    rt.click("shortcuts/confirm");
    assert_eq!(rt.state.prefs.shortcuts, Bindings::default());
    rt.click("shortcuts/undo");
    assert_eq!(rt.state.prefs.shortcuts, changed);
}

#[test]
fn shift_0_defaults_to_actual_size() {
    let defaults = Bindings::default();
    assert_eq!(defaults.keys(Command::ActualSize), &["shift+0".parse().expect("shift+0")]);
    assert_eq!(defaults.owner(&"shift+0".parse().expect("shift+0")), Some(Command::ActualSize));
}

#[test]
fn n_and_shift_n_cycle_frames_without_conflicting() {
    let defaults = Bindings::default();
    assert_eq!(defaults.keys(Command::NextFrame), &["n".parse().expect("n")]);
    assert_eq!(defaults.keys(Command::PrevFrame), &["shift+n".parse().expect("shift+n")]);
    assert_eq!(defaults.owner(&"n".parse().expect("n")), Some(Command::NextFrame));
    assert_eq!(defaults.owner(&"shift+n".parse().expect("shift+n")), Some(Command::PrevFrame));
    assert_ne!(defaults.owner(&"mod+n".parse().expect("mod+n")), Some(Command::NextFrame));
}

#[test]
fn undoing_mod_z_rebinding_clears_the_undo_chord_warning() {
    let defaults = Bindings::default();
    assert!(defaults.undo_chord_warning().is_none());

    let mut rebound = defaults.clone();
    rebound.assign(Command::Undo, vec!["mod+shift+u".parse().expect("alt undo")]);
    let away = rebound.undo_chord_warning().expect("Undo left mod+z");
    assert!(away.contains("no longer bound"), "{away}");

    let mut stolen = defaults.clone();
    stolen.assign(Command::Hand, vec!["mod+z".parse().expect("mod+z")]);
    let other = stolen.undo_chord_warning().expect("mod+z on Hand");
    assert!(other.contains("another action"), "{other}");
    assert!(stolen.keys(Command::Undo).is_empty());

    stolen.assign(Command::Undo, Command::Undo.default_keys().to_vec());
    assert!(stolen.undo_chord_warning().is_none());
    assert_eq!(stolen.owner(&"mod+z".parse().expect("mod+z")), Some(Command::Undo));
}

#[test]
fn hold_z_is_zoom_while_mod_z_stays_undo() {
    let defaults = Bindings::default();
    assert_eq!(defaults.keys(Command::Zoom), &["z".parse().expect("z")]);
    assert_eq!(defaults.owner(&"z".parse().expect("z")), Some(Command::Zoom));
    assert_eq!(defaults.owner(&"mod+z".parse().expect("mod+z")), Some(Command::Undo));
    assert_ne!(defaults.owner(&"alt+z".parse().expect("alt+z")), Some(Command::Zoom));
    assert_ne!(defaults.owner(&"alt+z".parse().expect("alt+z")), Some(Command::Undo));
    assert!(defaults.zoom_with_alt(&"alt+z".parse().expect("alt+z")));
    assert!(!defaults.zoom_with_alt(&"z".parse().expect("z")));
    assert!(!defaults.zoom_with_alt(&"alt+mod+z".parse().expect("alt+mod+z")));
    assert!(!defaults.zoom_with_alt(&"alt+x".parse().expect("alt+x")));
    let mut rt = settings();
    rt.click("settings/close");
    rt.update(|s, tx| {
        assert_eq!(
            s.prefs.shortcuts.command(&KeyEvent { key: Key::Text("z".into()), mods: Mods::NONE }, tx),
            Some(Command::Zoom),
        );
        assert_eq!(
            s.prefs.shortcuts.command(&KeyEvent { key: Key::Command('z'), mods: Mods::CMD }, tx),
            Some(Command::Undo),
        );
        assert_eq!(
            s.prefs.shortcuts.command(&KeyEvent { key: Key::Text("z".into()), mods: Mods::ALT }, tx),
            None,
        );
    });
}

#[test]
fn unbound_commands_and_shifted_symbols_dispatch_without_modifier_leaks() {
    let mut rt = settings();
    rt.click("shortcuts/filter/Panels and pages");
    rt.click("shortcut/export/0");
    press(&mut rt, Key::Function(6), Mods::NONE);
    rt.click("settings/close");
    press(&mut rt, Key::Function(6), Mods::NONE);
    assert_eq!(rt.state.editor().expect("editor").right, RightTab::Design);
    rt.state.with_editor(|ed, db| ed.add_rect(db, [10., 10., 40., 40.]));
    press(&mut rt, Key::Function(6), Mods::NONE);
    assert_eq!(rt.state.editor().expect("editor").right, RightTab::Export);
    press(&mut rt, Key::Text("r".into()), Mods::ALT);
    assert_eq!(rt.state.editor().expect("editor").tool, Tool::Select);
    rt.update(|s, tx| {
        let command = |key: &str| s.prefs.shortcuts.command(&KeyEvent { key: Key::Text(key.into()), mods: Mods::SHIFT }, tx);
        assert_eq!(command("!"), Some(Command::Fit));
        assert_eq!(command("@"), Some(Command::ZoomSelection));
    });
}

#[test]
fn selecting_all_respects_locked_layers_and_focused_text_keeps_printable_keys() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [10., 10., 40., 40.]);
        let locked = ed.selected.clone().expect("first layer");
        ed.toggle_layer_state(db, &locked, true);
        ed.add_rect(db, [80., 10., 40., 40.]);
        ed.drop_text(db, [80., 80.], "Sheet");
    });
    app.prefs.shortcuts.assign(Command::Delete, vec!["x".parse().expect("key")]);
    let mut rt = Runtime::new(app, crate::view, (960., 620.), Env::default());
    rt.on_key = Some(crate::on_key);
    rt.hooks.on_key_capture = Some(crate::on_key_capture);
    rt.frame(0.);
    press(&mut rt, Key::Command('a'), Mods::CMD);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.selection().count(), 2);
    assert!(ed.selection().all(|id| ed.doc.locked_by(id).is_none()));
    rt.update(|s, tx| {
        let ed = s.editor_mut().expect("editor");
        let id = ed.doc.roots.last().expect("text layer").clone();
        ed.select(Some(id.clone()));
        assert!(ed.begin_canvas_text(&id));
        tx.focus("canvas-text", false);
    });
    rt.frame(0.016);
    press(&mut rt, Key::Command('a'), Mods::CMD);
    press(&mut rt, Key::Text("x".into()), Mods::NONE);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.doc.roots.len(), 3);
    assert_eq!(ed.canvas_text.as_ref().expect("editing").edit.text, "x");
}

#[test]
fn search_by_chord_and_escape_preserve_settings_and_the_canvas() {
    let mut rt = settings();
    rt.click("shortcuts/search");
    press(&mut rt, Key::Text("mod+k".into()), Mods::NONE);
    assert!(rt.find("shortcut/search/0").is_some());
    assert!(rt.find("shortcut/hand/0").is_none());
    assert!(rt.find("shortcut/settings/0").is_none());
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.find("shortcut/hand/0").is_some());
    assert!(rt.state.palette.is_none());
    rt.click("shortcut/hand/0");
    press(&mut rt, Key::Tab, Mods::NONE);
    assert!(rt.find("shortcuts/remove").is_some());
    press(&mut rt, Key::Command('k'), Mods::CMD);
    assert!(rt.state.palette.is_none());
    assert!(rt.find("shortcuts/replace").is_some());
    rt.click("shortcuts/cancel");
    assert_eq!(rt.state.prefs.shortcuts, Bindings::default());
}
