use super::{Editor, Gesture};
use crate::App;
use rune::{Env, Runtime};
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
