use sheet_model::PropValue;

use super::{Choice, option, place, sections};
use crate::App;

#[test]
fn a_press_places_a_component_and_undo_takes_it_back() {
    let dir = tempfile::tempdir().expect("sandbox");
    let mut app = App::init_at(dir.path().join("test.db"), true);
    app.create();
    assert!(app.db.is_ok() && app.editor().is_some(), "the test needs an open design");
    let kit = app.kits.kit();
    let button = kit.item("button").expect("button");
    let outline = Choice { key: "button/outline".into(), caption: "Button".into(), layers: kit.variant(button, "variant", &PropValue::Text("outline".into())) };
    place(kit.clone(), outline)(&mut app, None);
    let dialog = kit.item("dialog").expect("dialog");
    place(kit.clone(), Choice { key: "dialog/standard".into(), caption: "Dialog".into(), layers: kit.standard(dialog) })(&mut app, Some([600.0, 400.0]));
    app.with_editor(|e, db| {
        assert_eq!(e.doc.components.len(), 3, "the dialog's button is the Button already here");
        assert!(e.selected.is_some());
        e.undo(db);
        assert_eq!(e.doc.instances.len(), 1);
        e.undo(db);
        assert!(e.doc.nodes.is_empty() && e.doc.components.is_empty());
    });
}

#[test]
fn a_component_page_shows_every_variant() {
    let kit = sheet_kits::shadcn();
    let sections = sections(kit, "button");
    let variant = sections.iter().find(|s| s.title == "Variant").expect("variants");
    assert_eq!(variant.choices.iter().map(|c| c.caption.as_str()).collect::<Vec<_>>(), ["Default", "Destructive", "Outline", "Secondary", "Ghost", "Link"]);
    assert_eq!(option("icon-sm"), "Icon small");
}

#[test]
fn undo_leaves_the_canvas_alone_while_the_add_dialog_is_up() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let kit = app.kits.kit();
    let button = kit.item("button").expect("button");
    place(kit.clone(), Choice { key: "button/standard".into(), caption: "Button".into(), layers: kit.standard(button) })(&mut app, None);
    let mut rt = rune::Runtime::new(app, crate::view, (1100., 760.), rune::Env::default());
    rt.frame(0.);
    let undo = rune::KeyEvent { key: rune::Key::Command('z'), mods: rune::Mods { cmd: cfg!(target_os = "macos"), ctrl: !cfg!(target_os = "macos"), ..Default::default() } };
    let placed = |s: &App| s.editor().expect("editor").doc.instances.len();
    rt.update(|s, tx| {
        s.kits.adding.show();
        crate::on_key(s, &undo, tx);
        assert_eq!(placed(s), 1);
    });
    rt.update(|s, tx| {
        s.kits.adding = Default::default();
        assert!(crate::on_key(s, &undo, tx));
        assert_eq!(placed(s), 0, "the same key undoes once it is closed");
    });
}
