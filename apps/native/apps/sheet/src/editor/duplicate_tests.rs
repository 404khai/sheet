use crate::App;
use rune::{Env, Runtime};

#[test]
fn duplicating_a_poster_reveals_the_original_and_selected_copy() {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let mut rt = Runtime::new(app, crate::view, (1280., 800.), Env::default());
    rt.frame(0.);
    rt.frame(0.016);
    rt.update(|app, tx| {
        app.with_editor(|ed, db| {
            ed.agent_motion.reduced.set(true);
            ed.add_frame(db, 640., 360., "Night Shift");
            let source = ed.selected.clone().expect("poster");
            let revision = ed.revision();
            ed.set_camera([-8000., 9000.], 4.);
            ed.duplicate(db);
            let copy = ed.selected.clone().expect("copy");
            assert_eq!(ed.revision(), revision + 1);
            assert_ne!(copy, source);
            assert_eq!(ed.movable(&source), Some((80., 80.)));
            assert_eq!(ed.movable(&copy), Some((768., 80.)));
            assert!(ed.step_follow(tx));
            let [_, _, width, height] = ed.viewport;
            for id in [&source, &copy] {
                let [x, y, w, h] = ed.displayed_rect(id).expect("visible");
                assert!(ed.pan[0] + x * ed.zoom >= 0. && ed.pan[0] + (x + w) * ed.zoom <= width);
                assert!(ed.pan[1] + y * ed.zoom >= 0. && ed.pan[1] + (y + h) * ed.zoom <= height);
            }
            ed.undo(db);
            assert_eq!(ed.doc.roots, [source.clone()]);
            ed.redo(db);
            assert_eq!(ed.doc.roots, [source, copy]);
        })
    });
}
