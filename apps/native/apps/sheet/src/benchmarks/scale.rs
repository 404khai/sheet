//! Large-library and wide-page workloads. Run with scripts/bench-scale.py.
//! Generate the inputs in a different process so peak RSS includes loading the
//! database but excludes fixture construction. Use a fresh copy for each run.

use std::{path::PathBuf, time::Instant};

use sheet_db::Db;
use sheet_model::{
    Node,
    frames::{FrameSpec, frame_node},
};

use crate::{App, Screen};

const DESIGNS: usize = 1_000;
const FRAMES: usize = 100;
const TOTAL: usize = DESIGNS * FRAMES;

fn directory() -> PathBuf {
    std::env::var_os("SHEET_SCALE_DIR")
        .expect("use scripts/bench-scale.py")
        .into()
}

fn design(i: usize) -> String {
    format!("design_{i:032x}")
}

fn frame(i: usize) -> String {
    // Deterministic, full-length IDs with varying prefixes like a real catalog.
    let key = (i as u128 + 1).wrapping_mul(0x9e3779b97f4a7c15_d1b54a32d192ed03);
    format!("element_{key:032x}")
}

#[test]
#[ignore = "generate disposable scale catalogs"]
fn seed() {
    for (name, designs) in [("library", DESIGNS), ("copies", DESIGNS), ("canvas", 1)] {
        let path = directory().join(name);
        std::fs::create_dir(&path).expect("a new directory");
        let db = Db::open(&path.join("sheet.db")).expect("new catalog");
        let frames = TOTAL / designs;
        let columns = if designs == 1 { 400 } else { 10 };
        for d in 0..designs {
            let id = design(d);
            db.create_as(id.clone(), &format!("Storyboard {d:04}"))
                .expect("design");
            let mut doc = db.get(&id).expect("read").document;
            for i in 0..frames {
                let mut node = frame_node(FrameSpec {
                    name: &format!("Screen {i}"),
                    parent: None,
                    order: i as f64 * 1024.,
                    left: (i % columns * 440) as f64,
                    top: (i / columns * 360) as f64,
                    width: 400.,
                    height: 320.,
                });
                let key = frame(d * frames + i);
                let Node::Element(el) = &mut node else {
                    panic!("frame must be a box")
                };
                // Distinct covers are the primary library measurement. A
                // separate catalog tests the common case of duplicating a
                // design without changing its appearance.
                if name == "library" {
                    let color = (d + 1).wrapping_mul(0x9e3779) & 0xffffff;
                    el.styles.insert("background".into(), format!("#{color:06x}"));
                }
                el.id.clone_from(&key);
                doc.roots.push(key.clone());
                doc.nodes.insert(key, node);
            }
            db.save(&id, &doc, 0).expect("save");
            db.set_page_camera(&id, None, [25., 25.], 1.)
                .expect("camera");
        }
    }
}

fn runtime(count: usize) -> rune::Runtime<App> {
    let path = directory().join("sheet.db");
    assert!(path.is_file());
    // Use the real list view. Measure the GPU thumbnail grid separately in
    // a live window so software Vulkan does not dominate editor timings.
    let mut app = App::init_at(":memory:".into(), true);
    app.db = Ok(Db::open_existing(&path).expect("fixture"));
    app.with_home(|home, db| {
        home.list_view = true;
        home.refresh(db);
    });
    let Screen::Home(home) = &app.screen else {
        panic!("home")
    };
    assert_eq!(home.designs.len(), count);
    assert!(
        home.designs
            .iter()
            .all(|d| d.name.starts_with("Storyboard "))
    );
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.poll = Some(crate::poll);
    rt.check_live_only(false);
    rt.headless_chrome(rune::Chrome::DEFAULT, Some(rune::Titlebar::new(48.)), false);
    rt
}

fn step(rt: &mut rune::Runtime<App>, name: &str, action: impl FnOnce(&mut App, &mut rune::Tx)) {
    let start = Instant::now();
    rt.update(action);
    let action_ns = start.elapsed().as_nanos();
    rt.frame(1. / 60.);
    println!("scale,{name},{action_ns},{}", start.elapsed().as_nanos());
}

#[test]
#[ignore = "1,000 designs, 100,000 frames in open tabs"]
fn tabs() {
    let mut rt = runtime(DESIGNS);
    rt.frame(0.);
    for i in 0..DESIGNS {
        let id = design(i);
        step(&mut rt, "open", |app, _| app.open(&id));
        let ed = rt.state.editor().expect("active editor");
        assert_eq!(ed.design.id, id);
        assert_eq!(ed.layout.by_node.len(), FRAMES);
    }
    assert_eq!(rt.state.tab_order.len(), DESIGNS);
    for i in 0..super::samples() {
        let d = i * 617 % DESIGNS;
        let id = design(d);
        step(&mut rt, "switch", |app, tx| {
            app.open(&id);
            crate::tabs::reveal_active(app, tx);
        });
        let ed = rt.state.editor().expect("active editor");
        assert_eq!(ed.design.id, id);
        assert_eq!(ed.hit([5., 5.]), Some(frame(d * FRAMES)));
    }
}

#[test]
#[ignore = "browse and find designs in a 1,000-design catalog"]
fn catalog() {
    let mut rt = runtime(DESIGNS);
    rt.frame(0.);
    for _ in 0..super::samples() {
        step(&mut rt, "refresh", |app, _| {
            app.with_home(|home, db| {
                home.refresh(db);
                assert_eq!(home.designs.len(), DESIGNS);
            })
        });
        step(&mut rt, "palette", |app, tx| {
            app.open_palette(tx);
            assert_eq!(
                app.palette.as_ref().expect("palette").designs.len(),
                DESIGNS
            );
        });
        rt.update(|app, _| app.palette = None);
        rt.frame(1. / 60.);
    }
}

#[test]
#[ignore = "single page with 100,000 frames"]
fn canvas() {
    let mut rt = runtime(1);
    step(&mut rt, "open_canvas", |app, _| app.open(&design(0)));
    rt.frame(1. / 60.);
    assert_eq!(
        rt.state
            .editor()
            .expect("active editor")
            .layout
            .by_node
            .len(),
        TOTAL
    );
    for i in 0..super::samples() {
        let at = (i * 104729 + TOTAL / 2) % TOTAL;
        let id = frame(at);
        let point = [(at % 400 * 440 + 12) as f32, (at / 400 * 360 + 12) as f32];
        let ed = rt.state.editor().expect("active editor");
        let start = Instant::now();
        let hits = ed.hits_at(point);
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(hits, std::slice::from_ref(&id));
        println!("scale,context_hit,{elapsed},");
        step(&mut rt, "select", |app, _| {
            app.editor_mut().expect("editor").select(Some(id.clone()));
        });
        let ed = rt.state.editor().expect("selected");
        assert_eq!(ed.selected.as_ref(), Some(&id));
        assert_eq!(ed.inspection.declared["width"], "400px");
        step(&mut rt, "next_frame", |app, tx| {
            assert!(crate::Command::NextFrame.run(app, tx))
        });
        // The camera flies there, over many frames.
        for _ in 0..200 {
            if !rt.state.editor().expect("flight").agent_motion.moving_camera() { break; }
            rt.frame(0.03);
        }
        let ed = rt.state.editor().expect("next frame");
        assert_eq!(ed.selected, Some(frame((at + 1) % TOTAL)));
        let [_, _, w, h] = ed.viewport;
        assert_eq!(ed.hit(ed.to_page([w / 2., h / 2.])), ed.selected);
        let selected = ed.selected.as_ref().expect("frame");
        let start = Instant::now();
        let gesture = ed.begin_move(selected, ed.to_page([w / 2., h / 2.]));
        let elapsed = start.elapsed().as_nanos();
        assert!(matches!(gesture, crate::editor::Gesture::Moving { ref id, .. } if id == selected));
        std::hint::black_box(gesture);
        println!("scale,begin_move,{elapsed},");
        step(&mut rt, "pan", |app, _| {
            let ed = app.editor_mut().expect("editor");
            ed.set_camera([ed.pan[0] - 8., ed.pan[1]], ed.zoom);
        });
    }
}

#[test]
#[ignore = "mirror 100,000 frame files and sync single-frame edits"]
fn project() {
    use sheet_db::{Applied, repository::projects::Scope};
    use sheet_model::{Operation, Transaction, ops::NodePatch};

    let dir = directory();
    let db = Db::open_existing(&dir.join("sheet.db")).expect("catalog");
    assert!(db.projects().expect("projects").is_empty());
    let heads = db.design_heads(sheet_db::Listing::Active).expect("designs");
    assert_eq!(heads.len(), DESIGNS);
    assert!(
        heads
            .iter()
            .all(|d| d.name.starts_with("Storyboard ") && d.revision == 1)
    );
    let root = tempfile::tempdir_in(dir).expect("isolated project");
    let project = db.open_project(root.path()).expect("open");
    for head in heads {
        db.add_to_project(&head.id, &project.root).expect("link");
    }
    let start = Instant::now();
    assert!(!db.sync_projects(Scope::Edits).expect("write project"));
    println!("scale,mirror,{},", start.elapsed().as_nanos());
    let folder = |i| {
        project
            .root
            .join(format!("designs/storyboard-{i:04}/frames"))
    };
    for i in 0..DESIGNS {
        assert_eq!(
            std::fs::read_dir(folder(i)).expect("frames").count(),
            FRAMES
        );
    }
    let start = Instant::now();
    assert!(!db.sync_projects(Scope::Everything).expect("full scan"));
    println!("scale,scan,{},", start.elapsed().as_nanos());
    for i in 0..super::samples() {
        let d = i * 617 % DESIGNS;
        let key = frame(d * FRAMES + i % FRAMES);
        let width = format!("{}px", 401 + i);
        let edit = Transaction::new(
            "Resize",
            vec![Operation::NodePatch {
                id: key.clone(),
                patch: NodePatch::Element {
                    tag: None,
                    attributes: Default::default(),
                    styles: [("width".to_owned(), Some(width.clone()))].into(),
                },
            }],
        );
        let start = Instant::now();
        assert!(matches!(
            db.apply(&design(d), 1, &edit, "benchmark"),
            Ok(Applied::Applied { revision: 2, .. })
        ));
        assert!(!db.sync_projects(Scope::Edits).expect("single edit"));
        println!("scale,sync_edit,{},", start.elapsed().as_nanos());
        let file = std::fs::read(folder(d).join(format!("root-{key}.json"))).expect("saved frame");
        let json: serde_json::Value = serde_json::from_slice(&file).expect("valid JSON");
        assert_eq!(json[&key]["styles"]["width"], width);
    }
}
