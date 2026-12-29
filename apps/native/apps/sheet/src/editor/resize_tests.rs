use super::{Editor, Gesture};
use crate::App;
use rune::{Env, Mods, PhysicalInput, Runtime};
use sheet_icons::Library;

fn point(rt: &Runtime<App>, handle: [i8; 2]) -> [f32; 2] {
    let [hx, hy] = handle;
    let (x, y) = rt.find(&format!("resize:{hx}{hy}")).expect("handle");
    [x, y]
}

fn close(a: [f32; 2], b: [f32; 2]) {
    assert!((a[0] - b[0]).abs() < 0.1 && (a[1] - b[1]).abs() < 0.1, "{a:?} != {b:?}");
}

fn selected(ed: &Editor) -> [f32; 4] {
    ed.displayed_rect(ed.selected.as_deref().expect("selection")).expect("box")
}

#[test]
fn pointer_resizing_tracks_the_drawn_box_and_undo_restores_it() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut rt = Runtime::new(app, crate::view, (1440., 900.), Env::default());
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    for (kind, zoom) in [("card", 0.5), ("svg", 1.), ("hugeicons", 1.5), ("lucide", 2.)] {
        rt.update(|s, _| s.with_editor(|ed, db| {
            match kind {
                "card" => assert!(ed.paste_html(db, "<article style='position:absolute;left:80px;top:60px;width:220px;height:120px;padding:12px;background:#4168dd'><div style='width:100%'>Card</div></article>")),
                "svg" => assert!(ed.insert_svg(db, "<svg viewBox='0 0 72 48'><path d='M0 0L72 0L0 48Z'/></svg>", "Triangle")),
                "hugeicons" => ed.insert_icon(db, Library::Hugeicons, "Heart"),
                _ => ed.insert_icon(db, Library::Lucide, "Heart"),
            }
            let [x, y, ..] = selected(ed);
            ed.set_camera([200. - x * zoom, 220. - y * zoom], zoom);
            ed.fitted = true;
        }));
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        let id = ed.selected.clone().expect("inserted");
        let original = selected(ed);
        for [hx, hy] in [[-1, -1], [1, -1], [1, 1], [-1, 1]] {
            let revision = rt.state.editor().expect("open").revision();
            let [x, y] = point(&rt, [hx, hy]);
            let opposite = point(&rt, [-hx, -hy]);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(0.016);
            let mut last = [x, y];
            for d in [6., 12., 24.] {
                last = [x + d * f32::from(hx), y + 2. * d * f32::from(hy)];
                rt.pointer_move(last[0], last[1]);
                rt.frame(0.016);
                let ed = rt.state.editor().expect("open");
                assert!(matches!(ed.gesture, Gesture::Resizing { .. }));
                assert_eq!(ed.revision(), revision);
                close(point(&rt, [hx, hy]), last);
                close(point(&rt, [-hx, -hy]), opposite);
                let ([left, top, width, height], _) = rt.presented(&id).expect("painted layer");
                close([left, top], point(&rt, [-1, -1]));
                close([left + width, top + height], point(&rt, [1, 1]));
            }
            let preview = selected(rt.state.editor().expect("editor"));
            rt.pointer_up(last[0], last[1]);
            rt.frame(0.016);
            let ed = rt.state.editor().expect("editor");
            assert_eq!(ed.revision(), revision + 1);
            assert_eq!(selected(ed), preview);
            rt.update(|s, _| s.with_editor(|ed, db| ed.undo(db)));
            rt.frame(0.016);
            assert_eq!(selected(rt.state.editor().expect("editor")), original);
        }
    }
}

#[test]
fn constrained_resize_keeps_the_aspect_and_cancel_restores_the_original() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [80., 60., 240., 120.]);
        let revision = ed.revision();
        let base = ed.doc.clone();
        ed.begin_resize([-1, -1]);
        ed.preview_resize([-30., -25.], true);
        assert_eq!(selected(ed), [30., 35., 290., 145.]);
        ed.preview_resize([350., 300.], false);
        assert_eq!(selected(ed), [319., 179., 1., 1.]);
        ed.end_resize(db, true);
        assert_eq!(selected(ed), [80., 60., 240., 120.]);
        assert_eq!(ed.doc, base);
        assert_eq!(ed.revision(), revision);
    });
}

#[test]
fn an_open_page_previews_only_the_resized_frame_and_preserves_the_saved_layout() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        ed.add_rect(db, [130., 50., 240., 120.]);
        ed.insert_icon(db, Library::Lucide, "Heart");
        let id = ed.selected.clone().expect("icon");
        let original = selected(ed);
        let generation = ed.canvas_gen;
        ed.begin_resize([-1, 1]);
        ed.preview_resize([-24., 16.], false);
        assert_eq!(ed.live_root.as_deref(), Some(id.as_str()));
        assert_eq!(ed.canvas_gen, generation);
        let preview = selected(ed);
        assert_eq!(preview, [original[0] - 24., original[1], 48., 40.]);
        ed.end_resize(db, false);
        assert_eq!(selected(ed), preview);
        assert!(ed.layout.by_node.contains_key(ed.page.as_deref().expect("page")));
        ed.undo(db);
        assert_eq!(selected(ed), original);
    });
}

#[test]
fn resize_edges_snap_to_a_sibling_and_can_be_let_go() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [60., 40., 100., 80.]);
        ed.add_rect(db, [300., 260., 120., 60.]);
        let original = selected(ed);
        ed.begin_resize([-1, 0]);
        // Raw left is 164, four points from the first rectangle's right edge at 160.
        assert!(ed.preview_resize([-136., 0.], false));
        assert_eq!(selected(ed), [160., 260., 260., 60.]);
        assert!(ed.snap_guides_showing());
        let guides = match &ed.gesture {
            Gesture::Resizing { snap, .. } => snap.guides.clone(),
            _ => panic!("resizing"),
        };
        assert_eq!(guides, [crate::snapping::Guide { vertical: true, at: 160., from: 40., to: 320. }]);
        // Cmd/Ctrl lets the edge go without another pointer move.
        ed.drag_modifiers(Mods::CMD);
        assert_eq!(selected(ed), [164., 260., 256., 60.]);
        assert!(!ed.snap_guides_showing());
        // Shift changes nothing on a side handle, so the edge catches again.
        ed.drag_modifiers(Mods::SHIFT);
        assert_eq!(selected(ed), [160., 260., 260., 60.]);
        assert!(ed.snap_guides_showing());
        ed.end_resize(db, true);
        assert_eq!(selected(ed), original);

        // Shift on a corner keeps the aspect ratio and does not snap either axis.
        ed.begin_resize([-1, -1]);
        assert!(ed.preview_resize([-136., -216.], true));
        assert!(!ed.snap_guides_showing());
        ed.end_resize(db, true);
        assert_eq!(selected(ed), original);

        // Releasing while snapped saves the caught box.
        ed.begin_resize([-1, 0]);
        assert!(ed.preview_resize([-136., 0.], false));
        ed.end_resize(db, false);
        assert_eq!(selected(ed), [160., 260., 260., 60.]);
    });
}

#[test]
fn resize_guides_follow_the_edges_layout_can_draw() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [90., 90., 40., 40.]);
        ed.add_rect(db, [0., 0., 100., 100.]);
        for axis in ["width", "height"] {
            ed.set_style(db, &format!("min-{axis}"), Some("100px".into()));
            ed.set_style(db, &format!("max-{axis}"), Some("120px".into()));
        }
        ed.begin_resize([1, 1]);
        // The target's edges at 90 and 130 are out of bounds. Its centre at 110 is reachable.
        for (delta, size, vertical) in [
            ([-8., 28.], [100., 120.], None),
            ([28., -8.], [120., 100.], None),
            ([-8., 8.], [100., 110.], Some(false)),
            ([8., 28.], [110., 120.], Some(true)),
        ] {
            ed.preview_resize(delta, false);
            assert!(!ed.preview_resize(delta, false), "reusing the preview leaves guides unchanged");
            assert_eq!(selected(ed)[2..], size);
            let Gesture::Resizing { snap, .. } = &ed.gesture else { panic!("resizing") };
            assert_eq!(snap.guides.len(), usize::from(vertical.is_some()), "{delta:?}");
            if let Some(vertical) = vertical {
                assert_eq!((snap.guides[0].vertical, snap.guides[0].at), (vertical, 110.));
            }
        }
        ed.end_resize(db, true);
    });
}

fn resize_runtime() -> Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [204., 240., 60., 80.]);
        ed.add_rect(db, [100., 100., 100., 50.]);
        ed.fitted = true;
        ed.set_camera([60., 60.], 1.);
    });
    let mut rt = Runtime::new(app, crate::view, (1440., 900.), Env::default());
    rt.hooks.on_mods = Some(crate::on_modifiers);
    rt.frame(0.);
    rt.frame(0.001);
    rt
}

#[test]
fn modifiers_before_the_first_resize_move_do_not_save_a_snap() {
    let mut rt = resize_runtime();
    let revision = rt.state.editor().expect("editor").revision();
    let [x, y] = point(&rt, [1, 0]);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for mods in [Mods::CTRL, Mods::NONE] {
        rt.physical_input(PhysicalInput::Modifiers(mods));
        rt.frame(0.016);
        assert!(rt.find("snap-guide/0").is_none());
    }
    rt.pointer_up(x, y);
    rt.frame(0.016);
    let ed = rt.state.editor().expect("editor");
    assert_eq!(ed.revision(), revision);
    assert_eq!(selected(ed), [100., 100., 100., 50.]);
}

#[test]
fn shift_toggles_a_corner_between_snapping_and_ratio_lock_with_the_pointer_still() {
    let mut rt = resize_runtime();
    let [x, y] = point(&rt, [1, 1]);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 8., y + 15.);
    rt.frame(0.016);
    assert!(rt.find("snap-guide/0").is_some());
    for (mods, width) in [(Mods::SHIFT, 130.), (Mods::NONE, 104.)] {
        rt.physical_input(PhysicalInput::Modifiers(mods));
        rt.frame(0.016);
        assert_eq!(rt.find("snap-guide/0").is_some(), !mods.shift);
        assert_eq!(selected(rt.state.editor().expect("editor")), [100., 100., width, 65.]);
    }
    rt.pointer_up(x + 8., y + 15.);
    rt.frame(0.016);
    assert_eq!(selected(rt.state.editor().expect("editor")), [100., 100., 104., 65.]);
}

#[test]
fn a_child_resize_snaps_to_its_parent_frame_edge() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_frame(db, 300., 200., "Board");
        let frame = ed.selected.clone().expect("frame");
        let [fx, fy, ..] = selected(ed);
        ed.add_rect(db, [fx + 40., fy + 40., 100., 80.]);
        let child = ed.selected.clone().expect("child");
        assert_eq!(ed.doc.nodes.get(&child).and_then(sheet_model::Node::parent_id), Some(frame.as_str()));
        ed.begin_resize([1, 0]);
        // Raw right edge is 4 points short of the frame's right edge.
        assert!(ed.preview_resize([156., 0.], false));
        assert_eq!(selected(ed), [fx + 40., fy + 40., 260., 80.]);
        let guides = match &ed.gesture {
            Gesture::Resizing { snap, .. } => snap.guides.clone(),
            _ => panic!("resizing"),
        };
        assert_eq!(guides, [crate::snapping::Guide { vertical: true, at: fx + 300., from: fy, to: fy + 200. }]);
        ed.end_resize(db, true);
    });
}

#[test]
fn resizing_one_side_keeps_a_components_other_axis_and_box_sizing() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        assert!(ed.paste_html(db, "<article style='position:absolute;left:40px;top:50px;width:220px;height:120px;box-sizing:content-box;padding:12px;border:2px solid #222'><div>Summary</div></article>"));
        ed.define_component(db);
        let before = ed.doc.clone();
        let original = selected(ed);
        assert_eq!(original, [40., 50., 248., 148.]);
        for (handle, delta, expected) in [
            ([1, 0], [60., 0.], [40., 50., 308., 148.]),
            ([0, -1], [0., 20.], [40., 70., 248., 128.]),
        ] {
            ed.begin_resize(handle);
            ed.preview_resize_with(delta, false, true);
            assert_eq!(selected(ed), expected);
            ed.end_resize(db, false);
            assert_eq!(selected(ed), expected);
            assert_eq!(ed.style("box-sizing"), Some("content-box"));
            assert!(!ed.has_local(if handle[0] == 0 { "width" } else { "height" }));
            ed.undo(db);
            assert_eq!(ed.doc.nodes, before.nodes);
            assert_eq!(ed.doc.instances, before.instances);
        }
    });
}
