use super::*;
use crate::App;
use rune::{Env, Key, KeyEvent, Runtime, TextEdit};

fn scene(html: &str) -> App {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, html), "{:?}", ed.status);
        ed.set_camera([100.0, 140.0], 1.0);
        ed.fitted = true;
    });
    app
}

fn handles(ed: &Editor) -> Vec<Handle> {
    let id = ed.selected.as_deref().expect("frame");
    ed.spacing_handles(ed.layout.boxes[ed.layout.by_node[id]].rect.map(|n| n * ed.zoom))
}

#[test]
fn one_padding_side_detaches_and_other_sides_follow_the_token() {
    let mut app = scene("<div style='--spacing-edge:32px;display:flex;flex-direction:column;justify-content:space-between;width:640px;height:360px;box-sizing:border-box;padding:var(--spacing-edge)'></div>");
    app.with_editor(|ed, db| {
        let original = ed.doc.clone();
        let revision = ed.revision();
        ed.begin_spacing();
        ed.drag_spacing(Spacing::Pad(0), 9.0, false);
        assert_eq!(ed.spacing_values().expect("live").pads, [41., 32., 32., 32.]);
        assert_eq!(ed.revision(), revision);
        ed.end_spacing(db, true);
        assert_eq!(ed.doc, original);
        ed.begin_spacing();
        ed.drag_spacing(Spacing::Pad(0), 9.0, true);
        assert_eq!(ed.spacing_values().expect("mirror").pads, [41., 32., 41., 32.]);
        ed.drag_spacing(Spacing::Pad(0), 0.0, false);
        ed.end_spacing(db, false);
        assert_eq!(ed.revision(), revision);
        ed.begin_spacing();
        ed.drag_spacing(Spacing::Pad(0), 9.0, false);
        ed.end_spacing(db, false);
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.style("padding"), Some("var(--spacing-edge)"));
        assert_eq!(ed.style("padding-top"), Some("41px"));
        assert!(PADS[1..].iter().all(|side| ed.style(side).is_none()));
        ed.set_style(db, "--spacing-edge", Some("12px".into()));
        assert_eq!(ed.spacing_values().expect("bound").pads, [41., 12., 12., 12.]);
        ed.undo(db);
        ed.undo(db);
        assert_eq!(ed.spacing_values().expect("undo").pads, [32.; 4]);
        assert_eq!(ed.style("padding-top"), None);
    });
}

#[test]
fn poster_pointer_drag_previews_and_escape_restores_the_bound_value() {
    let app = scene("<style>:root{--spacing-edge:32px}.poster{display:flex;padding:var(--spacing-edge)}</style><div class='poster' style='width:640px;height:360px;box-sizing:border-box'></div>");
    let mut rt = Runtime::new(app, crate::view, (1415., 923.), Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    let revision = rt.state.editor().expect("editor").revision();
    for cancel in [true, false] {
        let (x, y) = rt.find("spacing:0").expect("top padding");
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 9.);
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        assert_eq!(ed.style("padding-top"), Some("41px"));
        assert_eq!(ed.revision(), revision);
        if cancel { rt.key(KeyEvent { key: Key::Escape, mods: Default::default() }); }
        rt.pointer_up(x, y + 9.);
        rt.frame(0.032);
        let ed = rt.state.editor().expect("editor");
        assert_eq!(ed.revision(), if cancel { revision } else { revision + 1 });
        assert_eq!(ed.style("padding-top"), (!cancel).then_some("41px"));
        assert_eq!(ed.padding_side_value("padding-left"), "32");
    }
}

#[test]
fn compact_station_has_a_safe_drag_target_and_independent_gaps() {
    let mut app = scene("<div style='display:inline-flex;position:absolute;left:20px;top:20px;align-items:center;gap:8px 10px;width:130px;height:20px'><div style='width:14px;height:14px'></div><div style='width:84px;height:20px'></div></div>");
    app.with_editor(|ed, db| {
        let targets = handles(ed);
        assert!(targets.iter().any(|h| h.kind == Spacing::Gap));
        let [x, y, w, h] = ed.displayed_rect(ed.selected.as_deref().expect("station")).expect("rect");
        for target in &targets {
            let [a, b, cw, ch] = target.hit;
            assert!(cw >= 12. && ch >= 12.);
            assert!(a >= x + 4. && b >= y + 4. && a + cw <= x + w - 4. && b + ch <= y + h - 4.);
            assert!(!targets.iter().any(|t| target != t && overlaps(target.hit, t.hit)));
        }
        let revision = ed.revision();
        ed.begin_spacing();
        ed.drag_spacing(Spacing::Gap, 6., false);
        ed.end_spacing(db, false);
        assert_eq!(ed.effective("column-gap"), Some("16px"));
        assert_eq!(ed.effective("row-gap"), Some("8px"));
        assert_eq!(ed.revision(), revision + 1);
        ed.undo(db);
        assert_eq!(ed.effective("column-gap"), Some("10px"));
        ed.set_style(db, "flex-direction", Some("column".into()));
        ed.begin_spacing();
        ed.drag_spacing(Spacing::Gap, 2., false);
        ed.end_spacing(db, false);
        assert_eq!(ed.effective("column-gap"), Some("10px"));
        assert_eq!(ed.effective("row-gap"), Some("10px"));
    });
}

#[test]
fn wrapped_rows_pair_gap_neighbours_within_each_line() {
    let mut app = scene("<div style='display:flex;flex-wrap:wrap;gap:20px;width:120px;height:120px'><div style='width:40px;height:40px'></div><div style='width:40px;height:40px'></div><div style='width:40px;height:40px'></div><div style='width:40px;height:40px'></div></div>");
    app.with_editor(|ed, _| {
        let gaps = handles(ed).into_iter().filter(|h| h.kind == Spacing::Gap).count();
        assert_eq!(gaps, 2);
    });
}

#[test]
fn grid_inspector_edits_only_the_chosen_side_and_gutter() {
    let mut app = scene("<div style='display:grid;grid-template-columns:1fr 1fr;--a:12px;padding:var(--a) 10%;gap:var(--a) 18px'><div></div><div></div></div>");
    app.with_editor(|ed, db| {
        assert!(ed.target_style().expect("grid").display.is_grid());
        assert_eq!(ed.padding_side_value("padding-left"), "10%");
        for (name, value) in [("padding-left", "15"), ("row-gap", "20")] {
            ed.quick.iter_mut().find(|f| f.name == name).expect("field").edit = TextEdit::new(value);
            ed.commit_quick(db, name);
        }
        assert_eq!(ed.style("display"), Some("grid"));
        assert_eq!(ed.style("padding"), Some("var(--a) 10%"));
        assert_eq!(ed.style("padding-left"), Some("15px"));
        assert_eq!(ed.effective("column-gap"), Some("18px"));
        assert_eq!(ed.effective("row-gap"), Some("20px"));
        assert!(handles(ed).iter().all(|h| h.kind != Spacing::Gap));
    });
    let mut rt = Runtime::new(app, crate::view, (1415., 923.), Env::default());
    rt.frame(0.);
    assert!(rt.find("flex/spot/00").is_none());
    assert!(rt.find("prop/q/column-gap").is_some());
    assert!(rt.find("prop/q/padding-top").is_some());
}

#[test]
fn scrubbing_relative_spacing_starts_at_used_pixels_and_can_return_to_its_source() {
    let mut app = scene("<div style='width:400px;height:220px'><div style='display:flex;--edge:10%;padding:var(--edge);width:150px;height:50px;gap:10% 20%'></div></div>");
    app.with_editor(|ed, db| {
        let child = ed.index.children(ed.selected.as_deref().expect("parent"))[0].clone();
        ed.select(Some(child));
        let revision = ed.revision();
        for (key, value) in [("padding-right", "49px"), ("column-gap", "39px"), ("row-gap", "14px")] {
            ed.begin_scrub(key);
            ed.scrub_to(9.0);
            assert_eq!(ed.style(key).map(|v| sheet_css::cascade::split_important(v).0), Some(value.into()), "{key}");
            ed.scrub_to(0.0);
            ed.end_scrub(db, false);
            assert_eq!(ed.revision(), revision);
            assert_eq!(ed.style(key), None);
        }
    });
}

#[test]
fn distributed_gaps_have_previewable_conversion_not_a_fixed_handle() {
    let mut app = scene("<div style='display:flex;justify-content:space-between;align-items:center;width:576px;height:144px;gap:8px 18px'><div style='width:298px;height:96px'></div><div style='width:144px;height:144px'></div></div>");
    app.with_editor(|ed, db| {
        let revision = ed.revision();
        let before = ed.doc.clone();
        assert!(handles(ed).iter().all(|h| h.kind != Spacing::Gap));
        ed.align_layout(db, "flex-start", None);
        assert!(ed.layout_preview.is_some());
        assert_eq!(ed.doc, before);
        assert_eq!(ed.revision(), revision);
        ed.layout_preview = None;
        ed.align_layout(db, "flex-start", None);
        ed.apply_layout_preview(db);
        assert_eq!(ed.revision(), revision + 1);
        assert_eq!(ed.effective("justify-content"), Some("flex-start"));
        assert_eq!(ed.effective("row-gap"), Some("8px"));
        assert_eq!(ed.effective("column-gap"), Some("18px"));
        assert!(handles(ed).iter().any(|h| h.kind == Spacing::Gap));
        ed.undo(db);
        assert_eq!(ed.effective("justify-content"), Some("space-between"));
    });
}

#[test]
fn alignment_spots_are_named_keyboard_reachable_and_checked() {
    let app = scene("<div style='display:flex;justify-content:space-between;align-items:center;width:576px;height:144px'><div style='width:298px;height:96px'></div><div style='width:144px;height:144px'></div></div>");
    let mut rt = Runtime::new(app, crate::view, (1415., 923.), Env::default());
    rt.on_key = Some(crate::on_key);
    rt.frame(0.);
    let revision = rt.state.editor().expect("editor").revision();
    let selected = |rt: &Runtime<App>| rt.accessibility_tree().nodes.into_iter()
        .filter(|(_, n)| n.author_id().is_some_and(|k| k.starts_with("flex/spot/")) && n.toggled() == Some(rune::accesskit::Toggled::True))
        .filter_map(|(_, n)| n.label().map(str::to_owned)).collect::<Vec<_>>();
    assert!(selected(&rt).is_empty());
    for y in ["top", "middle", "bottom"] {
        for x in ["left", "centre", "right"] {
            rt.focus_by_role("radio", &format!("Align {y} {x}"));
        }
    }
    rt.frame(0.016);
    rt.key(KeyEvent { key: Key::Up, mods: Default::default() });
    rt.frame(0.032);
    assert_eq!(rt.presented_focus_key(), Some("flex/spot/21"));
    rt.key(KeyEvent { key: Key::Text(" ".into()), mods: Default::default() });
    rt.frame(0.048);
    assert!(rt.find("layout-preview/apply").is_some());
    rt.click("layout-preview/cancel");
    rt.frame(0.064);
    assert_eq!(rt.state.editor().expect("editor").revision(), revision);
    rt.click("flex/spot/21");
    rt.frame(0.5);
    rt.click("layout-preview/apply");
    rt.frame(1.);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.effective("justify-content"), Some("flex-end"));
    assert_eq!(ed.effective("align-items"), Some("center"));
    assert_eq!(ed.revision(), revision + 1);
    assert_eq!(selected(&rt), ["Align middle right"]);
}
