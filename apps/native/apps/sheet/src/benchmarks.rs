//! Repeatable editor workload, including the Rune frame following each action.

use std::fmt::Write;
use std::time::Instant;

use sheet_db::{Applied, Db};
use sheet_model::{Node, Operation, Transaction, html::Target, ops::NodePatch};

use crate::{App, editor::LeftTab};

fn fixture(db: &Db, frames: usize) -> (String, String, String) {
    let design = db.create("Catalog").expect("create design");
    let doc = db.get(&design.id).expect("read design").document;
    let mut html = String::from(
        "<style>main{display:grid;grid-template-columns:repeat(3,1fr);gap:8px}
         article{background:#efefef;padding:8px}h2{font-size:16px}</style>",
    );
    for frame in 0..frames {
        html.push_str("<main style='width:960px;height:800px;overflow:hidden'>");
        for card in 0..24 {
            write!(
                html,
                "<article><h2>Item {frame}-{card}</h2><p>In stock · {card} units</p></article>"
            )
            .expect("card");
        }
        html.push_str("</main>");
    }
    let plan = doc
        .import_html(&html, Target::Append { parent: None })
        .expect("import");
    let root = plan.roots[0].clone();
    let tx = Transaction::new("Catalog", plan.operations);
    let Applied::Applied { document, .. } = db.apply(&design.id, 0, &tx, "fixture").expect("seed")
    else {
        panic!("fixture was not saved");
    };
    let text = document
        .nodes
        .values()
        .find_map(|n| match n {
            Node::Text(t) if t.text == "Item 0-0" => Some(t.id.clone()),
            _ => None,
        })
        .expect("text target");
    assert_eq!(document.node_count(), frames * 121);
    (design.id, root, text)
}

fn samples() -> usize {
    let n = std::env::var("SHEET_BENCH_SAMPLES").map_or(100, |s| s.parse().expect("sample count"));
    assert!((1..=1000).contains(&n));
    n
}

#[test]
#[ignore = "native Play pointer benchmark, see LATENCY.md"]
fn play_hover() {
    for (name, transition) in [("hover", ""), ("transition", "transition:background-color 120ms linear")] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut targets = Vec::new();
        app.with_editor(|ed, db| {
            ed.add_frame(db, 1200.0, 800.0, "Inventory");
            let frame = ed.selected.clone().expect("frame");
            let mut html = format!(
                "<style>article{{display:flex;align-items:center;gap:12px;background:#f0f4f8;width:270px;height:54px;{transition}}}
                 article:hover{{background-color:#126fe3}}h3,p{{margin:0;font-size:14px}}</style>"
            );
            for n in 0..96 {
                let (x, y) = (12 + (n % 4) * 294, 12 + (n / 4) * 62);
                write!(
                    html,
                    "<article style='position:absolute;left:{x}px;top:{y}px'><div><h3>Product {n}</h3><p>In stock</p></div><button>Details</button></article>"
                ).expect("card");
            }
            assert!(ed.paste_html(db, &html), "{:?}", ed.status);
            targets = ed.index.children(&frame).to_vec();
            assert_eq!(targets.len(), 96);
            ed.select(Some(frame));
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt.click("titlebar/play");
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let ed = rt.state.editor().expect("editor");
        let points: Vec<_> = targets.iter().take(40).map(|id| {
            let [x, y, w, h] = ed.displayed_rect(id).expect("card");
            (ed.viewport[0] + ed.pan[0] + (x + w - 10.) * ed.zoom,
             ed.viewport[1] + ed.pan[1] + (y + h / 2.) * ed.zoom)
        }).collect();
        let mut log = String::new();
        for i in 0..samples() + 8 {
            let n = i % points.len();
            let (x, y) = points[n];
            let start = Instant::now();
            rt.pointer_move(x, y);
            rt.frame(1.0 / 60.0);
            let us = start.elapsed().as_micros();
            let ed = rt.state.editor().expect("editor");
            let play = ed.prototype.as_ref().expect("playing");
            assert_eq!(play.hovered.as_ref(), Some(&targets[n]));
            let (_, styled, _) = play.render.as_ref().expect("render");
            let color = styled.nodes[styled.by_id[&targets[n]]].style.background_color.to_hex();
            if transition.is_empty() {
                assert_eq!(color, "#126fe3");
            } else {
                assert_eq!(color, "#f0f4f8");
                for _ in 0..8 {
                    rt.frame(1.0 / 60.0);
                }
                let (_, styled, _) = rt.state.editor().unwrap().prototype.as_ref().unwrap().render.as_ref().unwrap();
                assert_eq!(styled.nodes[styled.by_id[&targets[n]]].style.background_color.to_hex(), "#126fe3");
            }
            if i >= 8 {
                writeln!(log, "{name},{us},{}", start.elapsed().as_micros()).expect("sample");
            }
        }
        println!("action,first_frame_us,through_transition_us\n{log}");
    }
}

fn timed_frame(
    rt: &mut rune::Runtime<App>,
    log: &mut String,
    cycle: usize,
    name: &str,
    action: impl FnOnce(&mut App, &mut rune::Tx),
) {
    let start = Instant::now();
    rt.update(action);
    let action_us = start.elapsed().as_micros();
    rt.frame(1.0 / 60.0);
    let frame_us = start.elapsed().as_micros();
    if cycle >= 8 {
        writeln!(log, "{name},{action_us},{frame_us}").expect("sample");
    }
}

/// The same text run is edited, undone and redone on the zoomed canvas.
/// Every commit must be visible at the expected revision before we continue.
#[test]
#[ignore = "release benchmark, see LATENCY.md"]
fn editing() {
    let dir = tempfile::tempdir().expect("benchmark database");
    let mut app = App::init_at(dir.path().join("sheet.db"), true);
    let (id, root, text) = fixture(app.db.as_ref().expect("database"), 24);
    app.open(&id);
    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    rt.frame(1.0 / 60.0);
    let mut log = String::new();
    for i in 0..samples() + 8 {
        let mut step = |name, action: &dyn Fn(&mut crate::editor::Editor, &Db)| {
            timed_frame(&mut rt, &mut log, i, name, |a, _| a.with_editor(action));
        };
        step("pan", &|ed, _| {
            ed.set_camera([80.0 + (i % 10) as f32 * 4.0, 30.0], 1.0);
        });
        step("zoom", &|ed, _| ed.zoom_about([650.0, 350.0], 1.1));
        step("hit", &|ed, _| {
            let index = ed.layout.by_node[&root];
            let [x, y, ..] = ed.layout.boxes[index].rect;
            let hit = ed.hit([x + 44.0, y + 22.0]).expect("item");
            ed.select(Some(hit));
        });
        step("edit", &|ed, _| assert!(ed.begin_canvas_text(&text)));
        let value = format!("A new product {i}");
        step("type", &|ed, _| {
            ed.canvas_text.as_mut().expect("editing").edit = rune::TextEdit::new(value.clone());
        });
        let revision = 1 + i as i64 * 3;
        step("commit", &|ed, db| {
            ed.commit_canvas_text(db);
            assert_eq!(ed.revision(), revision + 1);
        });
        step("undo", &|ed, db| {
            ed.undo(db);
            assert_eq!(ed.revision(), revision + 2);
            assert!(matches!(ed.doc.nodes.get(&text), Some(Node::Text(t)) if t.text != value));
        });
        step("redo", &|ed, db| {
            ed.redo(db);
            assert_eq!(ed.revision(), revision + 3);
            assert!(matches!(ed.doc.nodes.get(&text), Some(Node::Text(t)) if t.text == value));
        });
        rt.update(|app, _| app.with_editor(|ed, _| ed.select(None)));
        rt.frame(1.0 / 60.0);
    }
    println!("action,action_us,through_frame_us\n{log}");
}

/// Populate after startup to time library refresh and palette open independently
/// of import, disk thumbnail creation, or any personal library.
#[test]
#[ignore = "release benchmark, see LATENCY.md"]
fn library() {
    let dir = tempfile::tempdir().expect("benchmark database");
    let app = App::init_at(dir.path().join("sheet.db"), true);
    let db = app.db.as_ref().expect("database");
    let (id, ..) = fixture(db, 8);
    let catalog = db.get(&id).expect("catalog").document;
    for i in 1..100 {
        let new = db.create(&format!("Catalog {i}")).expect("new design");
        db.save(&new.id, &catalog, 0).expect("save");
    }
    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    rt.frame(1.0 / 60.0);
    let mut log = String::new();
    for i in 0..samples() + 8 {
        timed_frame(&mut rt, &mut log, i, "library", |app, _| {
            app.with_home(|home, db| {
                home.refresh(db);
                assert_eq!(home.designs.len(), 100);
            });
        });
        timed_frame(&mut rt, &mut log, i, "palette", |app, tx| {
            app.open_palette(tx);
            assert_eq!(app.palette.as_ref().expect("palette").designs.len(), 100);
        });
        rt.update(|a, _| a.palette = None);
        rt.frame(1.0 / 60.0);
    }
    println!("action,action_us,through_frame_us\n{log}");
}

/// Actual GPU submission, synchronous readback and alpha conversion. Hash
/// the output after timing so an empty or stale frame cannot count as a win.
#[test]
#[ignore = "release GPU benchmark, see LATENCY.md"]
fn shader_frames() {
    use rune::render::Gpu;
    use std::hash::{DefaultHasher, Hasher};
    let gpu = Gpu::try_new(Gpu::instance(), None).expect("GPU");
    let mut renderer = sheet_shaders::Renderer::new(&gpu);
    let mut log = String::new();
    for (name, shaders, size, scale) in [
        (
            "shader",
            vec![sheet_shaders::get("mesh-gradient").expect("mesh")],
            (640.0, 360.0),
            1.0,
        ),
        (
            "gallery",
            sheet_shaders::all().iter().collect(),
            (104.0, 78.0),
            2.0,
        ),
    ] {
        let jobs: Vec<_> = shaders.into_iter().map(|s| (s, s.defaults())).collect();
        let mut hash = DefaultHasher::new();
        for i in 0..samples() + 8 {
            let mut us = 0;
            for (s, params) in &jobs {
                let start = Instant::now();
                let frame = renderer
                    .render(s, params, size, scale, i as f32 / 30.0)
                    .expect("draw");
                us += start.elapsed().as_nanos();
                assert_eq!(frame.rgba.len(), (frame.width * frame.height * 4) as usize);
                hash.write(&frame.rgba);
            }
            if i >= 8 {
                writeln!(log, "{name},{}", us / 1000).expect("sample");
            }
        }
        eprintln!("{name} hash {:016x}", hash.finish());
    }
    println!("action,draw_us\n{log}");
}

#[test]
#[ignore = "release benchmark, see LATENCY.md"]
fn editor_latency() {
    let frames =
        std::env::var("SHEET_BENCH_FRAMES").map_or(24, |v| v.parse::<usize>().expect("frames"));
    let samples = samples();
    assert!((1..=40).contains(&frames));
    let dir = tempfile::tempdir().expect("benchmark database");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    let agent = Db::open(&path).expect("agent connection");
    let (id, root, text) = fixture(&agent, frames);
    let (other, ..) = fixture(&agent, 1);
    app.open(&other);
    app.open(&id);
    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    rt.frame(1.0 / 60.0);
    let mut revision = 1;
    let mut log = String::new();
    for i in 0..samples + 8 {
        let mut step = |name: &str, action: &dyn Fn(&mut App)| {
            timed_frame(&mut rt, &mut log, i, name, |a, _| action(a));
        };
        step("select", &|a| {
            a.with_editor(|e, _| e.select(Some(root.clone())))
        });
        step("resize", &|a| {
            a.with_editor(|e, _| {
                e.begin_resize([1, 1]);
                let delta = if i % 2 == 0 { 10.0 } else { -10.0 };
                e.preview_resize([delta, delta], false);
            })
        });
        step("save", &|a| {
            a.with_editor(|e, db| {
                e.end_resize(db, false);
                assert_eq!(e.revision(), revision + 1);
            })
        });
        revision += 1;
        let tx = Transaction::new(
            "Agent edit",
            vec![Operation::NodePatch {
                id: text.clone(),
                patch: NodePatch::Text {
                    text: format!("Changed {i}"),
                },
            }],
        );
        assert!(matches!(
            agent.apply(&id, revision, &tx, "agent"),
            Ok(Applied::Applied { .. })
        ));
        revision += 1;
        step("reload", &|a| {
            a.with_editor(|e, db| {
                assert!(e.reload(db));
                assert_eq!(e.revision(), revision);
            })
        });
        step("assets", &|a| {
            a.with_editor(|e, db| {
                e.refresh_assets(db);
                e.set_left(LeftTab::Assets);
            })
        });
        step("layers", &|a| {
            a.with_editor(|e, _| {
                e.set_left(LeftTab::Layers);
                e.select(None);
            })
        });
        step("leave", &|a| a.open(&other));
        step("return", &|a| a.open(&id));
    }
    println!("action,action_us,through_frame_us\n{log}");
}

/// Driven by scripts/mcp-load.py against a private loopback server. Keep the
/// frame schedule independent of request completions, including missed deadlines.
#[test]
#[ignore = "run via mcp-load.py --editor-trace"]
fn editor_during_mcp() {
    use std::time::Duration;

    let Ok(trace) = std::env::var("SHEET_BENCH_TRACE") else {
        return;
    };
    // Keep the isolated catalog under the driver so a killed child leaves no files behind.
    let dir = match std::env::var_os("SHEET_BENCH_PARENT") {
        Some(parent) => tempfile::tempdir_in(parent),
        None => tempfile::tempdir(),
    }.expect("benchmark directory");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    let addr = sheet_server::spawn("127.0.0.1:0", path, app.presence.clone()).expect("server");
    eprintln!("http://{addr}/mcp");
    let receive = || {
        let mut line = String::new();
        assert!(std::io::stdin().read_line(&mut line).expect("driver") > 0);
        line.trim().to_owned()
    };
    let design = receive();
    let ticks: u32 = receive().parse().expect("tick count");
    app.open(&design);
    let root = app.editor().expect("open editor").doc.roots[0].clone();
    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }

    let mut log = String::from("tick,delay_us,work_us,revision\n");
    eprintln!("editor ready");
    let epoch = Instant::now();
    let mut previous = 1;
    for i in 0..ticks {
        let due = Duration::from_secs_f64(f64::from(i) / 60.0);
        std::thread::sleep(due.saturating_sub(epoch.elapsed()));
        let start = epoch.elapsed();
        let mut revision = 0;
        rt.update(|app, tx| {
            crate::poll(app, start.as_secs_f64(), tx);
            app.with_editor(|ed, _| {
                revision = ed.revision();
                let angle = i as f32 * 0.05;
                ed.set_camera(
                    [70.0 * angle.cos(), 60.0 * angle.sin()],
                    0.8 + 0.1 * angle.sin(),
                );
                if i % 30 == 0 {
                    ed.select((i % 60 == 0).then(|| root.clone()));
                }
            });
        });
        rt.frame(1.0 / 60.0);
        let elapsed = epoch.elapsed();
        assert!(revision >= previous, "editor moved back a revision");
        previous = revision;
        writeln!(
            log,
            "{i},{},{},{revision}",
            (start - due).as_micros(),
            (elapsed - start).as_micros()
        )
        .expect("log frame");
    }
    let expected = receive().parse::<i64>().expect("final revision");
    // A write can land on the final tick. Drain the layout worker outside the trace.
    let drain = Instant::now();
    loop {
        rt.update(|app, tx| { crate::poll(app, epoch.elapsed().as_secs_f64() + 1.0, tx); });
        let revision = rt.state.editor().expect("open").revision();
        assert!(revision >= previous, "editor moved back a revision");
        if revision == expected { break; }
        assert!(revision < expected && drain.elapsed() < Duration::from_secs(5),
            "expected final revision {expected}, got {revision}");
        previous = revision;
        std::thread::sleep(Duration::from_millis(1));
    }
    std::fs::write(trace, log).expect("write frame timings");
}
