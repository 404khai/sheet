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
fn math_spacing_shows_the_room_layout_gave_it() {
    let mut app = scene("<div style='width:400px;height:300px'><div style='display:flex;box-sizing:border-box;width:300px;height:200px;padding:calc(10px + 5%) max(4px, 2%) min(1%, 90px);column-gap:min(50%, 24px);row-gap:calc(10% + 2px)'><div style='width:20px'></div><div style='width:20px'></div></div></div>");
    app.with_editor(|ed, db| {
        let child = ed.index.children(ed.selected.as_deref().expect("parent"))[0].clone();
        ed.select(Some(child));
        let shown = ed.spacing_values().expect("flex");
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        // Padding is of the 400px around the box, the gap of the room inside it.
        assert!(shown.pads.iter().zip([30., 8., 4., 8.]).all(|(&a, b)| near(a, b)) && shown.gap == 24., "{shown:?}");
        assert!(ed.spacing_scrub_start("row-gap").is_some_and(|gap| near(gap, 18.6)));
        // A drag goes on from there.
        ed.begin_scrub("padding-top");
        ed.scrub_to(9.0);
        assert_eq!(ed.style("padding-top").map(|v| sheet_css::cascade::split_important(v).0), Some("39px".into()));
        ed.end_scrub(db, true);
    });
}

#[test]
fn spacing_that_ends_between_points_keeps_its_handles() {
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    let pads = [("padding", "calc(1px + 0.75%) calc(2% + 3px)"), ("column-gap", "calc(10px + 5%)")];
    for (frame, style, gap, dragged) in [
        // Boxes are drawn on whole points, 27 apart here.
        ("width:333px;height:100px", "column-gap:calc(10px + 5%)", 26.65, "36.65px"),
        ("width:333.4px;height:100px", "column-gap:min(50%, 9000px)", 166.7, "176.7px"),
        ("width:100px;height:333px", "flex-direction:column;row-gap:calc(10px + 5%)", 26.65, "36.65px"),
        ("width:333px;height:100px", "flex-direction:row-reverse;column-gap:calc(10px + 5%)", 26.65, "16.65px"),
        ("width:333px;height:100px", "flex-wrap:wrap;column-gap:calc(10px + 5%)", 26.65, "36.65px"),
        ("width:333px;height:100px;border:1.5px solid #000;padding-left:2.2%;box-sizing:border-box", "column-gap:calc(10px + 5%)", 25.95, "35.95px"),
    ] {
        let kid = "<div style='width:20.3px;height:20.3px'></div>";
        let mut app = scene(&format!("<div style='width:500px;height:400px'><div style='display:flex;{frame};{style}'>{kid}{kid}{kid}</div></div>"));
        app.with_editor(|ed, db| {
            let child = ed.index.children(ed.selected.as_deref().expect("parent"))[0].clone();
            ed.select(Some(child));
            let gaps: Vec<_> = handles(ed).into_iter().filter(|h| h.kind == Spacing::Gap).collect();
            assert!(!gaps.is_empty() && gaps.iter().all(|h| near(h.value, gap)), "{frame};{style}: {gaps:?}, not {gap}");
            let property = ed.main_gap();
            assert!(ed.spacing_scrub_start(property).is_some_and(|start| near(start, gap)), "{frame};{style}");
            // A drag goes on from the gap there is, not from the one between the drawn edges.
            ed.begin_spacing();
            ed.drag_spacing(Spacing::Gap, 10.0, false);
            assert_eq!(ed.style(property), Some(dragged), "{frame};{style}");
            ed.end_spacing(db, true);
        });
    }

    // The sides of a frame say what they are, on whole points or not.
    let mut app = scene(&format!("<div style='width:333px;height:200px'><div style='display:flex;width:200px;height:100px;{}'></div></div>", pads.map(|(name, value)| format!("{name}:{value}")).join(";")));
    app.with_editor(|ed, _| {
        let child = ed.index.children(ed.selected.as_deref().expect("parent"))[0].clone();
        ed.select(Some(child));
        let sides: Vec<_> = handles(ed).into_iter().filter_map(|h| if let Spacing::Pad(side) = h.kind { Some((side, h.value)) } else { None }).collect();
        assert_eq!(sides.len(), 4, "{sides:?}");
        assert!(sides.iter().all(|&(side, value)| near(value, if side % 2 == 0 { 3.4975 } else { 9.66 })), "{sides:?}");
    });
}

#[test]
fn padding_handles_follow_the_grid_track_around_the_frame() {
    let mut app = scene("<div style='display:grid;grid-template-columns:200px 200px;column-gap:20px;width:420px;height:100px'><div data-name='Cell' style='display:flex;padding-left:max(4px, 10%);padding-top:10%'></div></div>");
    app.with_editor(|ed, _| {
        let cell = ed.doc.nodes.keys().find(|id| ed.doc.layer_name(id) == "Cell").cloned().expect("cell");
        ed.select(Some(cell));
        // 10% of the 200px track, not of the 420px grid.
        assert_eq!(ed.spacing_values().expect("flex").pads, [20., 0., 0., 20.]);
        assert_eq!(ed.spacing_scrub_start("padding-left"), Some(20.));
    });
}

#[test]
fn auto_height_flex_row_gap_uses_layout_zero_basis_not_final_height() {
    // Wrapping flex row with auto height and row-gap:calc(10px + 5%): cross-axis gap resolves
    // against 0 (10px), not the final 50px height (12.5px).
    let mut app = scene("<div style='width:200px;height:200px'><div style='display:flex;flex-wrap:wrap;width:100px;row-gap:calc(10px + 5%)'><div style='width:80px;height:20px'></div><div style='width:80px;height:20px'></div></div></div>");
    app.with_editor(|ed, _| {
        let child = ed.index.children(ed.selected.as_deref().expect("parent"))[0].clone();
        ed.select(Some(child.clone()));
        let box_i = ed.layout.by_node[&child];
        let kids = &ed.layout.boxes[box_i].children;
        let actual_gap = ed.layout.boxes[kids[1]].unrounded[1] - (ed.layout.boxes[kids[0]].unrounded[1] + ed.layout.boxes[kids[0]].unrounded[3]);
        assert!((actual_gap - 10.0).abs() < 0.01, "actual laid-out row gap = {actual_gap}");
        assert_eq!(ed.spacing_scrub_start("row-gap"), Some(10.0));
    });

    // Auto-height flex column with row-gap:calc(10px + 5%): main-axis gap re-resolves against
    // the determined 50px inner height (12.5px), so both scrub start and gap handle report 12.5px.
    let mut app = scene("<div style='width:200px;height:200px'><div style='display:flex;flex-direction:column;width:100px;row-gap:calc(10px + 5%)'><div style='width:80px;height:20px'></div><div style='width:80px;height:20px'></div></div></div>");
    app.with_editor(|ed, _| {
        let child = ed.index.children(ed.selected.as_deref().expect("parent"))[0].clone();
        ed.select(Some(child.clone()));
        let box_i = ed.layout.by_node[&child];
        let kids = &ed.layout.boxes[box_i].children;
        let actual_gap = ed.layout.boxes[kids[1]].unrounded[1] - (ed.layout.boxes[kids[0]].unrounded[1] + ed.layout.boxes[kids[0]].unrounded[3]);
        assert!((actual_gap - 12.5).abs() < 0.01, "actual laid-out column main gap = {actual_gap}");
        let gaps: Vec<_> = handles(ed).into_iter().filter(|h| h.kind == Spacing::Gap).collect();
        assert_eq!(gaps.len(), 1, "auto-height column gap handle must be shown: {gaps:?}");
        assert!((gaps[0].value - 12.5).abs() < 0.01, "{gaps:?}");
        assert_eq!(ed.spacing_scrub_start("row-gap"), Some(12.5));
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
        .filter(|(_, n)| n.author_id().is_some_and(|k| k.starts_with("flex/spot/")) && n.toggled() == Some(rune::rune_a11y::Toggled::True))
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
