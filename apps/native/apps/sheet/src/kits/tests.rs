use sheet_css::StyledTree;
use sheet_layout::Layout;
use sheet_model::{Document, PropValue};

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

/// Plays `item`'s example `name` and hands over the runtime.
fn play(item: &str, name: &str) -> rune::Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let kit = app.kits.kit();
    let layers = kit.item(item).expect(item).examples.iter().find(|e| e.name == name).expect(name).nodes.clone();
    place(kit.clone(), Choice { key: format!("{item}/{name}"), caption: item.into(), layers })(&mut app, None);
    let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.click("titlebar/play");
    assert!(rt.state.editor().expect("editor").prototype.is_some(), "{item} can play");
    rt.frame(0.1);
    rt
}

fn screen(rt: &rune::Runtime<App>) -> &(std::sync::Arc<Document>, std::sync::Arc<StyledTree>, std::sync::Arc<Layout>) {
    rt.state.editor().expect("editor").prototype.as_ref().expect("playing").render.as_ref().expect("render")
}

/// Where a layer is painted: what opens is centred with `translate`, which boxes leave out.
fn painted(rt: &rune::Runtime<App>, id: &str) -> Option<[f32; 4]> {
    let (doc, _, layout) = screen(rt);
    let [mut x, mut y, w, h] = layout.boxes[*layout.by_node.get(id)?].rect;
    let mut at = Some(id);
    while let Some(id) = at {
        if doc.element(id).is_some_and(|e| e.attributes.contains_key("data-side")) {
            let b = &layout.boxes[layout.by_node[id]];
            x += b.hit_bounds[0] - b.rect[0];
            y += b.hit_bounds[1] - b.rect[1];
        }
        at = doc.nodes.get(id)?.parent_id();
    }
    Some([x, y, w, h])
}

/// Where the text `label` shows, if it does.
fn shown(rt: &rune::Runtime<App>, label: &str) -> Option<[f32; 4]> {
    let (doc, ..) = screen(rt);
    doc.nodes.values().find_map(|n| {
        let sheet_model::Node::Text(t) = n else { return None };
        if t.text.trim() != label { return None; }
        painted(rt, &t.id).or_else(|| painted(rt, t.parent_id.as_deref()?))
    })
}

fn find(rt: &rune::Runtime<App>, test: impl Fn(&sheet_model::ElementNode) -> bool) -> Vec<sheet_model::ElementNode> {
    let (doc, ..) = screen(rt);
    let frame = &rt.state.editor().expect("editor").prototype.as_ref().expect("playing").current;
    doc.descendants(&doc.index(), frame).iter().filter_map(|id| doc.element(id)).filter(|e| test(e)).cloned().collect()
}

/// The window point over a point of the page.
fn point(rt: &rune::Runtime<App>, at: [f32; 2]) -> [f32; 2] {
    let ed = rt.state.editor().expect("editor");
    [0, 1].map(|i| ed.viewport[i] + ed.pan[i] + at[i] * ed.zoom)
}

fn hover_at(rt: &mut rune::Runtime<App>, [x, y, w, h]: [f32; 4]) {
    let [x, y] = point(rt, [x + w / 2., y + h / 2.]);
    rt.pointer_move(x, y);
    rt.frame(0.016);
    rt.frame(1.);
}

/// Presses, and waits for what that sets in motion.
fn press_at(rt: &mut rune::Runtime<App>, at: [f32; 4]) {
    tap(rt, at);
    rt.frame(1.);
}

fn tap(rt: &mut rune::Runtime<App>, at: [f32; 4]) {
    hover_at(rt, at);
    let [x, y] = point(rt, [at[0] + at[2] / 2., at[1] + at[3] / 2.]);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

fn press(rt: &mut rune::Runtime<App>, label: &str) {
    let at = shown(rt, label).unwrap_or_else(|| panic!("{label} is not showing"));
    press_at(rt, at);
}

fn state(rt: &rune::Runtime<App>, role: &str) -> Vec<String> {
    find(rt, |e| e.attributes.get("role").is_some_and(|r| r == role)).iter().map(|e| e.attributes["data-state"].clone()).collect()
}

#[test]
fn a_played_combobox_opens_searches_and_picks() {
    let mut rt = play("combobox", "Closed");
    assert!(shown(&rt, "SvelteKit").is_none());
    press(&mut rt, "Select framework...");
    let (trigger, item) = (shown(&rt, "Select framework...").expect("trigger"), shown(&rt, "SvelteKit").expect("the list opens"));
    assert!(item[1] > trigger[1] + trigger[3], "it opens below its button");
    let input = find(&rt, |e| e.tag == "input").remove(0);
    let at = painted(&rt, &input.id).expect("shows");
    press_at(&mut rt, at);
    rt.update(|s, tx| for c in ["s", "v", "e"] {
        s.editor_mut().expect("editor").prototype_key(&rune::KeyEvent { key: rune::Key::Text(c.into()), mods: Default::default() }, tx);
    });
    assert!(shown(&rt, "SvelteKit").is_some() && shown(&rt, "Remix").is_none(), "typing filters it");
    press(&mut rt, "SvelteKit");
    assert!(shown(&rt, "Remix").is_none() && shown(&rt, "Select framework...").is_none());
    assert!(shown(&rt, "SvelteKit").is_some(), "the button names what was picked");
    press(&mut rt, "SvelteKit");
    assert!(shown(&rt, "Remix").is_some(), "the search starts over");
    press_at(&mut rt, [trigger[0] - 60., trigger[1], 2., 2.]);
    assert!(shown(&rt, "Remix").is_none(), "a press elsewhere closes it");
    let ed = rt.state.editor().expect("editor");
    assert!(format!("{:?}", ed.doc.nodes).contains("Select framework..."), "the design is as it was");
}

#[test]
fn played_kit_controls_respond() {
    let mut rt = play("select", "Closed");
    press(&mut rt, "Select a fruit");
    press(&mut rt, "Banana");
    assert!(shown(&rt, "Apple").is_none() && shown(&rt, "Banana").is_some());

    for (item, word) in [("dialog", "Save changes"), ("alert-dialog", "Continue"), ("sheet", "Save changes"), ("dropdown-menu", "Profile"), ("popover", "Dimensions")] {
        let mut rt = play(item, "Closed");
        assert!(shown(&rt, word).is_none(), "{item} starts closed");
        let trigger = find(&rt, |e| e.attributes.contains_key("aria-expanded")).remove(0);
        let at = painted(&rt, &trigger.id).expect("shows");
        press_at(&mut rt, at);
        assert!(shown(&rt, word).is_some(), "{item} opens");
    }

    let mut rt = play("dialog", "Closed");
    press(&mut rt, "Open Dialog");
    press(&mut rt, "Cancel");
    assert!(shown(&rt, "Cancel").is_none());

    let mut rt = play("tooltip", "Closed");
    let at = shown(&rt, "Hover").expect("button");
    hover_at(&mut rt, at);
    assert!(shown(&rt, "Add to library").is_some());
    hover_at(&mut rt, [at[0] - 90., at[1], 2., 2.]);
    assert!(shown(&rt, "Add to library").is_none());

    let mut rt = play("tabs", "Default");
    press(&mut rt, "Password");
    assert!(shown(&rt, "Current password").is_some() && shown(&rt, "Username").is_none());

    let mut rt = play("accordion", "Default");
    press(&mut rt, "Shipping Details");
    assert_eq!(find(&rt, |e| e.attributes.contains_key("aria-expanded")).iter().map(|e| e.attributes["aria-expanded"].as_str()).collect::<Vec<_>>(), ["false", "true", "false"]);

    let mut rt = play("radio-group", "Default");
    let item = find(&rt, |e| e.attributes.get("role").is_some_and(|r| r == "radio")).pop().expect("item");
    let at = painted(&rt, &item.id).expect("shows");
    press_at(&mut rt, at);
    assert_eq!(state(&rt, "radio"), ["unchecked", "unchecked", "checked"]);
}

#[test]
fn a_played_switch_changes_its_look() {
    let mut rt = play("switch", "Default");
    let look = |rt: &rune::Runtime<App>| {
        let e = find(rt, |e| e.attributes.get("role").is_some_and(|r| r == "switch")).remove(0);
        let (_, styled, layout) = screen(rt);
        (e.attributes["aria-checked"].clone(), styled.nodes[styled.by_id[&e.id]].style.background_color, layout.boxes[layout.by_node[&e.id]].rect)
    };
    let was = look(&rt);
    press_at(&mut rt, was.2);
    rt.frame(2.);
    let now = look(&rt);
    assert_ne!(was.0, now.0);
    assert_ne!(was.1, now.1);
    press_at(&mut rt, was.2);
    assert_eq!(look(&rt).0, was.0);
}

#[test]
fn a_dialog_in_an_artboard_opens_in_its_middle_over_the_rest() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| ed.add_frame(db, 760., 560., "Screen"));
    let frame = app.editor().expect("editor").selected.clone().expect("frame");
    let kit = app.kits.kit();
    for (item, name) in [("dialog", "Closed"), ("switch", "Default")] {
        let layers = kit.item(item).expect(item).examples.iter().find(|e| e.name == name).expect(name).nodes.clone();
        app.with_editor(|ed, _| ed.selected = Some(frame.clone()));
        place(kit.clone(), Choice { key: item.into(), caption: item.into(), layers })(&mut app, None);
    }
    let mut rt = rune::Runtime::new(app, crate::view, (1200., 800.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.click("titlebar/play");
    rt.frame(0.1);
    // Both sit in the middle, so press the corner of the button the switch leaves clear.
    let trigger = find(&rt, |e| e.attributes.contains_key("aria-expanded")).remove(0);
    let at = painted(&rt, &trigger.id).expect("shows");
    press_at(&mut rt, [at[0], at[1], 4., 4.]);
    let dialog = find(&rt, |e| e.attributes.get("role").is_some_and(|r| r == "dialog")).remove(0);
    let ([x, y, w, h], (doc, _, layout)) = (painted(&rt, &dialog.id).expect("opens"), screen(&rt));
    let [fx, fy, fw, fh] = layout.boxes[layout.by_node[&frame]].rect;
    assert!((x + w / 2. - fx - fw / 2.).abs() < 1.5 && (y + h / 2. - fy - fh / 2.).abs() < 1.5, "centred: {:?} in {:?}", [x, y, w, h], [fx, fy, fw, fh]);
    let mut top = dialog.id.clone();
    while let Some(parent) = doc.nodes[&top].parent_id().filter(|id| **id != *frame) { top = parent.into(); }
    assert_eq!(doc.element(&top).expect("holder").styles.get("z-index").map(String::as_str), Some("50"));
}

#[test]
fn what_opens_keeps_its_motion_both_ways() {
    let opacity = |rt: &rune::Runtime<App>, id: &str| { let (_, styled, _) = screen(rt); styled.nodes[styled.by_id[id]].style.opacity };
    let mut rt = play("dialog", "Closed");
    let at = shown(&rt, "Open Dialog").expect("trigger");
    tap(&mut rt, at);
    rt.frame(0.05);
    let dialog = find(&rt, |e| e.attributes.get("role").is_some_and(|r| r == "dialog")).remove(0).id;
    assert!((0.05..0.95).contains(&opacity(&rt, &dialog)), "fades in: {}", opacity(&rt, &dialog));
    rt.frame(1.);
    assert_eq!(opacity(&rt, &dialog), 1.0);
    let at = shown(&rt, "Cancel").expect("open");
    tap(&mut rt, at);
    rt.frame(0.05);
    assert!(shown(&rt, "Cancel").is_some() && (0.05..0.95).contains(&opacity(&rt, &dialog)), "fades out: {}", opacity(&rt, &dialog));
    rt.frame(1.);
    assert!(shown(&rt, "Cancel").is_none());
    press(&mut rt, "Open Dialog");
    assert!(shown(&rt, "Cancel").is_some(), "opens again");

    let mut rt = play("accordion", "Default");
    let at = shown(&rt, "Shipping Details").expect("heading");
    tap(&mut rt, at);
    rt.frame(0.05);
    let panel = |rt: &rune::Runtime<App>| {
        let trigger = find(rt, |e| e.attributes.get("aria-expanded").is_some_and(|v| v == "true")).pop().expect("open");
        let id = find(rt, |e| e.attributes.get("id") == trigger.attributes.get("aria-controls")).remove(0).id;
        let (_, _, layout) = screen(rt);
        layout.boxes[layout.by_node[&id]].rect[3]
    };
    let half = panel(&rt);
    rt.frame(1.);
    let whole = panel(&rt);
    assert!(half > 1.0 && half < whole - 1.0, "grows from {half} to {whole}");
}

#[test]
fn a_spinner_keeps_turning() {
    let mut rt = play("spinner", "Default");
    let turn = |rt: &rune::Runtime<App>| find(rt, |e| e.styles.get("transform").is_some_and(|t| t.starts_with("rotate("))).first().map(|e| e.styles["transform"].clone());
    rt.frame(0.1);
    let was = turn(&rt);
    rt.frame(5.);
    rt.frame(0.1);
    assert!(was.is_some() && turn(&rt) != was, "{was:?}");
}
