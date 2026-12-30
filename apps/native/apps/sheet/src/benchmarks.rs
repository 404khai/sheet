//! Repeatable editor workload, including the Rune frame following each action.

use std::fmt::Write;
use rune::time::Instant;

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
#[ignore = "selection time with interactive siblings, run with --ignored --nocapture"]
fn motion_selection() {
    for count in [500, 1000] {
        for siblings in [false, true] {
            let mut app = App::init_at(":memory:".into(), true);
            app.create();
            app.with_editor(|ed, db| {
                let items = "<button class='item' style='width:100px;height:20px'>Go</button>".repeat(count);
                let nth = if siblings { ".item:nth-child(even){color:blue}" } else { "" };
                let css = ".item:hover{animation:flash .2s}@keyframes flash{50%{opacity:.5}}";
                assert!(ed.paste_html(db, &format!("<style>{css}{nth}</style><main style='width:900px;height:800px'>{items}</main>")));
                let root = ed.selected.clone().expect("frame");
                let mut times = Vec::new();
                for _ in 0..samples() {
                    ed.select(None);
                    let start = Instant::now();
                    ed.select(Some(root.clone()));
                    times.push(start.elapsed().as_secs_f64() * 1000.);
                    assert_eq!(ed.related_motion.animations.len(), count);
                }
                times.sort_by(f64::total_cmp);
                eprintln!("motion rows={count} nth={siblings} median={:.3}ms", times[times.len() / 2]);
            });
        }
    }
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
        rt.click("canvas/maximize");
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
    use std::hash::{DefaultHasher, Hasher};
    let gpu = sheet_shaders::gpu::offscreen_gpu().expect("GPU");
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
                e.left_open = true;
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

/// 10,000+ layer whole-app scale benchmark: cascade, layout, hit-testing, viewport culling,
/// single-frame splice, document save, icon search, and 10k-layer canvas pan/frame.
#[test]
#[ignore = "10k-layer scale benchmark"]
fn scale_10k() {
    let dir = tempfile::tempdir().expect("benchmark database");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path, true);
    let db = app.db.as_ref().expect("database");
    let design = db.create("Scale10k").expect("create design");
    let doc = db.get(&design.id).expect("read design").document;
    // 84 free-positioned shadowed, overflow-visible frames * 121 nodes = 10,164 layers.
    let frames = 84usize;
    let mut cur_doc = doc;
    let mut root = String::new();
    let mut rev = 0i64;
    for chunk in 0..3 {
        let mut html = if chunk == 0 {
            String::from(
                "<style>:root{--bg:#efefef;--ink:#111}main{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;box-shadow:0 8px 24px rgba(0,0,0,0.12)}
                 article{background:var(--bg);padding:8px 12px;border-radius:8px;margin:2px}h2{font-size:16px;color:var(--ink)}</style>",
            )
        } else {
            String::new()
        };
        for frame in (chunk * 28)..((chunk + 1) * 28) {
            let x = (frame % 12) * 1100;
            let y = (frame / 12) * 900;
            write!(
                html,
                "<main style='position:absolute;left:{x}px;top:{y}px;width:960px;height:800px'>"
            )
            .expect("frame");
            for card in 0..24 {
                write!(
                    html,
                    "<article><h2>Item {frame}-{card}</h2><p>In stock · {card} units</p></article>"
                )
                .expect("card");
            }
            html.push_str("</main>");
        }
        let plan = cur_doc.import_html(&html, Target::Append { parent: None }).expect("import");
        if chunk == 0 {
            root = plan.roots[0].clone();
        }
        let tx = Transaction::new("Scale10k", plan.operations);
        let Applied::Applied { revision, document, .. } = db.apply(&design.id, rev, &tx, "fixture").expect("seed") else {
            panic!("seed failed");
        };
        rev = revision;
        cur_doc = (*document).clone();
    }
    let document = std::sync::Arc::new(cur_doc);
    assert_eq!(document.node_count(), frames * 121);

    let images = sheet_render::Images::new(std::sync::Arc::new(|_| None), false);
    let roots = document.visible_roots(&None);

    // Warm up caches once.
    let (styled, layout) = sheet_render::lay_out(&document, &None, &images);

    let median_us = |mut xs: Vec<u128>| {
        xs.sort_unstable();
        xs[xs.len() / 2]
    };

    // 1. CSS Cascade on 10,164 nodes
    let mut cascade_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let st = sheet_css::StyledTree::build(&document, &roots, sheet_css::Env { viewport: (1440.0, 900.0) });
        std::hint::black_box(&st);
        cascade_us.push(t0.elapsed().as_micros());
    }

    // 2. Full Layout + Text Measurement on 10,164 nodes (warm)
    let mut layout_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        let res = sheet_render::lay_out(&document, &None, &images);
        std::hint::black_box(&res);
        layout_us.push(t0.elapsed().as_micros());
    }

    // 3. Single-frame splice relayout inside 10,164 nodes
    let mut splice_us = Vec::new();
    for _ in 0..15 {
        let t0 = Instant::now();
        let res = sheet_render::relayout_root(&document, &None, &images, &styled, &layout, &root).expect("splice");
        std::hint::black_box(&res);
        splice_us.push(t0.elapsed().as_micros());
    }

    // 3a. An edit across four frames: each spliced in turn versus a layout of the page.
    let four: Vec<_> = document.visible_roots(&None).into_iter().take(4).collect();
    let mut splice4_us = Vec::new();
    for _ in 0..15 {
        let t0 = Instant::now();
        let (st, lay) = sheet_render::relayout_root(&document, &None, &images, &styled, &layout, &four[0]).expect("splice");
        let (mut st, mut lay) = (std::sync::Arc::new(st), std::sync::Arc::new(lay));
        for root in &four[1..] {
            assert!(sheet_render::relayout_root_mut(&document, &None, &images, &mut st, &mut lay, root));
        }
        std::hint::black_box(&lay);
        splice4_us.push(t0.elapsed().as_micros());
    }

    // 3b. A design-token recolour (`--bg` in a stylesheet) repaints 2,016 cards in 84 frames:
    // full cascade + layout versus a cascade that keeps every box.
    let mut recoloured = (*document).clone();
    for sheet in recoloured.stylesheets.values_mut() {
        for rule in sheet.rules.values_mut() {
            if let Some(v) = rule.declarations.get_mut("--bg") {
                *v = "#dde4ff".into();
            }
        }
    }
    let mut recolor_full_us = Vec::new();
    let mut recolor_fast_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        std::hint::black_box(sheet_render::lay_out(&recoloured, &None, &images));
        recolor_full_us.push(t0.elapsed().as_micros());
        let t0 = Instant::now();
        std::hint::black_box(sheet_render::restyle_paint_only(&recoloured, &None, &styled, &layout).expect("paint-only"));
        recolor_fast_us.push(t0.elapsed().as_micros());
    }

    // 4. Document::to_json + Db::save on 10,164 nodes
    let mut save_us = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        rev = db.save(&design.id, &document, rev).expect("save");
        save_us.push(t0.elapsed().as_micros());
    }

    // 5. Icon search across Hugeicons + Lucide
    let _ = sheet_icons::search("arrow", None, 40); // warm index
    let mut icon_us = Vec::new();
    for q in ["arrow", "home", "user", "star", "check", "edit", "play", "trash", "folder", "search"] {
        let t0 = Instant::now();
        let hits = sheet_icons::search(q, None, 60);
        std::hint::black_box(&hits);
        icon_us.push(t0.elapsed().as_micros());
    }

    // 6. Editor with 10,164 layers: hit-testing, viewport culling count, and pan frame
    app.open(&design.id);
    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    rt.frame(1.0 / 60.0);
    rt.update(|a, _| a.with_editor(|ed, _| { ed.fitted = true; ed.set_camera([0.0, 0.0], 1.0); }));
    rt.frame(1.0 / 60.0);

    let mut hit_ns = Vec::new();
    let culled_roots = rt.state.editor().map(|ed| {
        let view = ed.padded_view().expect("view");
        let paint = sheet_render::Paint {
            blur_allowed: true,
            layout: &ed.layout,
            styled: &ed.styled,
            doc: &ed.doc,
            media: &ed.shader_frames,
            images: &ed.images,
            skip: None,
            scale: 1.0,
        };
        paint.roots().iter().filter(|&&r| paint.clipped_outside(r, view)).count()
    }).unwrap_or(0);

    let mut hit_count = 0usize;
    for k in 0..50 {
        let px = 40.0 + (k % 10) as f32 * 80.0;
        let py = 40.0 + (k / 10) as f32 * 120.0;
        let t0 = Instant::now();
        let hit = rt.state.editor().and_then(|ed| ed.hit([px, py]));
        if hit.is_some() { hit_count += 1; }
        std::hint::black_box(&hit);
        hit_ns.push(t0.elapsed().as_nanos());
    }

    let mut pan_frame_us = Vec::new();
    for k in 0..15 {
        let t0 = Instant::now();
        rt.update(|a, _| a.with_editor(|ed, _| ed.set_camera([-(k as f32) * 12.0, -10.0], 1.0)));
        rt.frame(1.0 / 60.0);
        pan_frame_us.push(t0.elapsed().as_micros());
    }

    println!("metric,median_us,extra");
    println!("cascade_10k,{},nodes={}", median_us(cascade_us), document.node_count());
    println!("layout_10k_warm,{},nodes={}", median_us(layout_us), document.node_count());
    println!("splice_10k,{},frames={}", median_us(splice_us), frames);
    println!("splice4_10k,{},frames=4/{}", median_us(splice4_us), frames);
    println!("recolor_relayout_10k,{},nodes={}", median_us(recolor_full_us), document.node_count());
    println!("recolor_restyle_10k,{},nodes={}", median_us(recolor_fast_us), document.node_count());
    println!("save_10k,{},nodes={}", median_us(save_us), document.node_count());
    println!("icon_search,{},queries=10", median_us(icon_us));
    println!("hit_10k,{:.3},hits={}/50", median_us(hit_ns) as f64 / 1000.0, hit_count);
    println!("pan_frame_10k,{},culled_roots={}/{}", median_us(pan_frame_us), culled_roots, frames);
}
/// Continuous 4-corner resize drag on a 24-frame (2,904-node) canvas with a tall in-flow
/// sibling (matching real multi-section designs), measuring per-move preview + frame latency.
#[test]
#[ignore = "4-corner resize benchmark"]
fn corner_resize() {
    let dir = tempfile::tempdir().expect("benchmark database");
    let mut app = App::init_at(dir.path().join("sheet.db"), true);
    let db = app.db.as_ref().expect("database");
    let design = db.create("ResizeBench").expect("create design");
    let doc = db.get(&design.id).expect("read design").document;
    let mut html = String::from(
        "<style>main{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;box-shadow:0 8px 24px rgba(0,0,0,0.12)}
         article{background:#efefef;padding:8px}h2{font-size:16px}</style>
         <section style='width:1200px;height:1400px'>Tall flow section</section>",
    );
    for frame in 0..24 {
        let x = (frame % 6) * 1040;
        let y = (frame / 6) * 860;
        write!(
            html,
            "<main style='position:absolute;left:{x}px;top:{y}px;width:960px;height:800px'>"
        )
        .expect("frame");
        for card in 0..24 {
            write!(
                html,
                "<article><h2>Item {frame}-{card}</h2><p>In stock · {card} units</p></article>"
            )
            .expect("card");
        }
        html.push_str("</main>");
    }
    let plan = doc.import_html(&html, Target::Append { parent: None }).expect("import");
    let target = plan.roots[1].clone(); // first anchored frame beside tall in-flow section
    let tx = Transaction::new("ResizeBench", plan.operations);
    assert!(matches!(db.apply(&design.id, 0, &tx, "fixture"), Ok(Applied::Applied { .. })));

    app.open(&design.id);
    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    rt.frame(1.0 / 60.0);
    rt.update(|a, _| a.with_editor(|e, _| {
        e.fitted = true;
        e.set_camera([0.0, 0.0], 1.0);
        e.select(Some(target.clone()));
    }));
    rt.frame(1.0 / 60.0);

    // Grab bottom-right corner handle, then drag 40 frames continuously.
    rt.update(|a, _| a.with_editor(|e, _| e.begin_resize([1, 1])));
    rt.frame(1.0 / 60.0);

    let mut action_us = Vec::new();
    let mut frame_us = Vec::new();
    for step in 1..=40 {
        let d = (step as f32) * 3.0;
        let t0 = Instant::now();
        rt.update(|a, tx| {
            a.with_editor(|e, _| {
                if !e.preview_resize([d, d], false) {
                    tx.live_only();
                } else if e.live_root.is_some() && !e.rulers && let Some(token) = e.resize_region.mount_token() {
                    tx.retained_only(token);
                }
            });
        });
        let a_us = t0.elapsed().as_micros();
        rt.frame(1.0 / 60.0);
        let f_us = t0.elapsed().as_micros();
        if step > 4 {
            action_us.push(a_us);
            frame_us.push(f_us);
        }
    }
    rt.update(|a, _| a.with_editor(|e, db| e.end_resize(db, false)));
    rt.frame(1.0 / 60.0);

    action_us.sort_unstable();
    frame_us.sort_unstable();
    println!("metric,median_us,p95_us");
    println!("corner_resize_action,{},{}", action_us[action_us.len() / 2], action_us[(action_us.len() * 95) / 100]);
    println!("corner_resize_frame,{},{}", frame_us[frame_us.len() / 2], frame_us[(frame_us.len() * 95) / 100]);
}

#[test]
#[ignore = "pan and zoom 500 frames on Page 1"]
fn zoomed_out_500_frames() {
    navigation_500_frames(NavigationPage::First);
}

#[test]
#[ignore = "pan and zoom the same 500 frames inside an added page"]
fn added_page_500_frames() {
    navigation_500_frames(NavigationPage::Added);
}

#[test]
#[ignore = "pan and zoom 500 screens inside one section"]
fn grouped_500_frames() {
    navigation_500_frames(NavigationPage::Grouped);
}

#[test]
#[ignore = "pan and zoom 3,000 translucent panels on an added page"]
fn material_page_500_frames() {
    navigation_500_frames(NavigationPage::Materials);
}

enum NavigationPage { First, Added, Grouped, Materials }

fn navigation_500_frames(case: NavigationPage) {
    let added_page = !matches!(case, NavigationPage::First);
    let dir = tempfile::tempdir().expect("benchmark database");
    let mut app = App::init_at(dir.path().join("sheet.db"), true);
    let db = app.db.as_ref().expect("database");
    let design = db.create("500 Frames").expect("create design");
    let frames = 500usize;
    let mut rev = 0i64;
    let mut document = std::sync::Arc::new(db.get(&design.id).expect("read design").document);
    let page = added_page.then(|| {
        let node = sheet_model::frames::page_node(sheet_model::frames::PageSpec {
            name: "Screens", order: 1., width: 1440., height: 900., background: None, open: true,
        });
        let id = node.id().to_owned();
        let tx = Transaction::new("Add page", vec![Operation::NodeInsert { node }]);
        let Applied::Applied { document: next, revision, .. } = db.apply(&design.id, rev, &tx, "fixture").expect("page") else {
            panic!("page was not saved");
        };
        document = next;
        rev = revision;
        id
    });
    let parent = if matches!(case, NavigationPage::Grouped) {
        let plan = document.import_html(
            "<section style='position:absolute;left:40px;top:80px;width:11000px;height:7200px'></section>",
            Target::Append { parent: page.as_deref() },
        ).expect("section");
        let tx = Transaction::new("Section", plan.operations);
        let Applied::Applied { document: next, revision, .. } = db.apply(&design.id, rev, &tx, "fixture").expect("section") else {
            panic!("section was not saved");
        };
        document = next;
        rev = revision;
        plan.roots.into_iter().next()
    } else {
        page.clone()
    };
    for batch in 0..5 {
        let mut html = String::new();
        if batch == 0 {
            html.push_str(
                "<style>main{display:grid;grid-template-columns:repeat(2,1fr);gap:8px;padding:12px;background:#fff;border-radius:12px}
                 article{background:#f1f5f9;padding:8px;border-radius:6px}h2{font-size:14px;margin:0}p{font-size:11px;margin:2px 0}</style>",
            );
        }
        for frame in (batch * 100)..((batch + 1) * 100) {
            let x = (frame % 25) * 440;
            let y = (frame / 25) * 360;
            write!(
                html,
                "<main style='position:absolute;left:{x}px;top:{y}px;width:400px;height:320px'>"
            ).expect("frame");
            for card in 0..6 {
                if matches!(case, NavigationPage::Materials) {
                    // Include both preset blurs and a sharp lens with no blur.
                    let style = [
                        "-sheet-material:liquid-glass",
                        "-sheet-material:vibrancy-sidebar dark",
                        "-sheet-material:liquid-glass-clear;backdrop-filter:blur(0px)",
                        "-sheet-material:vibrancy;backdrop-filter:blur(12px)",
                        "-sheet-material:liquid-glass dark;backdrop-filter:blur(4px)",
                        "-sheet-material:vibrancy-popover;backdrop-filter:blur(8px)",
                    ][card];
                    write!(html, "<article style='background:#ffffff55;{style}'>").expect("panel");
                } else {
                    html.push_str("<article>");
                }
                write!(html, "<h2>Card {frame}-{card}</h2><p>Metric {card}</p></article>").expect("card");
            }
            html.push_str("</main>");
        }
        let plan = document.import_html(&html, Target::Append { parent: parent.as_deref() }).expect("import");
        let tx = Transaction::new("500 Frames", plan.operations);
        let Applied::Applied { document: next, revision, .. } = db.apply(&design.id, rev, &tx, "fixture").expect("seed") else {
            panic!("not saved");
        };
        document = next;
        rev = revision;
    }
    let nodes = document.node_count();

    let t0 = Instant::now();
    app.open(&design.id);
    let open_us = t0.elapsed().as_micros();

    let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
    rt.check_live_only(false);
    rt.headless_chrome(rune::Chrome::DEFAULT, Some(rune::Titlebar::new(48.)), false);
    let t0 = Instant::now();
    rt.frame(0.0);
    let first_frame_us = t0.elapsed().as_micros();
    let t0 = Instant::now();
    rt.frame(1.0 / 60.0);
    let second_frame_us = t0.elapsed().as_micros();
    if added_page {
        let start = Instant::now();
        rt.update(|a, _| a.with_editor(|e, _| e.switch_page(page.clone())));
        rt.frame(1.0 / 60.0);
        println!("switch_page_us={}", start.elapsed().as_micros());
    }
    if matches!(case, NavigationPage::Materials) {
        let ed = rt.state.editor().expect("editor");
        let blurs = ed.styled.nodes.iter().filter(|n| n.style.backdrop_blur() > 0.).count();
        assert!(blurs >= 3 * frames, "expected authored backdrop filters on every screen");
        println!("backdrop_blurs={blurs}");
    }

    // Ensure zoomed out (fit all 500 frames)
    rt.update(|a, _| a.with_editor(|e, _| e.fit()));
    rt.frame(1.0 / 60.0);
    let fit_zoom = rt.state.editor().unwrap().zoom;

    // 1. Zoomed-out pan (via wheel event)
    let mut pan_out_us = Vec::new();
    for k in 0..20 {
        let t0 = Instant::now();
        rt.wheel(720.0, 450.0, if k % 2 == 0 { 12.0 } else { -12.0 });
        rt.frame(1.0 / 60.0);
        pan_out_us.push(t0.elapsed().as_micros());
    }

    // 2. Pinch around fit, crossing zoom percentages with the pointer over artwork.
    rt.pointer_move(720., 450.);
    rt.frame(1. / 60.);
    let mut zoom_out_us = Vec::new();
    let before = rt.stats.rebuilds;
    for k in 0..samples() + 8 {
        let t0 = Instant::now();
        let delta = if k % 2 == 0 { 0.04 } else { 1. / 1.04 - 1. };
        rt.magnify_event(rune::MagnifyEvent::new(delta).at(720., 450.));
        rt.frame(1.0 / 60.0);
        if k == 0 { assert!(rt.state.editor().expect("editor").zoom > fit_zoom); }
        if k >= 8 { zoom_out_us.push(t0.elapsed().as_micros()); }
    }
    println!("overview_rebuilds={}", rt.stats.rebuilds - before);

    // 3. Zoomed-out pointer move across canvas
    let mut hover_canvas_us = Vec::new();
    for k in 0..20 {
        let t0 = Instant::now();
        rt.pointer_move(200.0 + (k as f32) * 35.0, 200.0 + (k as f32) * 20.0);
        rt.frame(1.0 / 60.0);
        hover_canvas_us.push(t0.elapsed().as_micros());
    }

    // 4. Zoomed-out top-left corner hover (traffic lights reveal)
    let t0 = Instant::now();
    rt.pointer_move(34.0, 26.0);
    rt.frame(1.0 / 60.0);
    let corner_hover_first_us = t0.elapsed().as_micros();
    let mut corner_anim_us = Vec::new();
    for _ in 0..15 {
        let t0 = Instant::now();
        rt.frame(1.0 / 60.0);
        corner_anim_us.push(t0.elapsed().as_micros());
    }

    // 5. Zoomed-out sidebar toggle (Layers open)
    let t0 = Instant::now();
    rt.click("panel/left");
    rt.frame(1.0 / 60.0);
    let layers_open_first_us = t0.elapsed().as_micros();
    let mut layers_anim_us = Vec::new();
    for _ in 0..15 {
        let t0 = Instant::now();
        rt.frame(1.0 / 60.0);
        layers_anim_us.push(t0.elapsed().as_micros());
    }

    // 6. Zoomed-out sidebar toggle (Comments/Inspector open)
    let t0 = Instant::now();
    rt.click(if cfg!(target_os = "macos") { "panel/right" } else { "titlebar/page" });
    rt.frame(1.0 / 60.0);
    let inspector_open_first_us = t0.elapsed().as_micros();
    let mut inspector_anim_us = Vec::new();
    for _ in 0..15 {
        let t0 = Instant::now();
        rt.frame(1.0 / 60.0);
        inspector_anim_us.push(t0.elapsed().as_micros());
    }

    // 7. Zoomed-in (zoom = 1.0) pan for comparison
    rt.update(|a, _| a.with_editor(|e, _| e.set_camera([0.0, 0.0], 1.0)));
    rt.frame(1.0 / 60.0);
    let mut pan_in_us = Vec::new();
    for k in 0..20 {
        let t0 = Instant::now();
        rt.wheel(720.0, 450.0, if k % 2 == 0 { 12.0 } else { -12.0 });
        rt.frame(1.0 / 60.0);
        pan_in_us.push(t0.elapsed().as_micros());
    }

    // Cross viewport boundaries, including the frames that must mount new artwork.
    let mut pan_across = Vec::new();
    let mut zoom_in = Vec::new();
    for i in 0..samples() + 8 {
        let start = Instant::now();
        let dy = if (i / 80) % 2 == 0 { -64. } else { 64. };
        rt.wheel_event(rune::WheelEvent::new(0., dy).at(720., 450.));
        rt.frame(1. / 60.);
        if i == 0 { assert!(rt.state.editor().expect("editor").pan[1] < 0.); }
        if i >= 8 { pan_across.push(start.elapsed().as_micros()); }
    }
    for i in 0..samples() + 8 {
        let start = Instant::now();
        let delta = if (i / 12) % 2 == 0 { -0.04 } else { 1. / 0.96 - 1. };
        rt.magnify_event(rune::MagnifyEvent::new(delta).at(720., 450.));
        rt.frame(1. / 60.);
        if i == 0 { assert!(rt.state.editor().expect("editor").zoom < 1.); }
        if i >= 8 { zoom_in.push(start.elapsed().as_micros()); }
    }
    for (name, times) in [("pan_across", pan_across), ("zoom_in", zoom_in), ("zoom_out", zoom_out_us)] {
        report_navigation(name, times);
    }
    println!("retained={:?}", rt.retained_stats());

    let med = |mut v: Vec<u128>| { v.sort_unstable(); v[v.len() / 2] };
    println!("nodes={nodes} frames={frames} fit_zoom={fit_zoom:.4}");
    println!("open_us={open_us}");
    println!("first_frame_us={first_frame_us}");
    println!("second_frame_us={second_frame_us}");
    println!("pan_out_med_us={}", med(pan_out_us));
    println!("hover_canvas_med_us={}", med(hover_canvas_us));
    println!("corner_hover_first_us={corner_hover_first_us}");
    println!("corner_anim_med_us={}", med(corner_anim_us));
    println!("layers_open_first_us={layers_open_first_us}");
    println!("layers_anim_med_us={}", med(layers_anim_us));
    println!("inspector_open_first_us={inspector_open_first_us}");
    println!("inspector_anim_med_us={}", med(inspector_anim_us));
    println!("pan_in_med_us={}", med(pan_in_us));
}

fn report_navigation(name: &str, mut times: Vec<u128>) {
    times.sort_unstable();
    println!("{name}_med_us={} {name}_p95_us={}", times[times.len() / 2], times[(times.len() * 95).div_ceil(100) - 1]);
}

#[test]
#[ignore = "navigation above the old file limit on a single flat page"]
fn flat_page_navigation() {
    use sheet_model::frames::{PageSpec, page_node};

    // Put all 250,001 layers directly on one page.
    let mut app = App::init_at(":memory:".into(), true);
    let db = app.db.as_ref().expect("db");
    let design = db.create("Flat page").expect("design");
    let mut doc = db.get(&design.id).expect("document").document;
    let page = page_node(PageSpec { name: "Flat", order: 1., width: 1440., height: 900., background: None, open: true });
    let parent = page.id().to_owned();
    doc.roots.push(parent.clone());
    doc.nodes.insert(parent.clone(), page);
    for i in 0..250_001 {
        let id = format!("f{i}");
        let styles = [
            ("position".into(), "absolute".into()), ("background".into(), "#dd2020".into()),
            ("width".into(), "240px".into()), ("height".into(), "180px".into()),
            ("top".into(), format!("{}px", i / 100 * 210)), ("left".into(), format!("{}px", i % 100 * 260)),
        ].into();
        doc.nodes.insert(id.clone(), Node::Element(sheet_model::ElementNode {
            id, parent_id: Some(parent.clone()), namespace: sheet_model::Namespace::Html,
            tag: "main".into(), order: i as f64, attributes: Default::default(), styles,
        }));
    }
    db.save(&design.id, &doc, 0).expect("save");
    drop(doc);
    app.open(&design.id);
    app.with_editor(|ed, _| {
        ed.viewport = [0., 0., 1440., 900.];
        ed.set_page(Some(parent));
        ed.set_camera([0., 0.], 1.);
        ed.fitted = true;
    });
    let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
    rt.check_live_only(false);
    rt.frame(0.);
    rt.frame(1. / 60.);
    assert!(rt.state.editor().expect("editor").paint_bounds.get().is_some());
    let mut times = [Vec::new(), Vec::new(), Vec::new()];
    for i in 0..samples() + 8 {
        for (gesture, elapsed) in times.iter_mut().enumerate() {
            let start = Instant::now();
            match gesture {
                0 => { rt.pointer_move(400. + (i % 3) as f32 * 260., 270.); }
                1 => { rt.wheel_event(rune::WheelEvent::new(0., -80.).at(720., 450.)); }
                _ => {
                    let delta = if i % 2 == 0 { 0.04 } else { 1. / 1.04 - 1. };
                    rt.magnify_event(rune::MagnifyEvent::new(delta).at(720., 450.));
                }
            }
            rt.frame(1. / 60.);
            if i >= 8 { elapsed.push(start.elapsed().as_micros()); }
        }
        if i == 0 {
            let ed = rt.state.editor().expect("editor");
            assert!(ed.pan[1] < 0. && ed.zoom > 1.);
        }
    }
    for (name, times) in ["hover", "pan", "zoom"].into_iter().zip(times) {
        report_navigation(name, times);
    }
    rt.update(|app, _| app.with_editor(|ed, _| ed.select(Some("f250000".into()))));
    rt.frame(1. / 60.);
    let mut selected = Vec::new();
    for i in 0..samples() + 8 {
        let start = Instant::now();
        rt.wheel_event(rune::WheelEvent::new(0., -80.).at(720., 450.));
        rt.frame(1. / 60.);
        if i >= 8 { selected.push(start.elapsed().as_micros()); }
    }
    assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("root/f250000")));
    report_navigation("pan_with_selection", selected);

    let start = Instant::now();
    rt.update(|app, _| app.with_editor(|ed, _| {
        ed.select(None);
        ed.fit();
    }));
    rt.frame(1. / 60.);
    println!("flat_fit_us={} instances={}", start.elapsed().as_micros(), rt.instances().len());
    let mut overview = Vec::new();
    for i in 0..samples() + 8 {
        let start = Instant::now();
        let delta = if i % 2 == 0 { 0.04 } else { 1. / 1.04 - 1. };
        rt.magnify_event(rune::MagnifyEvent::new(delta).at(720., 450.));
        rt.frame(1. / 60.);
        if i >= 8 { overview.push(start.elapsed().as_micros()); }
    }
    report_navigation("overview", overview);
}

/// A mobile-first file: every page holds a row of phone screens sharing one
/// stylesheet. `extra` adds rules that match differently in context.
fn screens(db: &Db, pages: usize, frames: usize, extra: &str) -> (String, Vec<String>) {
    use sheet_model::frames::{PageSpec, page_node};
    let design = db.create("Screens").expect("create design");
    let mut doc = db.get(&design.id).expect("read design").document;
    let mut ids = Vec::new();
    for page in 0..pages {
        let node = page_node(PageSpec { name: &format!("Flow {page}"), order: 4096. * (page + 1) as f64, width: 1440., height: 1024., background: None, open: true });
        let id = node.id().to_owned();
        doc = doc.apply(&Transaction::new("Page", vec![Operation::NodeInsert { node }])).expect("page").document;
        for start in (0..frames).step_by(40) {
            // One import is capped at 5,000 nodes.
            let mut html = String::new();
            if page == 0 && start == 0 {
                write!(html, "<style>.row{{display:flex;gap:8px;padding:8px;margin:4px;border-radius:12px;background:#f0f4f8;transition:background-color 120ms linear}}
                 .row:hover{{background-color:#126fe3}}.row p{{margin:0;font-size:12px}}.go:active{{opacity:.6}}{extra}</style>").unwrap();
            }
            for frame in start..frames.min(start + 40) {
                let (x, y) = ((frame % 20) * 440, (frame / 20) * 940);
                write!(html, "<main class='screen' style='position:absolute;left:{x}px;top:{y}px;width:393px;height:852px;overflow:hidden;background:#fff'>").unwrap();
                for row in 0..14 {
                    write!(html, "<div class='row'><div class='avatar'></div><p>Person {page}-{frame}-{row}</p><p>Tap to open</p><button class='go'>Open</button></div>").unwrap();
                }
                html.push_str("</main>");
            }
            let plan = doc.import_html(&html, Target::Append { parent: Some(&id) }).expect("import");
            doc = doc.apply(&Transaction::new("Screens", plan.operations)).expect("screens").document;
        }
        ids.push(id);
    }
    db.save(&design.id, &doc, 0).expect("save");
    (design.id, ids)
}

/// What a person waits for in a large file: opening it, changing page, and each
/// event on the live canvas, through the frame that shows the result.
#[test]
#[ignore = "release benchmark, see docs/performance.md"]
fn live_screens() {
    let number = |name: &str, or: usize| std::env::var(name).map_or(or, |s| s.parse().expect(name));
    let (pages, frames) = (number("SHEET_BENCH_PAGES", 4), number("SHEET_BENCH_FRAMES", 100));
    let median = |mut v: Vec<u128>| { v.sort_unstable(); (v[v.len() / 2], v[v.len() - 1]) };
    println!("case,action,median_us,max_us");
    for (case, extra) in [
        ("plain", ""),
        ("siblings", ".row + .row{border-top:1px solid #ddd}"),
        ("containers", ".screen{container-type:inline-size}@container (min-width:300px){.row{gap:10px}}"),
    ] {
        let dir = tempfile::tempdir().expect("library");
        let path = dir.path().join("sheet.db");
        let (id, ids) = {
            let app = App::init_at(path.clone(), true);
            screens(app.db.as_ref().expect("database"), pages, frames, extra)
        };
        let started = Instant::now();
        // Headless, so this includes drawing the thumbnail, which a window leaves for later.
        let images = App::images(&path);
        let app = App::from_startup(super::Startup::new(path.clone()).open(), true, images);
        println!("{case},startup,{0},{0}", started.elapsed().as_micros());
        let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
        rt.poll = Some(crate::poll);
        rt.frame(1.0 / 60.0);
        let timed = |rt: &mut rune::Runtime<App>, name: &str, f: &mut dyn FnMut(&mut rune::Runtime<App>)| {
            let start = Instant::now();
            f(rt);
            let action = start.elapsed().as_micros();
            rt.frame(1.0 / 60.0);
            println!("{case},{name},{action},{}", start.elapsed().as_micros());
        };
        timed(&mut rt, "open", &mut |rt| rt.update(|a, _| a.open(&id)));
        for (n, page) in ids.iter().enumerate() {
            timed(&mut rt, &format!("page {n}"), &mut |rt| rt.update(|a, _| a.with_editor(|e, _| e.switch_page(Some(page.clone())))));
        }
        let ed = rt.state.editor_mut().expect("editor");
        ed.forget_page_layouts();
        let start = Instant::now();
        while start.elapsed().as_secs() < 5 && !rt.state.editor().is_some_and(|e| e.pages_ready()) {
            rt.frame(1.0 / 60.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        println!("{case},all pages ready,{0},{0}", start.elapsed().as_micros());
        for (n, page) in ids.iter().enumerate().take(2) {
            timed(&mut rt, &format!("ready page {n}"), &mut |rt| rt.update(|a, _| a.with_editor(|e, _| e.switch_page(Some(page.clone())))));
        }
        timed(&mut rt, "page again", &mut |rt| rt.update(|a, _| a.with_editor(|e, _| e.switch_page(Some(ids[0].clone())))));
        rt.update(|a, tx| a.with_editor(|e, db| {
            e.live_canvas = false;
            e.set_camera([40., 40.], 0.8);
            e.enter_live_canvas(db, tx);
        }));
        rt.frame(1.0 / 60.0);
        let ed = rt.state.editor().expect("editor");
        assert!(ed.live_canvas);
        let screens = ed.index.children(&ids[0]).to_vec();
        let point = |ed: &crate::editor::Editor, id: &str| {
            let [x, y, w, h] = ed.displayed_rect(id).expect("row");
            (ed.viewport[0] + ed.pan[0] + (x + w * 0.3) * ed.zoom, ed.viewport[1] + ed.pan[1] + (y + h / 2.) * ed.zoom)
        };
        let rows: Vec<Vec<(f32, f32)>> = screens[..2].iter().map(|s| ed.index.children(s).iter().map(|r| point(ed, r)).collect()).collect();
        let mut log: std::collections::BTreeMap<&str, Vec<u128>> = Default::default();
        let mut time = |rt: &mut rune::Runtime<App>, name, f: &mut dyn FnMut(&mut rune::Runtime<App>)| {
            let start = Instant::now();
            f(rt);
            rt.frame(1.0 / 60.0);
            log.entry(name).or_default().push(start.elapsed().as_micros());
        };
        for i in 0..12 {
            let (x, y) = rows[i % 2][3];
            time(&mut rt, "press another screen", &mut |rt| { rt.pointer_move(x, y); rt.pointer_down(x, y); });
            time(&mut rt, "release", &mut |rt| rt.pointer_up(x, y));
            for (n, &(x, y)) in rows[i % 2][4..].iter().enumerate() {
                time(&mut rt, "hover", &mut |rt| rt.pointer_move(x, y));
                time(&mut rt, "transition frame", &mut |_| ());
                if n % 4 == 0 {
                    time(&mut rt, "press", &mut |rt| rt.pointer_down(x, y));
                    time(&mut rt, "release", &mut |rt| rt.pointer_up(x, y));
                }
            }
        }
        for (name, values) in log {
            let (mid, max) = median(values);
            println!("{case},{name},{mid},{max}");
        }
        // Resting on a tile reads its design before the click.
        drop(rt);
        let app = App::init_at(path.clone(), true);
        let ahead = Db::open_worker(&path).expect("worker").current_design(&id).expect("read");
        let mut rt = rune::Runtime::new(app, crate::view, (1440.0, 900.0), rune::Env::default());
        rt.frame(1.0 / 60.0);
        timed(&mut rt, "open after resting on its tile", &mut |rt| rt.update(|a, _| a.open(&id)));
        drop(ahead);
    }
}

mod scale;

/// Identical device and pointer path. A selector that reads the range value
/// forces the full cascade even though it never matches during this drag.
#[test]
#[ignore = "mobile pointer-to-frame benchmark"]
fn mobile_range_drag() {
    for (name, css) in [("range", ""), ("range_with_selector", "input[value='-1']{display:none}")] {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut range = String::new();
        app.with_editor(|ed, db| {
            ed.add_preset_frame(db, sheet_model::frames::IPHONE_18_PRO, true);
            let frame = ed.selected.clone().expect("phone");
            let rows = "<div style='height:48px'><span>Alarm</span><input type='checkbox' switch></div>".repeat(60);
            let html = format!("<style>{css}</style><input type='range' step='any' style='position:absolute;top:125px;left:40px;width:320px'>
                <div style='position:absolute;top:190px;height:560px;width:402px;overflow:auto'>{rows}</div>");
            assert!(ed.paste_html(db, &html));
            range = ed.index.children(&frame)[0].clone();
            ed.select(Some(frame));
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 960.), rune::Env::default());
        rt.poll = Some(crate::poll);
        rt.frame(0.);
        rt.click("canvas/mode/live");
        rt.frame(0.35);
        let ed = rt.state.editor().expect("editor");
        let [left, top, _, h] = ed.displayed_rect(&range).expect("range");
        let zoom = ed.zoom;
        let x = ed.viewport[0] + ed.pan[0] + (left + 20.) * zoom;
        let y = ed.viewport[1] + ed.pan[1] + (top + h / 2.) * zoom;
        rt.pointer_down(x, y);
        rt.frame(0.016);
        let mut times = Vec::new();
        for i in 1..=140 {
            let start = Instant::now();
            rt.pointer_move(x + 2. * i as f32 * zoom, y);
            rt.frame(1. / 120.);
            times.push(start.elapsed().as_micros());
        }
        let play = rt.state.editor().unwrap().prototype.as_ref().unwrap();
        let node = play.render.as_ref().unwrap().0.element(&range).unwrap();
        assert!(node.attributes["value"].parse::<f32>().unwrap() > 95.);
        report_navigation(name, times);
    }
}
